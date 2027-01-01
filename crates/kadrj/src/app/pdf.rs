//! PDF layout, viewport scrolling, zoom anchoring, page/region caching, and `PdfPageCache` polling.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use iced::widget::image::{Allocation, Handle as ImageHandle, allocate as allocate_image};
use iced::widget::{Id, operation};
use iced::{Point, Size, Task};
use kadrj_pdf::{
    DEFAULT_THUMB_WIDTH, MAX_REGION_DIM, MIN_RENDER_DIM, PdfCacheEvent, PdfDocumentInfo, PdfError,
    PdfPageMetric, PdfRegionKey, PdfRenderKey, PdfRgbaPage, build_layout,
};
use kadrj_platform::{NotificationCategory, PdfReadingMode, PdfViewMode, normalize_file_state_key};
use kadrj_ui::ToastTone;
use kadrj_viewer::{ImageFitter, ReservedSpace, TargetPage, ViewportSize};
use rust_i18n::t;

use crate::notifications::ToastNotice;
use crate::viewer_canvas::{PDF_VIEWPORT_PADDING, pdf_layout_origin};

use super::{FilmstripTab, KadrjApp, Message, PDF_RESERVED, PdfPasswordPrompt};

pub(super) const PDF_ZOOM_DEBOUNCE_MS: u64 = 65;
const PDF_INTERACTIVE_MAX_SIDE: u32 = 2560;
const PDF_REGION_DEBOUNCE_MS: u64 = 45;
const PDF_REGION_OVERSCAN_PX: f32 = 96.0;
const PDF_THUMB_WINDOW_RADIUS: usize = 32;

#[must_use]
pub(crate) fn pdf_password_input_id() -> Id {
    Id::new("kadrj_pdf_password_input")
}

fn focus_pdf_password_input() -> Task<Message> {
    operation::focus(pdf_password_input_id())
}

#[must_use]
pub(crate) const fn pdf_reading_mode_label_key(mode: PdfReadingMode) -> &'static str {
    match mode {
        PdfReadingMode::Paper => "pdf.reading_paper",
        PdfReadingMode::Sepia => "pdf.reading_sepia",
        PdfReadingMode::Night => "pdf.reading_night",
    }
}

impl KadrjApp {
    pub(super) fn clear_pdf_buffers(&mut self) {
        self.pdf_info = None;
        self.pdf_layout = None;
        self.pdf_rendered.clear();
        self.pdf_rendered_allocs.clear();
        self.pdf_rendered_widths.clear();
        self.pdf_rendered_sizes.clear();
        self.pdf_allocating.clear();
        self.pdf_regions.clear();
        self.pdf_region_allocs.clear();
        self.pdf_last_region_request.clear();
        self.pdf_region_allocating.clear();
        self.pdf_thumbs.clear();
        self.pdf_last_request.clear();
        self.pdf_region_debounce = None;
        self.pdf_tools.clear_all();
        self.pdf_sign.clear_inspected_signatures();
    }

    fn invalidate_pdf_pages_for_reading_mode(&mut self) {
        self.pdf_rendered_widths.clear();
        self.pdf_rendered_sizes.clear();
        self.pdf_allocating.clear();
        self.pdf_last_request.clear();
        self.pdf_regions.clear();
        self.pdf_region_allocs.clear();
        self.pdf_last_region_request.clear();
        self.pdf_region_allocating.clear();
        self.pdf_region_debounce = None;
    }

    pub(crate) fn set_pdf_reading_mode(
        &mut self,
        mode: PdfReadingMode,
        show_osd: bool,
    ) -> Task<Message> {
        self.close_all_menus_and_popovers();
        let changed = self.config.viewer.pdf_reading_mode != mode;
        self.config.viewer.pdf_reading_mode = mode;
        if show_osd {
            self.show_osd(format!(
                "{}: {}",
                t!("action.pdf_reading_mode"),
                t!(pdf_reading_mode_label_key(mode))
            ));
        }
        if !changed {
            return Task::none();
        }
        self.persist();
        self.pdf_cache.set_reading_mode(mode);
        self.invalidate_pdf_pages_for_reading_mode();
        if self.pdf_info.is_some() {
            let pages_task = self.sync_pdf_visible_pages(true);
            self.sync_pdf_highres_regions();
            return pages_task;
        }
        Task::none()
    }

    pub(crate) fn cycle_pdf_reading_mode(&mut self) -> Task<Message> {
        let next = self.config.viewer.pdf_reading_mode.cycle();
        self.set_pdf_reading_mode(next, true)
    }

    pub(super) fn sync_pdf_reading_mode_after_reset(&mut self) {
        self.pdf_cache
            .set_reading_mode(self.config.viewer.pdf_reading_mode);
        if self.pdf_info.is_some() {
            self.invalidate_pdf_pages_for_reading_mode();
            self.pdf_zoom_debounce = Some(Instant::now());
        }
    }

    pub(crate) fn session_pdf_password(&self, path: &Path) -> Option<String> {
        let key = normalize_file_state_key(path);
        self.pdf_auth.passwords.get(&key).cloned()
    }

    pub(super) fn handle_pdf_password_changed(&mut self, value: String) {
        if let Some(prompt) = self.pdf_auth.prompt.as_mut() {
            prompt.input = value;
            prompt.wrong_password = false;
        }
    }

    pub(super) fn submit_pdf_password(&mut self) -> Task<Message> {
        let Some(prompt) = self.pdf_auth.prompt.as_mut() else {
            return Task::none();
        };
        if prompt.input.is_empty() || prompt.submitting {
            return Task::none();
        }
        let path = prompt.path.clone();
        let password = prompt.input.clone();
        prompt.attempted_password = Some(password.clone());
        prompt.submitting = true;
        prompt.wrong_password = false;
        self.is_loading = true;
        self.load_error = None;
        self.pdf_generation = self
            .pdf_cache
            .open_document_with_password(path, Some(password));
        Task::none()
    }

    pub(super) fn cancel_pdf_password_prompt(&mut self) {
        if self.pdf_auth.prompt.take().is_some() {
            self.is_loading = false;
            self.pdf_auth.password_needed = true;
            self.pdf_sign.pending_open_on_load = false;
            self.load_error = Some(t!("pdf.password_required").into_owned());
            self.sync_win32_chrome();
        }
    }

    pub(super) fn reopen_pdf_password_prompt(&mut self) -> Task<Message> {
        let Some(path) = self.active_path.clone() else {
            return Task::none();
        };
        let file_name = path
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        self.load_error = None;
        self.pdf_auth.prompt = Some(PdfPasswordPrompt {
            path,
            file_name,
            input: String::new(),
            attempted_password: None,
            wrong_password: false,
            submitting: false,
        });
        self.sync_win32_chrome();
        focus_pdf_password_input()
    }

    fn handle_pdf_password_required(&mut self, path: PathBuf, tasks: &mut Vec<Task<Message>>) {
        self.is_loading = false;
        self.frame_state.stale_visual = None;
        self.load_error = None;
        self.edit.active_tool = None;
        self.compress.close_panel();
        self.pdf_sign.close_panel();
        self.edit.pending_reopen_mode = None;
        self.maybe_restore_sidebar_after_edit();
        self.pdf_auth.password_needed = true;
        self.pdf_auth
            .passwords
            .remove(&normalize_file_state_key(&path));
        if let Some(prompt) = self.pdf_auth.prompt.as_mut()
            && normalize_file_state_key(&prompt.path) == normalize_file_state_key(&path)
        {
            prompt.submitting = false;
            prompt.wrong_password = true;
            prompt.input.clear();
            prompt.attempted_password = None;
            tasks.push(focus_pdf_password_input());
            return;
        }
        let file_name = path
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        self.pdf_auth.prompt = Some(PdfPasswordPrompt {
            path,
            file_name,
            input: String::new(),
            attempted_password: None,
            wrong_password: false,
            submitting: false,
        });
        self.sync_win32_chrome();
        tasks.push(focus_pdf_password_input());
    }

    fn handle_pdf_document_failed(&mut self, error: &PdfError) {
        self.is_loading = false;
        self.pdf_auth.prompt = None;
        self.pdf_auth.password_needed = false;
        self.load_error = Some(error.to_string());
        self.frame_state.stale_visual = None;
        self.edit.active_tool = None;
        self.compress.close_panel();
        self.pdf_sign.close_panel();
        self.pdf_sign.pending_open_on_load = false;
        self.edit.pending_reopen_mode = None;
        self.maybe_restore_sidebar_after_edit();
        self.sync_win32_chrome();
    }

    pub(crate) fn reopen_pdf_handle_silently(&mut self) {
        if let Some(path) = self.active_path.clone()
            && self.pdf_info.is_some()
        {
            let password = self.session_pdf_password(&path);
            self.pdf_generation = self.pdf_cache.open_document_with_password(path, password);
        }
    }

    pub(crate) fn sync_pdf_fitter_for_mode(&mut self) {
        let Some(info) = &self.pdf_info else {
            return;
        };
        let Some(metric) = info
            .pages
            .get(self.current_page)
            .or_else(|| info.pages.first())
        else {
            return;
        };
        let (w, h) = metric.logical_size_at_zoom(1.0);
        let is_spread = matches!(
            self.config.viewer.pdf_view_mode,
            PdfViewMode::Spread | PdfViewMode::ContinuousSpread
        ) && info.page_count > 1;
        let content_w = if is_spread {
            w * 2.0 + kadrj_pdf::DEFAULT_SPREAD_GAP
        } else {
            w
        };
        self.fitter
            .set_content_size(content_w.round() as u32, h.round() as u32);
    }

    pub(crate) fn clamp_pdf_scroll(&mut self) {
        let Some(layout) = &self.pdf_layout else {
            self.pdf_scroll_x = 0.0;
            self.pdf_scroll_y = 0.0;
            return;
        };
        let pad2 = PDF_VIEWPORT_PADDING * 2.0;
        let max_x = (layout.total_width + pad2 - self.viewport_size.width as f32).max(0.0);
        let max_y = (layout.total_height + pad2 - self.viewport_size.height as f32).max(0.0);
        self.pdf_scroll_x = self.pdf_scroll_x.clamp(0.0, max_x);
        self.pdf_scroll_y = self.pdf_scroll_y.clamp(0.0, max_y);
    }

    pub(crate) fn rebuild_pdf_layout_only(&mut self) {
        let Some(info) = &self.pdf_info else {
            return;
        };
        let zoom = self
            .fitter
            .effective_scale(self.viewport_size, PDF_RESERVED) as f32;
        let layout = build_layout(
            &info.pages,
            self.config.viewer.pdf_view_mode,
            self.current_page,
            zoom,
            self.config.viewer.pdf_cover_separate,
            kadrj_pdf::DEFAULT_PAGE_GAP,
            kadrj_pdf::DEFAULT_SPREAD_GAP,
        );
        self.pdf_layout = Some(layout);
    }

    pub(super) fn refresh_pdf_view_mode(&mut self) -> Task<Message> {
        self.close_pdf_modes_popover();
        self.persist();
        self.sync_pdf_fitter_for_mode();
        self.apply_default_zoom_for_pdf();
        self.pdf_scroll_x = 0.0;
        self.pdf_scroll_y = 0.0;
        self.pending_pdf_scroll_restore = None;
        self.pdf_zoom_debounce = None;
        self.pdf_region_debounce = None;
        self.pdf_regions.clear();
        self.pdf_region_allocs.clear();
        self.pdf_last_region_request.clear();
        self.pdf_region_allocating.clear();
        self.rebuild_pdf_layout_only();
        if let Some(top) = self
            .pdf_layout
            .as_ref()
            .and_then(|l| l.scroll_top_for_page(self.current_page))
        {
            self.pdf_scroll_y = top;
        }
        self.clamp_pdf_scroll();
        let pages_task = self.sync_pdf_visible_pages(true);
        self.sync_pdf_highres_regions();
        pages_task
    }

    fn find_pdf_anchor(&self, cursor: Point) -> Option<(usize, f32, f32)> {
        let layout = self.pdf_layout.as_ref()?;
        let bounds = Size::new(
            self.viewport_size.width as f32,
            self.viewport_size.height as f32,
        );
        let (ox, oy) = pdf_layout_origin(layout, bounds, (self.pdf_scroll_x, self.pdf_scroll_y));
        let doc_x = cursor.x - ox;
        let doc_y = cursor.y - oy;

        let mut best: Option<(usize, f32, f32, f32)> = None;
        for row in &layout.rows {
            for page in &row.pages {
                let dx = if doc_x < page.left {
                    page.left - doc_x
                } else if doc_x > page.left + page.width {
                    doc_x - (page.left + page.width)
                } else {
                    0.0
                };
                let dy = if doc_y < page.top {
                    page.top - doc_y
                } else if doc_y > page.top + page.height {
                    doc_y - (page.top + page.height)
                } else {
                    0.0
                };
                let dist_sq = dx * dx + dy * dy;
                if best.is_none_or(|(_, _, _, best_d)| dist_sq < best_d) {
                    let u = ((doc_x - page.left) / page.width.max(1.0)).clamp(-0.5, 1.5);
                    let v = ((doc_y - page.top) / page.height.max(1.0)).clamp(-0.5, 1.5);
                    best = Some((page.page_index, u, v, dist_sq));
                }
            }
        }
        best.map(|(idx, u, v, _)| (idx, u, v))
    }

    pub(super) fn apply_pdf_zoom(
        &mut self,
        cursor: Option<Point>,
        immediate_render: bool,
        update_fitter: impl FnOnce(&mut ImageFitter, ViewportSize, ReservedSpace),
    ) -> Task<Message> {
        let focus_pt = cursor.unwrap_or_else(|| {
            Point::new(
                (self.viewport_size.width as f32) * 0.5,
                (self.viewport_size.height as f32) * 0.5,
            )
        });
        let anchor = self.find_pdf_anchor(focus_pt);
        update_fitter(&mut self.fitter, self.viewport_size, PDF_RESERVED);
        self.pending_pdf_scroll_restore = None;
        self.rebuild_pdf_layout_only();

        if let (Some((page_idx, u, v)), Some(layout)) = (anchor, &self.pdf_layout)
            && let Some(new_page) = layout
                .rows
                .iter()
                .flat_map(|row| row.pages.iter())
                .find(|page| page.page_index == page_idx)
        {
            let new_doc_x = new_page.left + u * new_page.width;
            let new_doc_y = new_page.top + v * new_page.height;
            self.pdf_scroll_x = PDF_VIEWPORT_PADDING + new_doc_x - focus_pt.x;
            self.pdf_scroll_y = PDF_VIEWPORT_PADDING + new_doc_y - focus_pt.y;
        }
        self.clamp_pdf_scroll();

        if immediate_render {
            self.pdf_zoom_debounce = None;
            self.pdf_region_debounce = None;
            let pages_task = self.sync_pdf_visible_pages(false);
            self.sync_pdf_highres_regions();
            self.refresh_pdf_compress_preview_for_zoom();
            pages_task
        } else {
            self.pdf_zoom_debounce =
                Some(Instant::now() + Duration::from_millis(PDF_ZOOM_DEBOUNCE_MS));
            Task::none()
        }
    }

    pub(crate) fn pdf_render_scale(&self) -> f32 {
        if self.display_scale_factor.is_finite() && self.display_scale_factor > 0.25 {
            self.display_scale_factor.clamp(1.0, 3.0)
        } else {
            1.0
        }
    }

    pub(crate) fn pdf_page_render_key(metric: PdfPageMetric, zoom: f32) -> PdfRenderKey {
        Self::pdf_page_render_key_for_dpi(metric, zoom, 1.25, PDF_INTERACTIVE_MAX_SIDE)
    }

    fn pdf_page_render_key_for_dpi(
        metric: PdfPageMetric,
        zoom: f32,
        dpi_scale: f32,
        max_side: u32,
    ) -> PdfRenderKey {
        let (logical_w, logical_h) = metric.logical_size_at_zoom(zoom);
        let scale = if dpi_scale.is_finite() && dpi_scale > 0.25 {
            dpi_scale
        } else {
            1.0
        };
        let phys_w = (logical_w * scale).round().max(MIN_RENDER_DIM as f32);
        let phys_h = (logical_h * scale).round().max(MIN_RENDER_DIM as f32);
        let cap = (max_side as f32 / phys_w)
            .min(max_side as f32 / phys_h)
            .min(1.0);
        let exact_w = ((phys_w * cap).round() as u32).max(MIN_RENDER_DIM);
        let exact_h = ((phys_h * cap).round() as u32).max(MIN_RENDER_DIM);
        PdfRenderKey::page_exact(metric.index, exact_w, exact_h)
    }

    fn schedule_pdf_page_upload(
        &mut self,
        key: PdfRenderKey,
        page: &PdfRgbaPage,
        tasks: &mut Vec<Task<Message>>,
    ) {
        let already_current = if key.height_px > 0 {
            self.pdf_rendered_sizes.get(&key.page_index) == Some(&(key.width_bucket, key.height_px))
        } else {
            self.pdf_rendered_widths.get(&key.page_index) == Some(&key.width_bucket)
        };
        if already_current {
            return;
        }
        if !self.pdf_allocating.insert(key) {
            return;
        }
        let handle = ImageHandle::from_rgba(page.width, page.height, page.pixels.clone());
        let alloc_handle = handle.clone();
        let generation = self.pdf_generation;
        let reading_mode = self.config.viewer.pdf_reading_mode;
        tasks.push(
            allocate_image(alloc_handle).map(move |res| Message::PdfPageAllocated {
                generation,
                reading_mode,
                key,
                handle: handle.clone(),
                allocation: res.ok(),
            }),
        );
    }

    fn push_pdf_page_request(
        &mut self,
        idx: usize,
        zoom: f32,
        keys: &mut Vec<PdfRenderKey>,
        tasks: &mut Vec<Task<Message>>,
    ) {
        if self
            .rotate
            .pdf_preview
            .as_ref()
            .is_some_and(|preview| preview.page_index == idx)
        {
            return;
        }
        let Some(metric) = self
            .pdf_info
            .as_ref()
            .and_then(|info| info.pages.get(idx).copied())
        else {
            return;
        };
        let key = Self::pdf_page_render_key_for_dpi(
            metric,
            zoom,
            self.pdf_render_scale(),
            self.pdf_max_interactive_side,
        );
        let already_current = if key.height_px > 0 {
            self.pdf_rendered_sizes.get(&idx) == Some(&(key.width_bucket, key.height_px))
        } else {
            self.pdf_rendered_widths.get(&idx) == Some(&key.width_bucket)
        };
        if !already_current && let Some(cached) = self.pdf_cache.get_cached(key) {
            self.schedule_pdf_page_upload(key, &cached, tasks);
        }
        if !keys.contains(&key) {
            keys.push(key);
        }
    }

    fn collect_pdf_thumb_requests(
        &mut self,
        keys: &mut Vec<PdfRenderKey>,
        max_distance: Option<usize>,
    ) {
        let Some(info) = &self.pdf_info else {
            return;
        };
        let mut thumb_order: Vec<usize> = (0..info.page_count).collect();
        thumb_order.sort_by_key(|&idx| idx.abs_diff(self.current_page));
        for idx in thumb_order {
            if max_distance.is_some_and(|limit| idx.abs_diff(self.current_page) > limit) {
                continue;
            }
            if self.pdf_thumbs.contains_key(&idx) {
                continue;
            }
            let thumb_key = PdfRenderKey::thumb(idx, DEFAULT_THUMB_WIDTH);
            if let Some(cached) = self.pdf_cache.get_cached(thumb_key) {
                self.pdf_thumbs.insert(
                    idx,
                    ImageHandle::from_rgba(cached.width, cached.height, cached.pixels.clone()),
                );
            } else if !keys.contains(&thumb_key) {
                keys.push(thumb_key);
            }
        }
    }

    fn collect_pdf_render_requests(
        &mut self,
        zoom: f32,
        tasks: &mut Vec<Task<Message>>,
    ) -> (Vec<PdfRenderKey>, HashSet<usize>) {
        let (Some(page_count), Some(layout)) = (
            self.pdf_info.as_ref().map(|info| info.page_count),
            self.pdf_layout.as_ref(),
        ) else {
            return (Vec::new(), HashSet::new());
        };
        let vp_h = self.viewport_size.height as f32;
        let visible_now = layout.visible_pages(self.pdf_scroll_y, vp_h, 0.0);
        let mut prefetch = layout.visible_pages(self.pdf_scroll_y, vp_h, 900.0);
        let pre_radius = match self.config.viewer.pdf_view_mode {
            PdfViewMode::Spread | PdfViewMode::ContinuousSpread => 4,
            PdfViewMode::Single => 3,
            PdfViewMode::Continuous => 2,
        };
        let pre_start = self.current_page.saturating_sub(pre_radius);
        let pre_end = (self.current_page + pre_radius).min(page_count.saturating_sub(1));
        let mut neighbors: Vec<usize> = (pre_start..=pre_end).collect();
        neighbors.sort_by_key(|&idx| idx.abs_diff(self.current_page));
        for idx in neighbors {
            if !prefetch.contains(&idx) {
                prefetch.push(idx);
            }
        }

        let mut keep_pages = HashSet::with_capacity(visible_now.len() + prefetch.len());
        let mut keys = Vec::new();

        // 1. Immediately visible pages at full interactive clarity.
        for idx in visible_now {
            keep_pages.insert(idx);
            self.push_pdf_page_request(idx, zoom, &mut keys, tasks);
        }

        // 2. Fast low-res fallback previews for nearby pages so rapid flips never flash blank.
        self.collect_pdf_thumb_requests(&mut keys, Some(16));

        // 3. Overscan & neighboring pages at full clarity.
        for idx in prefetch {
            keep_pages.insert(idx);
            self.push_pdf_page_request(idx, zoom, &mut keys, tasks);
        }

        // 4. Remaining sidebar thumbnails in background.
        if self.filmstrip_visible {
            self.collect_pdf_thumb_requests(&mut keys, Some(PDF_THUMB_WINDOW_RADIUS));
        }

        (keys, keep_pages)
    }

    fn evict_pdf_rendered_to_budget(&mut self, keep_pages: &HashSet<usize>) {
        let cur = self.current_page;
        let mut total_bytes: usize = 0;
        let mut candidates: Vec<(usize, usize, usize)> = Vec::new();
        for &idx in self.pdf_rendered.keys() {
            let bytes = self
                .pdf_rendered_sizes
                .get(&idx)
                .map_or(8 * 1024 * 1024, |&(w, h)| {
                    (w as usize)
                        .saturating_mul(h as usize)
                        .saturating_mul(4)
                        .max(1)
                });
            total_bytes = total_bytes.saturating_add(bytes);
            if !keep_pages.contains(&idx) {
                candidates.push((idx.abs_diff(cur), idx, bytes));
            }
        }
        if total_bytes <= self.pdf_rendered_budget_bytes {
            return;
        }
        candidates.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
        for (_, idx, bytes) in candidates {
            if total_bytes <= self.pdf_rendered_budget_bytes {
                break;
            }
            if self.pdf_rendered.remove(&idx).is_some() {
                total_bytes = total_bytes.saturating_sub(bytes);
            }
        }
    }

    pub(crate) fn sync_pdf_visible_pages(&mut self, force_request: bool) -> Task<Message> {
        if self.pdf_info.is_none() || self.pdf_layout.is_none() {
            return Task::none();
        }
        let zoom = self
            .fitter
            .effective_scale(self.viewport_size, PDF_RESERVED) as f32;
        let mut tasks = Vec::new();
        let (keys, keep_pages) = self.collect_pdf_render_requests(zoom, &mut tasks);

        let cur = self.current_page;
        self.evict_pdf_rendered_to_budget(&keep_pages);
        self.pdf_rendered_allocs
            .retain(|idx, _| self.pdf_rendered.contains_key(idx));
        self.pdf_rendered_widths
            .retain(|idx, _| self.pdf_rendered.contains_key(idx));
        self.pdf_rendered_sizes
            .retain(|idx, _| self.pdf_rendered.contains_key(idx));
        self.pdf_thumbs
            .retain(|idx, _| idx.abs_diff(cur) <= PDF_THUMB_WINDOW_RADIUS);
        self.pdf_tools.retain_pages(&keep_pages, cur);

        if force_request || keys != self.pdf_last_request {
            self.pdf_last_request.clone_from(&keys);
            self.pdf_cache.request_pages(self.pdf_generation, &keys);
        }
        self.sync_pdf_visible_text_layers();
        Task::batch(tasks)
    }

    pub(super) fn sync_pdf_highres_regions(&mut self) {
        let Some(layout) = &self.pdf_layout else {
            return;
        };
        let vp_w = self.viewport_size.width as f32;
        let vp_h = self.viewport_size.height as f32;
        if vp_w < 2.0 || vp_h < 2.0 {
            return;
        }
        let bounds = Size::new(vp_w, vp_h);
        let (origin_x, origin_y) =
            pdf_layout_origin(layout, bounds, (self.pdf_scroll_x, self.pdf_scroll_y));
        let base_threshold = (self.pdf_max_interactive_side as f32) * 1.05;
        let dpi_scale = self.pdf_render_scale();

        let mut regions = Vec::new();
        let mut active_region_pages = HashSet::new();
        for row in &layout.rows {
            let row_y = origin_y + row.top;
            if row_y + row.height < -PDF_REGION_OVERSCAN_PX || row_y > vp_h + PDF_REGION_OVERSCAN_PX
            {
                continue;
            }
            for page in &row.pages {
                let page_x = origin_x + page.left;
                let page_y = origin_y + page.top;
                let page_w = page.width.max(1.0);
                let page_h = page.height.max(1.0);
                let max_needed_side = page_w.max(page_h) * dpi_scale;
                if max_needed_side <= base_threshold {
                    continue;
                }
                let rect_left = page_x.max(-PDF_REGION_OVERSCAN_PX);
                let rect_top = page_y.max(-PDF_REGION_OVERSCAN_PX);
                let rect_right = (page_x + page_w).min(vp_w + PDF_REGION_OVERSCAN_PX);
                let rect_bottom = (page_y + page_h).min(vp_h + PDF_REGION_OVERSCAN_PX);
                if rect_right <= rect_left + 1.0 || rect_bottom <= rect_top + 1.0 {
                    continue;
                }
                let region_uv = [
                    ((rect_left - page_x) / page_w).clamp(0.0, 1.0),
                    ((rect_top - page_y) / page_h).clamp(0.0, 1.0),
                    ((rect_right - page_x) / page_w).clamp(0.0, 1.0),
                    ((rect_bottom - page_y) / page_h).clamp(0.0, 1.0),
                ];
                let raw_w = ((rect_right - rect_left) * dpi_scale).round().max(16.0);
                let raw_h = ((rect_bottom - rect_top) * dpi_scale).round().max(16.0);
                let cap = (MAX_REGION_DIM as f32 / raw_w)
                    .min(MAX_REGION_DIM as f32 / raw_h)
                    .min(1.0);
                let out_w = ((raw_w * cap).round() as u32).max(16);
                let out_h = ((raw_h * cap).round() as u32).max(16);
                active_region_pages.insert(page.page_index);
                regions.push(PdfRegionKey::from_uv(
                    page.page_index,
                    region_uv,
                    out_w,
                    out_h,
                ));
            }
        }

        self.pdf_regions
            .retain(|idx, _| active_region_pages.contains(idx));
        self.pdf_region_allocs
            .retain(|idx, _| self.pdf_regions.contains_key(idx));
        if regions != self.pdf_last_region_request {
            self.pdf_last_region_request.clone_from(&regions);
            self.pdf_cache
                .request_regions(self.pdf_generation, &regions);
        }
    }

    pub(crate) fn schedule_pdf_region_debounce(&mut self) {
        let dpi_scale = self.pdf_render_scale();
        let needs_highres = self.pdf_layout.as_ref().is_some_and(|layout| {
            let threshold = (self.pdf_max_interactive_side as f32) * 1.05;
            layout
                .rows
                .iter()
                .flat_map(|row| row.pages.iter())
                .any(|p| p.width.max(p.height) * dpi_scale > threshold)
        });
        if needs_highres {
            self.pdf_region_debounce =
                Some(Instant::now() + Duration::from_millis(PDF_REGION_DEBOUNCE_MS));
        } else {
            self.pdf_region_debounce = None;
            self.sync_pdf_highres_regions();
        }
    }

    pub(super) fn rebuild_pdf_layout_and_request(&mut self) -> Task<Message> {
        self.rebuild_pdf_layout_only();
        self.clamp_pdf_scroll();
        let pages_task = self.sync_pdf_visible_pages(false);
        self.sync_pdf_highres_regions();
        pages_task
    }

    pub(super) fn scroll_pdf_by(&mut self, dx: f32, dy: f32) -> Task<Message> {
        let Some(layout) = &self.pdf_layout else {
            return Task::none();
        };
        let pad2 = PDF_VIEWPORT_PADDING * 2.0;
        let max_y = (layout.total_height + pad2 - self.viewport_size.height as f32).max(0.0);
        let max_x = (layout.total_width + pad2 - self.viewport_size.width as f32).max(0.0);
        let next_y = (self.pdf_scroll_y + dy).clamp(0.0, max_y);
        let next_x = (self.pdf_scroll_x + dx).clamp(0.0, max_x);
        if (next_y - self.pdf_scroll_y).abs() < 0.01 && (next_x - self.pdf_scroll_x).abs() < 0.01 {
            return Task::none();
        }
        self.pending_pdf_scroll_restore = None;
        self.pdf_scroll_y = next_y;
        self.pdf_scroll_x = next_x;
        let mut tasks = Vec::new();
        if let Some(active) =
            layout.active_page_at_scroll(self.pdf_scroll_y, self.viewport_size.height as f32)
            && active != self.current_page
        {
            self.current_page = active;
            self.sync_page_input();
            self.on_pdf_page_changed_for_preview();
            tasks.push(self.ensure_filmstrip_item_visible(false));
        }
        tasks.push(self.sync_pdf_visible_pages(false));
        self.schedule_pdf_region_debounce();
        Task::batch(tasks)
    }

    pub(super) fn handle_doc_scrollbar_ratio(&mut self, ratio: f32) -> Task<Message> {
        let clamped = ratio.clamp(0.0, 1.0);
        if self.is_pdf_active()
            && let Some(layout) = &self.pdf_layout
        {
            let pad2 = PDF_VIEWPORT_PADDING * 2.0;
            let max_y = (layout.total_height + pad2 - self.viewport_size.height as f32).max(0.0);
            if max_y > 1.0 {
                let target_y = clamped * max_y;
                return self.scroll_pdf_by(0.0, target_y - self.pdf_scroll_y);
            }
        }
        let total_pages = self.total_pages();
        if total_pages > 1 {
            let target_page = ((clamped * ((total_pages - 1) as f32)).round() as usize)
                .min(total_pages.saturating_sub(1));
            if target_page != self.current_page {
                return self.select_page(target_page);
            }
        }
        Task::none()
    }

    fn handle_pdf_page_ready(
        &mut self,
        key: PdfRenderKey,
        page: &PdfRgbaPage,
        tasks: &mut Vec<Task<Message>>,
    ) {
        if key.is_thumb {
            let handle = ImageHandle::from_rgba(page.width, page.height, page.pixels.clone());
            if key.page_index == 0
                && let Some(active) = &self.active_path
            {
                self.file_thumbs
                    .entry(active.clone())
                    .or_insert_with(|| handle.clone());
            }
            self.pdf_thumbs.insert(key.page_index, handle);
            return;
        }
        if self
            .rotate
            .pdf_preview
            .as_ref()
            .is_some_and(|preview| preview.page_index == key.page_index)
        {
            return;
        }
        let is_requested = self.pdf_last_request.contains(&key);
        let missing = !self.pdf_rendered.contains_key(&key.page_index);
        let same_width = if key.height_px > 0 {
            self.pdf_rendered_sizes.get(&key.page_index) == Some(&(key.width_bucket, key.height_px))
        } else {
            self.pdf_rendered_widths.get(&key.page_index) == Some(&key.width_bucket)
        };
        if (is_requested && !same_width) || missing {
            self.schedule_pdf_page_upload(key, page, tasks);
        }
    }

    fn handle_pdf_document_opened(
        &mut self,
        info: PdfDocumentInfo,
        tasks: &mut Vec<Task<Message>>,
    ) {
        self.is_loading = false;
        self.pdf_auth.password_needed = false;
        if let Some(prompt) = self.pdf_auth.prompt.take() {
            if let Some(password) = prompt.attempted_password {
                self.pdf_auth
                    .passwords
                    .insert(normalize_file_state_key(&prompt.path), password);
            }
            self.sync_win32_chrome();
        }
        if self.pdf_info.is_some() {
            if !info.has_outline() && self.filmstrip_tab == FilmstripTab::Outline {
                self.filmstrip_tab = FilmstripTab::Pages;
            }
            self.pdf_info = Some(info);
            self.pdf_last_region_request.clear();
            self.pdf_tools.reset_text_request();
            self.sync_pdf_fitter_for_mode();
            self.rebuild_pdf_layout_only();
            self.clamp_pdf_scroll();
            tasks.push(self.sync_pdf_visible_pages(true));
            self.sync_pdf_highres_regions();
            tasks.push(self.spawn_pdf_signature_inspect_task());
            return;
        }
        let saved_state = self.pending_file_state.take();
        let page_idx = match self.pending_target_page {
            TargetPage::First => 0,
            TargetPage::Last => info.page_count.saturating_sub(1),
            TargetPage::Exact(idx) => idx.min(info.page_count.saturating_sub(1)),
        };
        self.current_page = page_idx;
        let is_multipage = info.page_count > 1;
        let primary_dims = info
            .pages
            .get(page_idx)
            .map(|metric| metric.logical_size_at_zoom(1.0));
        self.pdf_info = Some(info);
        self.sync_pdf_fitter_for_mode();
        if let Some(st) = &saved_state
            && !self.fullscreen
        {
            self.apply_saved_fitter_state(st, true);
        } else {
            self.apply_default_zoom_for_pdf();
        }
        self.filmstrip_auto_opened_by_edit = false;
        self.apply_filmstrip_auto_visibility(is_multipage);
        if let Some((page_w, page_h)) = primary_dims {
            tasks.push(self.maybe_autofit_window((page_w.round() as u32, page_h.round() as u32)));
        }
        self.rebuild_pdf_layout_only();
        if let Some(st) = saved_state
            && !self.fullscreen
            && (st.pdf_scroll_x > 0.5 || st.pdf_scroll_y > 0.5)
        {
            self.pdf_scroll_x = st.pdf_scroll_x;
            self.pdf_scroll_y = st.pdf_scroll_y;
        } else if matches!(
            self.config.viewer.pdf_view_mode,
            PdfViewMode::Continuous | PdfViewMode::ContinuousSpread
        ) && let Some(top) = self
            .pdf_layout
            .as_ref()
            .and_then(|layout| layout.scroll_top_for_page(self.current_page))
        {
            self.pdf_scroll_y = top;
        }
        self.clamp_pdf_scroll();
        tasks.push(self.sync_pdf_visible_pages(true));
        tasks.push(self.ensure_filmstrip_item_visible(true));
        tasks.push(self.spawn_pdf_signature_inspect_task());
        if self.edit.pending_reopen_mode.is_some() {
            tasks.push(self.reopen_pending_edit_mode());
        }
        if self.pdf_sign.pending_open_on_load {
            self.pdf_sign.pending_open_on_load = false;
            let is_encrypted = self
                .active_path
                .as_deref()
                .is_some_and(|path| self.session_pdf_password(path).is_some());
            if is_encrypted {
                self.notify_toast(ToastNotice::new(
                    NotificationCategory::Editing,
                    ToastTone::Info,
                    t!("sign.blocked_pdf_encrypted"),
                ));
            } else {
                tasks.push(self.open_pdf_sign_panel());
            }
        }
    }

    pub(super) fn poll_pdf_cache(&mut self, tasks: &mut Vec<Task<Message>>) {
        for pdf_event in self.pdf_cache.poll_events() {
            match pdf_event {
                PdfCacheEvent::DocumentOpened { generation, info }
                    if generation == self.pdf_generation =>
                {
                    self.handle_pdf_document_opened(info, tasks);
                }
                PdfCacheEvent::DocumentFailed {
                    generation,
                    path,
                    error,
                } if generation == self.pdf_generation => {
                    if error == PdfError::PasswordProtected {
                        self.handle_pdf_password_required(path, tasks);
                    } else {
                        self.handle_pdf_document_failed(&error);
                    }
                }
                PdfCacheEvent::PageReady {
                    generation,
                    key,
                    page,
                } if generation == self.pdf_generation => {
                    self.handle_pdf_page_ready(key, &page, tasks);
                }
                PdfCacheEvent::RegionReady {
                    generation,
                    key,
                    page,
                } if generation == self.pdf_generation => {
                    if self.pdf_last_region_request.contains(&key)
                        && self.pdf_region_allocating.insert(key)
                    {
                        let handle =
                            ImageHandle::from_rgba(page.width, page.height, page.pixels.clone());
                        let alloc_handle = handle.clone();
                        let reading_mode = self.config.viewer.pdf_reading_mode;
                        tasks.push(allocate_image(alloc_handle).map(move |res| {
                            Message::PdfRegionAllocated {
                                generation,
                                reading_mode,
                                key,
                                handle: handle.clone(),
                                allocation: res.ok(),
                            }
                        }));
                    }
                }
                PdfCacheEvent::FileThumbReady {
                    thumb_generation,
                    path,
                    page,
                } if thumb_generation == self.file_thumb_generation => {
                    self.file_thumbs.insert(
                        path,
                        ImageHandle::from_rgba(page.width, page.height, page.pixels.clone()),
                    );
                }
                PdfCacheEvent::PreviewPageReady {
                    generation,
                    seq,
                    page_index,
                    page,
                } if generation == self.pdf_generation => {
                    if let Some(task) = self.handle_pdf_preview_page_ready(seq, page_index, &page) {
                        tasks.push(task);
                    }
                }
                PdfCacheEvent::TextReady {
                    generation,
                    page_index,
                    layer,
                } if generation == self.pdf_generation => {
                    self.handle_pdf_text_ready(page_index, layer);
                }
                PdfCacheEvent::SearchFinished {
                    generation,
                    seq,
                    matches,
                } if generation == self.pdf_generation => {
                    tasks.push(self.handle_pdf_search_finished(seq, matches));
                }
                PdfCacheEvent::PageFailed {
                    generation, error, ..
                } if generation == self.pdf_generation => {
                    self.frame_state.stale_visual = None;
                    self.show_toast(ToastTone::Warning, error.to_string(), None);
                }
                _ => {}
            }
        }
    }

    pub(super) fn handle_pdf_page_allocated(
        &mut self,
        generation: u64,
        reading_mode: PdfReadingMode,
        key: PdfRenderKey,
        handle: ImageHandle,
        allocation: Option<Allocation>,
    ) {
        if generation == self.pdf_generation && reading_mode == self.config.viewer.pdf_reading_mode
        {
            self.pdf_allocating.remove(&key);
            self.pdf_rendered.insert(key.page_index, handle);
            self.pdf_rendered_widths
                .insert(key.page_index, key.width_bucket);
            if key.height_px > 0 {
                self.pdf_rendered_sizes
                    .insert(key.page_index, (key.width_bucket, key.height_px));
            } else {
                self.pdf_rendered_sizes.remove(&key.page_index);
            }
            if let Some(gpu_alloc) = allocation {
                self.pdf_rendered_allocs.insert(key.page_index, gpu_alloc);
            }
            if self.frame_state.stale_visual.is_some()
                && (key.page_index == self.current_page
                    || self.pdf_rendered.contains_key(&self.current_page))
            {
                self.frame_state.stale_visual = None;
            }
        }
    }

    pub(super) fn handle_pdf_region_allocated(
        &mut self,
        generation: u64,
        reading_mode: PdfReadingMode,
        key: PdfRegionKey,
        handle: ImageHandle,
        allocation: Option<Allocation>,
    ) {
        if generation == self.pdf_generation
            && reading_mode == self.config.viewer.pdf_reading_mode
            && self.pdf_last_region_request.contains(&key)
        {
            self.pdf_region_allocating.remove(&key);
            self.pdf_regions
                .insert(key.page_index, (handle, key.region_uv()));
            if let Some(gpu_alloc) = allocation {
                self.pdf_region_allocs.insert(key.page_index, gpu_alloc);
            }
        }
    }
}
