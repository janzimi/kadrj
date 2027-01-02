//! Zoom defaults, `FileViewState` persistence, file/page navigation, and sidebar filmstrip
//! coordination for [`KadrjApp`].

use std::time::{Duration, Instant};

use iced::widget::image::Handle as ImageHandle;
use iced::widget::operation;
use iced::widget::scrollable::AbsoluteOffset;
use iced::{Point, Task};
use kadrj_pdf::spread_step_target;
use kadrj_platform::{
    FileNavBoundaryMode, FileViewState, ImageDefaultZoom, PdfDefaultZoom, PdfViewMode,
    SavedZoomMode, SidebarDefaultTab, SidebarDocAutoOpen,
};
use kadrj_viewer::{DecodedMedia, DocExportKind, RgbaFrame, TargetPage, ZoomMode};

use crate::edit_flow::PendingUnsavedAction;
use crate::rotate_flow::AfterRotateFlush;
use crate::sidebars::{filmstrip_item_span, filmstrip_scroll_id};

use super::types::{FilmstripTab, PendingBoundaryNav};
use super::{KadrjApp, Message, PDF_RESERVED};

const TIFF_THUMB_WINDOW_RADIUS: usize = 3;
const TIFF_THUMB_MAX_BATCH: usize = 6;
const FILE_STATES_SAVE_DEBOUNCE_MS: u64 = 1500;

impl KadrjApp {
    fn should_auto_open_sidebar(&self, is_multipage: bool, is_pdf: bool) -> bool {
        match self.config.ui_layout.sidebar_doc_auto_open {
            SidebarDocAutoOpen::Off => false,
            SidebarDocAutoOpen::MultipageOnly => is_multipage,
            SidebarDocAutoOpen::AllDocuments => is_multipage || is_pdf,
        }
    }

    pub(crate) fn image_fit_allows_upscale(&self) -> bool {
        self.fullscreen || self.config.viewer.default_image_zoom == ImageDefaultZoom::FitStretch
    }

    pub(super) fn apply_default_zoom_for_image(&mut self) {
        let (mode, allow_upscale) = if self.fullscreen {
            (ZoomMode::FitWindow, true)
        } else {
            match self.config.viewer.default_image_zoom {
                ImageDefaultZoom::FitDownscaleOnly => (ZoomMode::FitWindow, false),
                ImageDefaultZoom::FitStretch => (ZoomMode::FitWindow, true),
                ImageDefaultZoom::FitWidth => (ZoomMode::FitWidth, false),
                ImageDefaultZoom::Actual100 => (ZoomMode::Manual, false),
            }
        };
        self.fitter.apply_default_zoom(
            mode,
            allow_upscale,
            self.viewport_size,
            self.active_image_reserved_space(),
        );
    }

    pub(super) fn apply_default_zoom_for_pdf(&mut self) {
        let mode = if self.fullscreen {
            ZoomMode::FitWindow
        } else {
            match self.config.viewer.default_pdf_zoom {
                PdfDefaultZoom::FitWindow => ZoomMode::FitWindow,
                PdfDefaultZoom::FitWidth => ZoomMode::FitWidth,
                PdfDefaultZoom::Actual100 => ZoomMode::Manual,
            }
        };
        self.fitter
            .apply_default_zoom(mode, true, self.viewport_size, PDF_RESERVED);
    }

    fn saved_zoom_from_mode(mode: ZoomMode) -> SavedZoomMode {
        match mode {
            ZoomMode::FitWindow => SavedZoomMode::FitWindow,
            ZoomMode::FitWidth => SavedZoomMode::FitWidth,
            ZoomMode::Manual => SavedZoomMode::Manual,
        }
    }

    fn zoom_mode_from_saved(mode: SavedZoomMode) -> ZoomMode {
        match mode {
            SavedZoomMode::FitWindow => ZoomMode::FitWindow,
            SavedZoomMode::FitWidth => ZoomMode::FitWidth,
            SavedZoomMode::Manual => ZoomMode::Manual,
        }
    }

    pub(super) fn apply_saved_fitter_state(&mut self, saved: &FileViewState, is_pdf: bool) {
        let mode = Self::zoom_mode_from_saved(saved.zoom_mode);
        let allow_upscale = if is_pdf {
            true
        } else {
            self.image_fit_allows_upscale()
        };
        let reserved = if is_pdf {
            PDF_RESERVED
        } else {
            self.active_image_reserved_space()
        };
        self.fitter.restore_state(
            mode,
            saved.manual_scale,
            (saved.pan_x, saved.pan_y),
            allow_upscale,
            self.viewport_size,
            reserved,
        );
    }

    pub(super) fn record_active_file_state(&mut self) {
        if !self.config.viewer.remember_file_state
            || self.frame_state.pending_image.is_some()
            || (self.is_pdf_active() && self.frame_state.stale_visual.is_some())
        {
            return;
        }
        let Some(path) = self.active_path.clone() else {
            return;
        };
        if self.active_handle.is_none() && self.pdf_info.is_none() {
            return;
        }
        let (fitter_src, pdf_scroll) = if self.fullscreen {
            if let Some(ret) = &self.fullscreen_return
                && ret.path.as_deref() == Some(path.as_path())
            {
                (ret.fitter, ret.pdf_scroll)
            } else {
                let prev = self.file_states.get(&path).cloned().unwrap_or_default();
                let state = FileViewState {
                    page_index: self.current_page,
                    quarter_turns_cw: 0,
                    flip_x: false,
                    last_opened_secs: 0,
                    ..prev
                };
                self.file_states.upsert(&path, state);
                self.rt.timers.file_states_save =
                    Some(Instant::now() + Duration::from_millis(FILE_STATES_SAVE_DEBOUNCE_MS));
                return;
            }
        } else {
            (self.fitter, (self.pdf_scroll_x, self.pdf_scroll_y))
        };
        let (pan_horiz, pan_vert) = fitter_src.pan();
        let state = FileViewState {
            zoom_mode: Self::saved_zoom_from_mode(fitter_src.mode()),
            manual_scale: fitter_src.manual_scale(),
            pan_x: pan_horiz,
            pan_y: pan_vert,
            pdf_scroll_x: pdf_scroll.0,
            pdf_scroll_y: pdf_scroll.1,
            page_index: self.current_page,
            quarter_turns_cw: 0,
            flip_x: false,
            last_opened_secs: 0,
        };
        self.file_states.upsert(&path, state);
        self.rt.timers.file_states_save =
            Some(Instant::now() + Duration::from_millis(FILE_STATES_SAVE_DEBOUNCE_MS));
    }

    pub(crate) fn active_boundary_mode(&self) -> FileNavBoundaryMode {
        if self.is_pdf_active() {
            self.config.viewer.nav_boundary_pdf
        } else if self.active_media.as_deref().is_some_and(
            |media| matches!(media, DecodedMedia::MultiPageTiff(doc) if doc.page_count() > 1),
        ) {
            self.config.viewer.nav_boundary_tiff
        } else {
            self.config.viewer.nav_boundary_images
        }
    }

    fn find_adjacent_catalog_index(&self, delta: isize, images_only: bool) -> Option<usize> {
        let len = self.catalog.len();
        if len <= 1 || delta == 0 {
            return None;
        }
        let cur = self.catalog.current_index()?;
        let step: isize = if delta > 0 { 1 } else { -1 };
        let loop_folder = self.config.viewer.loop_folder;
        let mut probe = cur as isize;
        for _ in 0..len.saturating_sub(1) {
            probe += step;
            if probe < 0 {
                if loop_folder {
                    probe = (len as isize) - 1;
                } else {
                    return None;
                }
            } else if probe >= len as isize {
                if loop_folder {
                    probe = 0;
                } else {
                    return None;
                }
            }
            let idx = probe as usize;
            if idx == cur {
                return None;
            }
            let entry = &self.catalog.entries()[idx];
            if !images_only || !entry.kind.is_document() {
                return Some(idx);
            }
        }
        None
    }

    pub(crate) fn can_step_item(&self, delta: isize) -> bool {
        if delta == 0 {
            return false;
        }
        let pages = self.total_pages();
        if pages > 1 {
            if delta > 0 && self.current_page + 1 < pages {
                return true;
            }
            if delta < 0 && self.current_page > 0 {
                return true;
            }
        }
        match self.active_boundary_mode() {
            FileNavBoundaryMode::Off => false,
            FileNavBoundaryMode::ImagesOnly => {
                self.find_adjacent_catalog_index(delta, true).is_some()
            }
            FileNavBoundaryMode::AllFiles | FileNavBoundaryMode::Ask => {
                self.find_adjacent_catalog_index(delta, false).is_some()
            }
        }
    }

    pub(crate) fn sync_page_input(&mut self) {
        let num = if self.sidebar_has_doc_tabs() && self.filmstrip_tab != FilmstripTab::Files {
            self.current_page + 1
        } else {
            self.catalog.current_index().map_or(1, |idx| idx + 1)
        };
        self.page_input_value = num.to_string();
    }

    pub(crate) fn apply_filmstrip_auto_visibility(&mut self, is_multipage: bool) {
        let was_visible = self.filmstrip_visible;
        let is_pdf = self.is_pdf_active();
        if is_multipage || is_pdf {
            self.filmstrip_tab = match self.config.ui_layout.sidebar_multipage_tab {
                SidebarDefaultTab::Pages => FilmstripTab::Pages,
                SidebarDefaultTab::Files => FilmstripTab::Files,
            };
            self.filmstrip_visible = self.should_auto_open_sidebar(is_multipage, is_pdf)
                || self.config.ui_layout.show_left_filmstrip
                || self.filmstrip_auto_opened_by_edit;
        } else {
            self.filmstrip_tab = FilmstripTab::Files;
            self.filmstrip_visible =
                self.config.ui_layout.show_left_filmstrip || self.filmstrip_auto_opened_by_edit;
        }
        if !self.filmstrip_visible {
            self.filmstrip_scroll_state = None;
            self.filmstrip_last_revealed = None;
            self.filmstrip_scroll_pending = false;
        } else if !was_visible {
            self.filmstrip_scroll_state = None;
            self.filmstrip_last_revealed = None;
            self.filmstrip_scroll_pending = true;
        }
        self.sync_page_input();
        self.maybe_enqueue_pending_folder_thumbs();
    }

    pub(crate) fn maybe_auto_open_sidebar_for_edit(&mut self) -> Task<Message> {
        if self.config.ui_layout.sidebar_auto_open_on_edit
            && !self.fullscreen
            && !self.filmstrip_visible
        {
            self.filmstrip_visible = true;
            self.filmstrip_auto_opened_by_edit = true;
            self.filmstrip_scroll_state = None;
            self.filmstrip_last_revealed = None;
            self.filmstrip_scroll_pending = true;
            self.maybe_enqueue_pending_folder_thumbs();
            return self.ensure_filmstrip_item_visible(true);
        }
        if self.filmstrip_visible {
            self.filmstrip_scroll_pending = true;
        }
        Task::none()
    }

    pub(crate) fn maybe_restore_sidebar_after_edit(&mut self) {
        if !self.filmstrip_auto_opened_by_edit {
            return;
        }
        self.filmstrip_auto_opened_by_edit = false;
        if !self.config.ui_layout.show_left_filmstrip
            && !self.should_auto_open_sidebar(self.is_multipage_active(), self.is_pdf_active())
        {
            self.filmstrip_visible = false;
            self.filmstrip_scroll_state = None;
            self.filmstrip_last_revealed = None;
            self.filmstrip_scroll_pending = false;
        }
    }

    pub(crate) fn ensure_filmstrip_item_visible(&mut self, force: bool) -> Task<Message> {
        if !self.filmstrip_visible
            || !self.config.ui_layout.sidebar_auto_scroll
            || self.filmstrip_tab == FilmstripTab::Outline
        {
            return Task::none();
        }
        let is_pages = self.sidebar_has_doc_tabs() && self.filmstrip_tab == FilmstripTab::Pages;
        let Some(index) = (if is_pages {
            Some(self.current_page)
        } else {
            self.catalog.current_index()
        }) else {
            return Task::none();
        };
        if !force && self.filmstrip_last_revealed == Some((is_pages, index)) {
            return Task::none();
        }
        self.filmstrip_last_revealed = Some((is_pages, index));

        let ui = self.ui_theme();
        let (item_top, item_bottom) =
            filmstrip_item_span(&ui, &self.config.ui_layout, is_pages, index);
        let target_y = if let Some((cur_y, vp_h)) = self.filmstrip_scroll_state
            && vp_h > 1.0
        {
            if item_top >= cur_y + 4.0 && item_bottom <= cur_y + vp_h - 4.0 {
                return Task::none();
            }
            if item_top < cur_y + 4.0 {
                (item_top - 8.0).max(0.0)
            } else {
                (item_bottom - vp_h + 8.0).max(0.0)
            }
        } else {
            let est_h = (self.viewport_size.height as f32 - 68.0).max(120.0);
            let item_mid = f32::midpoint(item_top, item_bottom);
            (item_mid - est_h * 0.5).max(0.0)
        };

        if let Some((_, vp_h)) = self.filmstrip_scroll_state {
            self.filmstrip_scroll_state = Some((target_y, vp_h));
        }
        let offset = AbsoluteOffset {
            x: Some(0.0),
            y: Some(target_y),
        };
        operation::scroll_to(filmstrip_scroll_id(), offset)
    }

    pub(crate) fn insert_tiff_thumb_ready(&mut self, page_index: usize, thumb: &RgbaFrame) {
        self.tiff_thumbs.insert(
            page_index,
            ImageHandle::from_rgba(thumb.width, thumb.height, thumb.to_pixels_vec()),
        );
    }

    pub(crate) fn sync_tiff_page_thumbs(&mut self) {
        if !self.filmstrip_visible || self.filmstrip_tab != FilmstripTab::Pages {
            self.file_thumb_worker.clear_tiff_queue();
            return;
        }
        let Some(media) = &self.active_media else {
            return;
        };
        let DecodedMedia::MultiPageTiff(doc) = media.as_ref() else {
            return;
        };
        let page_count = doc.page_count();
        if page_count <= 1 {
            return;
        }
        let last_idx = page_count - 1;
        let (range_start, range_end, anchor) = if let Some((scroll_y, vp_h)) =
            self.filmstrip_scroll_state
            && vp_h > 1.0
        {
            let ui = self.ui_theme();
            let (first_top, _) = filmstrip_item_span(&ui, &self.config.ui_layout, true, 0);
            let (second_top, _) = filmstrip_item_span(&ui, &self.config.ui_layout, true, 1);
            let stride = (second_top - first_top).max(1.0);
            let first_vis = ((scroll_y - first_top).max(0.0) / stride).floor() as usize;
            let last_vis =
                (((scroll_y + vp_h - first_top).max(0.0) / stride).ceil() as usize).min(last_idx);
            let center = usize::midpoint(first_vis, last_vis);
            (
                first_vis.saturating_sub(1),
                (last_vis + 1).min(last_idx),
                center,
            )
        } else {
            (
                self.current_page.saturating_sub(TIFF_THUMB_WINDOW_RADIUS),
                (self.current_page + TIFF_THUMB_WINDOW_RADIUS).min(last_idx),
                self.current_page,
            )
        };
        let mut order: Vec<usize> = (range_start..=range_end)
            .filter(|idx| {
                !self.tiff_thumbs.contains_key(idx)
                    && !self
                        .tiff
                        .cache
                        .is_page_scheduled(self.media_generation, *idx)
            })
            .collect();
        order.sort_by_key(|&idx| idx.abs_diff(anchor));
        order.truncate(TIFF_THUMB_MAX_BATCH);
        if order.is_empty() {
            self.file_thumb_worker.clear_tiff_queue();
        } else {
            self.file_thumb_worker
                .enqueue_tiff_pages(self.media_generation, doc.clone(), &order);
        }
    }

    pub(crate) fn open_catalog_entry_at(
        &mut self,
        index: usize,
        target_page: TargetPage,
    ) -> Task<Message> {
        if self.is_non_rotate_save_busy() {
            return Task::none();
        }
        if self.catalog.current_index() == Some(index) {
            return Task::none();
        }
        if index < self.catalog.len()
            && let Some(task) =
                self.flush_rotation_before(AfterRotateFlush::SelectCatalog { index, target_page })
        {
            return task;
        }
        if index < self.catalog.len()
            && let Some(task) =
                self.intercept_unsaved_annotations(PendingUnsavedAction::SelectCatalog {
                    index,
                    target_page,
                })
        {
            return task;
        }
        if self.has_uncommitted_changes() {
            if index < self.catalog.len() {
                self.edit.pending_unsaved =
                    Some(PendingUnsavedAction::SelectCatalog { index, target_page });
            }
            return Task::none();
        }
        if let Some(entry) = self.catalog.select_index(index) {
            let path = entry.path.clone();
            return self.begin_load_file(path, target_page);
        }
        Task::none()
    }

    fn step_across_file_boundary(&mut self, delta: isize) -> Task<Message> {
        let target_page = if delta > 0 {
            TargetPage::First
        } else {
            TargetPage::Last
        };
        match self.active_boundary_mode() {
            FileNavBoundaryMode::Off => Task::none(),
            FileNavBoundaryMode::AllFiles => self
                .find_adjacent_catalog_index(delta, false)
                .map_or_else(Task::none, |idx| {
                    self.open_catalog_entry_at(idx, target_page)
                }),
            FileNavBoundaryMode::ImagesOnly => self
                .find_adjacent_catalog_index(delta, true)
                .map_or_else(Task::none, |idx| {
                    self.open_catalog_entry_at(idx, target_page)
                }),
            FileNavBoundaryMode::Ask => {
                let Some(idx) = self.find_adjacent_catalog_index(delta, false) else {
                    return Task::none();
                };
                if self.slideshow_playing {
                    return self.open_catalog_entry_at(idx, target_page);
                }
                let file_name = self.catalog.entries()[idx].file_name.clone();
                self.pending_boundary_nav = Some(PendingBoundaryNav {
                    catalog_index: idx,
                    file_name,
                    target_page,
                    forward: delta > 0,
                });
                Task::none()
            }
        }
    }

    pub(super) fn confirm_boundary_nav(&mut self) -> Task<Message> {
        let Some(pending) = self.pending_boundary_nav.take() else {
            return Task::none();
        };
        self.open_catalog_entry_at(pending.catalog_index, pending.target_page)
    }

    pub(super) fn step_navigation(&mut self, delta: isize, files_only: bool) -> Task<Message> {
        if self.is_non_rotate_save_busy() {
            return Task::none();
        }
        if files_only {
            return self
                .find_adjacent_catalog_index(delta, false)
                .map_or_else(Task::none, |idx| {
                    self.open_catalog_entry_at(idx, TargetPage::First)
                });
        }

        if self.is_pdf_active()
            && let Some(info) = &self.pdf_info
        {
            let mode = self.config.viewer.pdf_view_mode;
            let next_page = if matches!(mode, PdfViewMode::Spread | PdfViewMode::ContinuousSpread) {
                spread_step_target(
                    info.page_count,
                    self.current_page,
                    delta,
                    self.config.viewer.pdf_cover_separate,
                )
            } else {
                let target = isize::try_from(self.current_page)
                    .ok()
                    .and_then(|cur| cur.checked_add(delta));
                target.and_then(|val| {
                    (val >= 0 && val < isize::try_from(info.page_count).unwrap_or(0))
                        .then_some(val as usize)
                })
            };
            if let Some(page) = next_page {
                return self.select_page(page);
            }
            return self.step_across_file_boundary(delta);
        }

        let total_pages = self.total_pages();
        if total_pages > 1 {
            if delta > 0 && self.current_page + 1 < total_pages {
                return self.select_page(self.current_page + 1);
            }
            if delta < 0 && self.current_page > 0 {
                return self.select_page(self.current_page - 1);
            }
        }
        self.step_across_file_boundary(delta)
    }

    pub(crate) fn select_page(&mut self, page_index: usize) -> Task<Message> {
        if self.is_non_rotate_save_busy() {
            return Task::none();
        }
        let total = self.total_pages();
        if page_index >= total {
            return Task::none();
        }
        let page_changed = page_index != self.current_page;
        if page_changed
            && let Some(task) = self.flush_rotation_before(AfterRotateFlush::SelectPage(page_index))
        {
            return task;
        }
        if !self.is_pdf_active() && page_changed {
            if let Some(task) =
                self.intercept_unsaved_annotations(PendingUnsavedAction::SelectPage(page_index))
            {
                return task;
            }
            if self.has_uncommitted_changes() {
                self.edit.pending_unsaved = Some(PendingUnsavedAction::SelectPage(page_index));
                return Task::none();
            }
            let keep_tiff_export = self
                .compress
                .pdf_export
                .as_ref()
                .is_some_and(|panel| panel.session.kind() == DocExportKind::Tiff);
            if !keep_tiff_export {
                let preserve_edit_mode = if self
                    .compress
                    .panel
                    .as_ref()
                    .is_some_and(|panel| panel.tiff_session.is_some())
                {
                    self.active_edit_mode_kind()
                } else {
                    self.take_edit_mode_for_file_switch()
                };
                self.reset_edit_state_for_switch(preserve_edit_mode, false);
                if preserve_edit_mode.is_none() {
                    self.maybe_restore_sidebar_after_edit();
                }
            }
            self.reset_annotations();
        }
        self.current_page = page_index;
        self.pending_pdf_scroll_restore = None;
        self.sync_page_input();
        let scroll_task = self.ensure_filmstrip_item_visible(false);

        if self.is_pdf_active() {
            self.on_pdf_page_changed_for_preview();
            let is_continuous = matches!(
                self.config.viewer.pdf_view_mode,
                PdfViewMode::Continuous | PdfViewMode::ContinuousSpread
            );
            if is_continuous {
                if let Some(top) = self
                    .pdf_layout
                    .as_ref()
                    .and_then(|layout| layout.scroll_top_for_page(page_index))
                {
                    self.pdf_scroll_y = top;
                }
                self.clamp_pdf_scroll();
                let pdf_task = self.sync_pdf_visible_pages(false);
                self.schedule_pdf_region_debounce();
                return Task::batch([scroll_task, pdf_task]);
            }
            self.pdf_scroll_x = 0.0;
            self.pdf_scroll_y = 0.0;
            let pdf_task = self.rebuild_pdf_layout_and_request();
            return Task::batch([scroll_task, pdf_task]);
        }

        if self
            .active_media
            .as_deref()
            .is_some_and(|media| matches!(media, DecodedMedia::MultiPageTiff(_)))
        {
            self.sync_tiff_page_thumbs();
            if !page_changed && self.active_handle.is_some() {
                return scroll_task;
            }
            self.tiff.cache.set_focus(self.media_generation, page_index);
            if let Some(cached) = self
                .tiff
                .cache
                .get_cached(self.media_generation, page_index)
            {
                let commit_task = self.commit_tiff_page_frame(cached);
                return Task::batch([scroll_task, commit_task]);
            }
            self.frame_state.pending_image = None;
        }
        scroll_task
    }

    pub(super) fn apply_zoom_factor(
        &mut self,
        factor: f64,
        cursor: Option<Point>,
    ) -> Task<Message> {
        if self.is_pdf_active() {
            let task = self.apply_pdf_zoom(cursor, false, |fitter, vp, reserved| {
                let next_scale = fitter.effective_scale(vp, reserved) * factor;
                fitter.set_manual_scale(next_scale, vp, reserved);
            });
            let pct = self.fitter.zoom_percent(self.viewport_size, PDF_RESERVED);
            self.show_osd(format!("{pct}%"));
            return task;
        }
        let reserved = self.active_image_reserved_space();
        let avail = self.viewport_size.available(reserved);
        let anchor = cursor.map_or((avail.width * 0.5, avail.height * 0.5), |pt| {
            (
                f64::from(pt.x) - reserved.left,
                f64::from(pt.y) - reserved.top,
            )
        });
        self.fitter
            .zoom_at_cursor(factor, anchor, self.viewport_size, reserved);
        let pct = self.fitter.zoom_percent(self.viewport_size, reserved);
        self.show_osd(format!("{pct}%"));
        self.schedule_svg_rerender();
        self.schedule_tiff_downscale();
        Task::none()
    }
}
