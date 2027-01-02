//! Media loading, GPU frame transitions, TIFF/SVG decoding, folder watching, and file actions
//! for [`KadrjApp`].

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use iced::Task;
use iced::widget::image::{Allocation, Handle as ImageHandle, allocate as allocate_image};
use kadrj_pdf::DEFAULT_THUMB_WIDTH;
use kadrj_platform::{
    ClipboardRgba, NotificationCategory, TaskbarState, copy_rgba_image, folder_position_state,
    paste_rgba_image, query_folder_sort_async,
};
use kadrj_resizer::resize_rgba_raw;
use kadrj_ui::ToastTone;
use kadrj_viewer::{
    CatalogSort, DEFAULT_SVG_MAX_RENDER_SIDE, DecodedMedia, FolderCatalog, FolderWatcher,
    LazyTiffDocument, MediaKind, PreloadOutcome, RgbaFrame, TargetPage, TiffPageOutcome,
    WatchEvent, classify_path_with_magic, read_properties,
};
use rust_i18n::t;

use crate::edit_flow::{PendingUnsavedAction, filter_edit_mode_for_file_switch};
use crate::notifications::ToastNotice;
use crate::rotate_flow::AfterRotateFlush;

use super::types::{
    BgScanResult, FilmstripTab, FrameTransitionState, PendingImageCommit, StaleVisual, SvgOverlay,
    TiffDownscaleOverlay,
};
use super::{GPU_SYNC_UPLOAD_LIMIT, KadrjApp, Message, PendingImageZoom};

const SVG_RERENDER_DEBOUNCE_MS: u64 = 60;
const SVG_SUPERSAMPLE: f32 = 1.5;
const SVG_OVERSCAN_PX: f32 = 96.0;
const TIFF_DOWNSCALE_DEBOUNCE_MS: u64 = 50;
const TIFF_DOWNSCALE_MAX_SIDE: u32 = 4096;

#[derive(Debug, Clone)]
pub(crate) struct TiffEditUpdate {
    pub(crate) page_index: usize,
    pub(crate) frame: RgbaFrame,
    pub(crate) page_thumb: Option<RgbaFrame>,
    pub(crate) reindexed: Result<LazyTiffDocument, String>,
}

pub(crate) fn reindex_tiff_after_edit_bg(
    doc: Option<LazyTiffDocument>,
    page_index: usize,
    frame: &RgbaFrame,
) -> Option<TiffEditUpdate> {
    let doc = doc?;
    let reindexed = doc
        .reindex_after_page_edit(page_index, Some(frame.clone()))
        .map_err(|err| err.to_string());
    let page_thumb =
        (reindexed.is_ok() && page_index > 0).then(|| LazyTiffDocument::make_page_thumb(frame));
    Some(TiffEditUpdate {
        page_index,
        frame: frame.clone(),
        page_thumb,
        reindexed,
    })
}

#[derive(Debug, Clone, Copy)]
pub(super) struct FolderThumbGate {
    pub(super) filmstrip_visible: bool,
    pub(super) fullscreen: bool,
    pub(super) has_doc_tabs: bool,
    pub(super) tab: FilmstripTab,
    pub(super) catalog_len: usize,
}

#[must_use]
pub(super) const fn should_enqueue_folder_thumbs(gate: FolderThumbGate) -> bool {
    gate.catalog_len > 0
        && gate.filmstrip_visible
        && !gate.fullscreen
        && (!gate.has_doc_tabs || matches!(gate.tab, FilmstripTab::Files))
}

impl KadrjApp {
    pub(crate) fn open_target_path(&mut self, path: PathBuf, rescan_folder: bool) -> Task<Message> {
        if self.is_non_rotate_save_busy() {
            return Task::none();
        }
        if let Some(task) = self.flush_rotation_before(AfterRotateFlush::OpenTarget {
            path: path.clone(),
            rescan_folder,
        }) {
            return task;
        }
        if let Some(task) = self.intercept_unsaved_annotations(PendingUnsavedAction::OpenTarget {
            path: path.clone(),
            rescan_folder,
        }) {
            return task;
        }
        if self.has_uncommitted_changes() {
            self.edit.pending_unsaved = Some(PendingUnsavedAction::OpenTarget {
                path,
                rescan_folder,
            });
            return Task::none();
        }
        let (target_file, target_dir) = if path.is_dir() {
            (None, Some(path))
        } else {
            let parent = path.parent().map(Path::to_path_buf);
            (Some(path), parent)
        };

        self.close_all_menus_and_popovers();
        self.pending_delete_confirm = None;

        let mut tasks = Vec::new();
        if let Some(file_path) = target_file.clone() {
            tasks.push(self.begin_load_file(file_path, TargetPage::First));
        }

        if rescan_folder && let Some(dir) = target_dir {
            self.spawn_folder_scan(dir, target_file);
        }

        Task::batch(tasks)
    }

    pub(crate) fn spawn_folder_scan(&mut self, dir: PathBuf, target_file: Option<PathBuf>) {
        self.watcher = FolderWatcher::watch(&dir).ok();
        let fallback_sort = CatalogSort {
            field: self.config.viewer.fallback_sort_field.into(),
            descending: self.config.viewer.fallback_sort_descending,
        };
        if self.config.viewer.follow_file_manager_sort {
            self.rt.channels.fm_sort_rx = Some(query_folder_sort_async(dir.clone()));
        } else {
            self.rt.channels.fm_sort_rx = None;
        }

        let (tx, rx) = mpsc::channel();
        self.rt.channels.catalog_rx = Some(rx);
        let _ = thread::Builder::new()
            .name("kadrj-folder-scan".to_string())
            .spawn(move || {
                if let Ok(catalog) =
                    FolderCatalog::scan_dir(&dir, target_file.as_deref(), fallback_sort)
                {
                    let _ = tx.send(BgScanResult { catalog });
                }
            });
    }

    fn capture_stale_visual(&mut self) {
        if self.frame_state.stale_visual.is_some() {
            return;
        }
        if let Some(layout) = self.pdf_layout.take()
            && (!self.pdf_rendered.is_empty() || !self.pdf_thumbs.is_empty())
        {
            self.frame_state.stale_visual = Some(StaleVisual::Pdf {
                layout,
                scroll: (self.pdf_scroll_x, self.pdf_scroll_y),
                current_page: self.current_page,
                rendered_pages: std::mem::take(&mut self.pdf_rendered),
                _rendered_allocs: std::mem::take(&mut self.pdf_rendered_allocs),
                thumb_pages: std::mem::take(&mut self.pdf_thumbs),
                region_overlays: std::mem::take(&mut self.pdf_regions),
                _region_allocs: std::mem::take(&mut self.pdf_region_allocs),
            });
            return;
        }
        if let Some(handle) = self.active_handle.take() {
            let fit = self
                .fitter
                .compute(self.viewport_size, self.active_image_reserved_space());
            self.frame_state.stale_visual = Some(StaleVisual::Image {
                handle,
                _allocation: self.frame_state.active_allocation.take(),
                fit,
                backdrop: self.config.viewer.backdrop,
            });
        }
    }

    pub(crate) fn begin_load_file(
        &mut self,
        path: PathBuf,
        target_page: TargetPage,
    ) -> Task<Message> {
        self.record_active_file_state();
        self.capture_stale_visual();
        self.frame_state.pending_image = None;
        let is_pdf_target = classify_path_with_magic(&path) == Some(MediaKind::Pdf);
        let preserve_edit_mode =
            filter_edit_mode_for_file_switch(self.take_edit_mode_for_file_switch(), is_pdf_target);
        self.pending_boundary_nav = None;
        self.pending_delete_confirm = None;
        self.tiff.cache.close_document();
        self.tiff.pending_state = None;
        self.tiff.active_is_tiff = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("tif") || ext.eq_ignore_ascii_case("tiff"));
        self.tiff.clear_downscale();
        let saved_state = self
            .config
            .viewer
            .remember_file_state
            .then(|| self.file_states.get(&path).cloned())
            .flatten();
        let effective_target = match (&saved_state, target_page) {
            (Some(st), TargetPage::First) if st.page_index > 0 => TargetPage::Exact(st.page_index),
            _ => target_page,
        };
        self.pending_file_state = saved_state;
        self.media_generation = self.media_generation.saturating_add(1);
        let generation = self.media_generation;
        self.active_path = Some(path.clone());
        self.load_error = None;
        self.active_media = None;
        self.active_handle = None;
        self.frame_state.active_allocation = None;
        self.frame_state.active_is_pdf = is_pdf_target;
        self.source_rgba = None;
        self.active_rgba = None;
        self.active_properties = None;
        self.reset_edit_state_for_switch(preserve_edit_mode, is_pdf_target);
        self.reset_annotations();
        if preserve_edit_mode.is_none() {
            self.maybe_restore_sidebar_after_edit();
        }
        self.pending_target_page = effective_target;
        self.current_page = 0;
        self.anim.reset();
        self.svg_state.clear();
        self.tiff_thumbs.clear();
        self.file_thumb_worker.reset_tiff_pages();
        self.filmstrip_last_revealed = None;
        self.pdf_zoom_debounce = None;
        self.pdf_scroll_x = 0.0;
        self.pdf_scroll_y = 0.0;
        self.pending_pdf_scroll_restore = None;

        let props_path = path.clone();
        let props_task = Task::perform(
            async move { read_properties(&props_path).ok() },
            move |props| Message::PropertiesLoaded { generation, props },
        );

        if is_pdf_target {
            self.clear_pdf_buffers();
            if self.pdf_auth.prompt.take().is_some() {
                self.sync_win32_chrome();
            }
            self.pdf_auth.password_needed = false;
            self.filmstrip_tab = FilmstripTab::Pages;
            self.is_loading = true;
            let password = self.session_pdf_password(&path);
            self.pdf_generation = self.pdf_cache.open_document_with_password(path, password);
            return props_task;
        }

        self.pdf_auth.prompt = None;
        self.pdf_auth.password_needed = false;
        self.pdf_cache.close_document();
        self.clear_pdf_buffers();

        if let Some(cached) = self.preloader.get_cached(&path) {
            let page_task = self.activate_decoded_media(&cached, effective_target);
            self.refocus_preloader();
            return Task::batch([props_task, page_task]);
        }

        self.is_loading = true;
        if let Some(idx) = self.catalog.select_path(&path) {
            let paths: Vec<PathBuf> = self
                .catalog
                .entries()
                .iter()
                .map(|e| e.path.clone())
                .collect();
            self.preloader
                .set_focus(idx, &paths, self.config.viewer.loop_folder);
        } else {
            self.preloader
                .set_focus(0, std::slice::from_ref(&path), false);
        }
        let scroll_task = self.ensure_filmstrip_item_visible(true);
        Task::batch([props_task, scroll_task])
    }

    pub(super) fn refocus_preloader(&mut self) {
        if let Some(idx) = self.catalog.current_index() {
            let paths: Vec<PathBuf> = self
                .catalog
                .entries()
                .iter()
                .map(|e| e.path.clone())
                .collect();
            self.preloader
                .set_focus(idx, &paths, self.config.viewer.loop_folder);
            self.update_taskbar_position();
        }
    }

    pub(crate) fn update_taskbar_position(&mut self) {
        if !self.config.viewer.taskbar_progress {
            self.taskbar.clear(None);
            return;
        }
        let state = match self.catalog.current_index() {
            Some(idx) => folder_position_state(idx, self.catalog.len()),
            None => TaskbarState::Hidden,
        };
        self.taskbar.set_state(None, state);
    }

    fn apply_committed_frame(
        &mut self,
        commit: PendingImageCommit,
        allocation: Option<Allocation>,
    ) -> Task<Message> {
        let prev_dims = self
            .active_rgba
            .as_ref()
            .map(|prev| (prev.width, prev.height));
        let dims = (commit.transformed.width, commit.transformed.height);
        self.frame_state.stale_visual = None;
        self.source_rgba = Some(commit.source);
        self.active_handle = Some(commit.handle);
        self.frame_state.active_allocation = allocation;
        self.active_rgba = Some(commit.transformed);
        self.tiff.clear_downscale();

        match commit.zoom {
            PendingImageZoom::DefaultImage => {
                self.fitter.set_content_size(dims.0, dims.1);
                self.apply_default_zoom_for_image();
            }
            PendingImageZoom::SavedState(st) => {
                self.fitter.set_content_size(dims.0, dims.1);
                if self.fullscreen {
                    self.apply_default_zoom_for_image();
                } else {
                    self.apply_saved_fitter_state(&st, false);
                }
            }
            PendingImageZoom::KeepIfSameDims => {
                self.fitter.set_content_size(dims.0, dims.1);
                if prev_dims != Some(dims) || self.fullscreen {
                    if self.is_editing_tool_active() || self.is_compress_panel_open() {
                        self.fitter
                            .set_allow_upscale_on_fit(self.image_fit_allows_upscale());
                        self.fitter.set_fit_window();
                    } else {
                        self.apply_default_zoom_for_image();
                    }
                }
            }
            PendingImageZoom::FitEdit { allow_upscale } => {
                self.fitter.set_content_size(dims.0, dims.1);
                self.fitter.set_allow_upscale_on_fit(allow_upscale);
                self.fitter.set_fit_window();
            }
            PendingImageZoom::Unchanged => {}
        }

        let mut tasks = Vec::new();
        if commit.autofit {
            tasks.push(self.maybe_autofit_window(dims));
        }
        if commit.rerender_svg {
            tasks.push(self.maybe_rerender_svg());
        }
        if self.tiff.active_is_tiff {
            tasks.push(self.maybe_downscale_tiff());
        }
        Task::batch(tasks)
    }

    pub(crate) fn schedule_frame_commit(
        &mut self,
        source: RgbaFrame,
        displayed: RgbaFrame,
        zoom: PendingImageZoom,
        autofit: bool,
        rerender_svg: bool,
    ) -> Task<Message> {
        let needs_gpu_alloc = displayed.pixels.len() > GPU_SYNC_UPLOAD_LIMIT;
        let handle =
            ImageHandle::from_rgba(displayed.width, displayed.height, displayed.to_pixels_vec());
        self.frame_state.active_image_seq = self.frame_state.active_image_seq.saturating_add(1);
        let seq = self.frame_state.active_image_seq;
        let generation = self.media_generation;
        let alloc_handle = needs_gpu_alloc.then(|| handle.clone());
        let commit = PendingImageCommit {
            seq,
            handle,
            source,
            transformed: displayed,
            zoom,
            autofit,
            rerender_svg,
        };
        if let Some(gpu_handle) = alloc_handle {
            self.frame_state.pending_image = Some(commit);
            allocate_image(gpu_handle).map(move |res| Message::ImageFrameAllocated {
                seq,
                generation,
                allocation: res.ok(),
            })
        } else {
            self.frame_state.pending_image = None;
            self.apply_committed_frame(commit, None)
        }
    }

    fn activate_decoded_media(
        &mut self,
        media: &Arc<DecodedMedia>,
        target_page: TargetPage,
    ) -> Task<Message> {
        self.is_loading = false;
        self.load_error = None;
        self.pdf_sign.pending_open_on_load = false;
        let saved_state = self.pending_file_state.take();
        let pages = media.page_count().max(1);
        let page_idx = match target_page {
            TargetPage::First => 0,
            TargetPage::Last => pages.saturating_sub(1),
            TargetPage::Exact(idx) => idx.min(pages.saturating_sub(1)),
        };
        self.current_page = page_idx;
        self.apply_filmstrip_auto_visibility(pages > 1);

        self.svg_state.clear();
        self.active_media = Some(Arc::clone(media));

        let mut tasks = vec![self.ensure_filmstrip_item_visible(true)];
        if let DecodedMedia::MultiPageTiff(doc) = media.as_ref() {
            let doc_clone = doc.clone();
            self.tiff
                .cache
                .open_document(self.media_generation, doc_clone.clone(), page_idx);
            if doc_clone.page_count() > 1 {
                self.insert_tiff_thumb_ready(0, doc_clone.first_thumb());
                self.sync_tiff_page_thumbs();
            }
            if page_idx > 0 {
                self.tiff.pending_state = saved_state;
                if let Some(cached) = self.tiff.cache.get_cached(self.media_generation, page_idx) {
                    tasks.push(self.commit_tiff_page_frame(cached));
                } else {
                    self.is_loading = true;
                }
                return Task::batch(tasks);
            }
        }
        let reopen_edit = self.edit.pending_reopen_mode.is_some();
        let zoom = if reopen_edit {
            PendingImageZoom::FitEdit {
                allow_upscale: self.image_fit_allows_upscale(),
            }
        } else if let Some(st) = saved_state
            && !self.fullscreen
        {
            PendingImageZoom::SavedState(st)
        } else {
            PendingImageZoom::DefaultImage
        };
        let is_svg = matches!(media.as_ref(), DecodedMedia::VectorSvg(_));
        let primary = media.primary_frame().clone();
        tasks.push(self.schedule_frame_commit(primary.clone(), primary, zoom, true, is_svg));
        if reopen_edit {
            tasks.push(self.reopen_pending_edit_mode());
        }
        Task::batch(tasks)
    }

    pub(crate) fn schedule_svg_rerender(&mut self) {
        if self.is_image_unedited()
            && self
                .active_media
                .as_ref()
                .is_some_and(|media| matches!(media.as_ref(), DecodedMedia::VectorSvg(_)))
        {
            self.svg_state.debounce =
                Some(Instant::now() + Duration::from_millis(SVG_RERENDER_DEBOUNCE_MS));
        }
    }

    pub(crate) fn schedule_tiff_downscale(&mut self) {
        if self.tiff.active_is_tiff && !self.is_pdf_active() && self.is_image_unedited() {
            self.tiff.downscale_debounce =
                Some(Instant::now() + Duration::from_millis(TIFF_DOWNSCALE_DEBOUNCE_MS));
        }
    }

    pub(super) fn maybe_downscale_tiff(&mut self) -> Task<Message> {
        if !self.tiff.active_is_tiff
            || self.is_pdf_active()
            || !self.is_image_unedited()
            || self.is_compress_panel_open()
        {
            self.tiff.clear_downscale();
            return Task::none();
        }
        let Some(frame) = self.active_rgba.as_ref() else {
            return Task::none();
        };
        let fit = self
            .fitter
            .compute(self.viewport_size, self.active_image_reserved_space());
        let scale = self.pdf_render_scale();
        let target_w = ((fit.display_width as f32) * scale).round().max(16.0) as u32;
        let target_h = ((fit.display_height as f32) * scale).round().max(16.0) as u32;
        let target_w = target_w.min(TIFF_DOWNSCALE_MAX_SIDE);
        let target_h = target_h.min(TIFF_DOWNSCALE_MAX_SIDE);
        if target_w + 4 >= frame.width && target_h + 4 >= frame.height {
            self.tiff.clear_downscale();
            return Task::none();
        }
        let seq = self.frame_state.active_image_seq;
        let key = (seq, target_w, target_h);
        if self.tiff.downscale_last_target == Some(key) {
            return Task::none();
        }
        self.tiff.downscale_last_target = Some(key);
        let src = frame.clone();
        let generation = self.media_generation;
        Task::perform(
            async move {
                resize_rgba_raw(src.width, src.height, src.as_bytes(), target_w, target_h)
                    .and_then(|pixels| RgbaFrame::new(target_w, target_h, pixels).ok())
            },
            move |frame| Message::TiffDownscaled {
                generation,
                seq,
                frame,
            },
        )
    }

    pub(super) fn maybe_rerender_svg(&mut self) -> Task<Message> {
        if !self.is_image_unedited() {
            return Task::none();
        }
        let Some(media) = self.active_media.as_ref() else {
            return Task::none();
        };
        let DecodedMedia::VectorSvg(doc) = media.as_ref() else {
            return Task::none();
        };
        let vp_w = self.viewport_size.width as f32;
        let vp_h = self.viewport_size.height as f32;
        if vp_w < 2.0 || vp_h < 2.0 {
            return Task::none();
        }
        let fit = self
            .fitter
            .compute(self.viewport_size, self.active_image_reserved_space());
        let dest_w = (fit.display_width as f32).max(1.0);
        let dest_h = (fit.display_height as f32).max(1.0);
        let dest_x = (vp_w - dest_w) * 0.5 + fit.pan_x as f32;
        let dest_y = (vp_h - dest_h) * 0.5 + fit.pan_y as f32;

        let left = (dest_x.max(-SVG_OVERSCAN_PX)).max(dest_x);
        let top = (dest_y.max(-SVG_OVERSCAN_PX)).max(dest_y);
        let right = (dest_x + dest_w).min(vp_w + SVG_OVERSCAN_PX);
        let bottom = (dest_y + dest_h).min(vp_h + SVG_OVERSCAN_PX);
        if right <= left || bottom <= top {
            return Task::none();
        }

        let region_uv = [
            ((left - dest_x) / dest_w).clamp(0.0, 1.0),
            ((top - dest_y) / dest_h).clamp(0.0, 1.0),
            ((right - dest_x) / dest_w).clamp(0.0, 1.0),
            ((bottom - dest_y) / dest_h).clamp(0.0, 1.0),
        ];
        let raw_w = ((right - left) * SVG_SUPERSAMPLE).round().max(1.0);
        let raw_h = ((bottom - top) * SVG_SUPERSAMPLE).round().max(1.0);
        let cap = (DEFAULT_SVG_MAX_RENDER_SIDE as f32 / raw_w)
            .min(DEFAULT_SVG_MAX_RENDER_SIDE as f32 / raw_h)
            .min(1.0);
        let out_w = ((raw_w * cap).round() as u32).max(1);
        let out_h = ((raw_h * cap).round() as u32).max(1);
        let cache_key = (region_uv.map(|v| (v * 1000.0).round() as i32), out_w, out_h);
        if self.svg_state.last_region == Some(cache_key) {
            return Task::none();
        }
        self.svg_state.last_region = Some(cache_key);
        let doc_clone = doc.clone();
        let generation = self.media_generation;
        Task::perform(
            async move {
                doc_clone
                    .render_region(region_uv, out_w, out_h)
                    .map_err(|err| err.to_string())
            },
            move |frame| Message::SvgRerendered {
                generation,
                region_uv,
                frame,
            },
        )
    }

    fn should_enqueue_folder_thumbs_now(&self) -> bool {
        should_enqueue_folder_thumbs(FolderThumbGate {
            filmstrip_visible: self.filmstrip_visible,
            fullscreen: self.fullscreen,
            has_doc_tabs: self.sidebar_has_doc_tabs(),
            tab: self.filmstrip_tab,
            catalog_len: self.catalog.len(),
        })
    }

    fn dispatch_folder_thumbs_queue(&mut self) {
        self.file_thumbs_pending = false;
        let focus_idx = self.catalog.current_index().unwrap_or(0);
        let mut indices: Vec<usize> = (0..self.catalog.len()).collect();
        indices.sort_by_key(|&idx| idx.abs_diff(focus_idx));

        let mut image_paths = Vec::new();
        let mut pdf_paths = Vec::new();
        for idx in indices {
            let entry = &self.catalog.entries()[idx];
            if self.file_thumbs.contains_key(&entry.path) {
                continue;
            }
            if entry.kind == MediaKind::Pdf {
                pdf_paths.push(entry.path.clone());
            } else {
                image_paths.push(entry.path.clone());
            }
        }
        self.file_thumb_worker.enqueue(&image_paths);
        self.pdf_cache
            .enqueue_file_thumbs(&pdf_paths, DEFAULT_THUMB_WIDTH);
    }

    pub(crate) fn maybe_enqueue_pending_folder_thumbs(&mut self) {
        if self.file_thumbs_pending && self.should_enqueue_folder_thumbs_now() {
            self.dispatch_folder_thumbs_queue();
        }
    }

    fn enqueue_folder_thumbs(&mut self, same_folder: bool) {
        if same_folder {
            let valid: HashSet<&Path> = self
                .catalog
                .entries()
                .iter()
                .map(|entry| entry.path.as_path())
                .collect();
            self.file_thumbs
                .retain(|path, _| valid.contains(path.as_path()));
        } else {
            self.file_thumbs.clear();
            self.file_thumb_worker.reset_for_folder();
            self.file_thumb_generation = self.pdf_cache.reset_file_thumbs();
        }

        if !self.should_enqueue_folder_thumbs_now() {
            self.file_thumbs_pending = !self.catalog.is_empty();
            return;
        }
        self.dispatch_folder_thumbs_queue();
    }

    pub(super) fn poll_catalog_and_watcher(&mut self, tasks: &mut Vec<Task<Message>>) {
        if let Some(rx) = &self.rt.channels.catalog_rx
            && let Ok(scan) = rx.try_recv()
        {
            self.rt.channels.catalog_rx = None;
            let same_folder =
                self.catalog.dir().is_some() && self.catalog.dir() == scan.catalog.dir();
            self.catalog = scan.catalog;
            if let Some(active) = self.active_path.as_deref() {
                let _ = self.catalog.select_path(active);
            }
            self.compress.prune_missing_files();
            self.enqueue_folder_thumbs(same_folder);
            if self.active_path.is_none()
                && let Some(first) = self.catalog.current()
            {
                let path = first.path.clone();
                tasks.push(self.begin_load_file(path, TargetPage::First));
            } else {
                self.refocus_preloader();
                self.sync_page_input();
                tasks.push(self.ensure_filmstrip_item_visible(true));
            }
        }

        if let Some(rx) = &self.rt.channels.fm_sort_rx
            && let Ok(sort_opt) = rx.try_recv()
        {
            self.rt.channels.fm_sort_rx = None;
            if let Some(fm_sort) = sort_opt {
                self.catalog.apply_sort(fm_sort.into());
                self.refocus_preloader();
            }
        }

        if let Some(watcher) = &self.watcher {
            for event in watcher.poll_events() {
                match event {
                    WatchEvent::FolderChanged => {
                        if self.is_recent_in_place_save() {
                            continue;
                        }
                        if let Some(dir) = self.catalog.dir().map(Path::to_path_buf) {
                            let target = self.active_path.clone();
                            self.spawn_folder_scan(dir, target);
                        }
                    }
                    WatchEvent::FileModified(modified_path) => {
                        let active_busy = self.active_path.as_deref()
                            == Some(modified_path.as_path())
                            && (self.is_saving()
                                || !self.rotate.is_idle()
                                || self.has_unsaved_edits()
                                || self.is_editing_tool_active()
                                || self.is_compress_panel_open()
                                || self.pdf_sign.is_busy()
                                || self.is_annotate_active()
                                || self.has_unsaved_annotations());
                        if self.is_recent_self_save(&modified_path) || active_busy {
                            continue;
                        }
                        self.preloader.invalidate_path(&modified_path);
                        if self.should_enqueue_folder_thumbs_now() {
                            self.file_thumb_worker.refresh(&modified_path);
                        } else {
                            self.file_thumbs.remove(&modified_path);
                            self.file_thumb_worker.invalidate(&modified_path);
                            self.file_thumbs_pending = !self.catalog.is_empty();
                        }
                        self.compress.clear_disk_undo_for_path(&modified_path);
                        if self.active_path.as_deref() == Some(modified_path.as_path()) {
                            tasks.push(self.begin_load_file(
                                modified_path,
                                TargetPage::Exact(self.current_page),
                            ));
                        }
                    }
                }
            }
        }
    }

    pub(super) fn poll_preload_and_pdf(&mut self, tasks: &mut Vec<Task<Message>>) {
        for event in self.preloader.poll_events() {
            if self.active_path.as_deref() == Some(event.path.as_path()) {
                match event.outcome {
                    PreloadOutcome::Ready(media) => {
                        let target = self.pending_target_page;
                        tasks.push(self.activate_decoded_media(&media, target));
                    }
                    PreloadOutcome::Failed(err) => {
                        self.is_loading = false;
                        self.load_error = Some(err);
                        self.frame_state.stale_visual = None;
                        self.edit.active_tool = None;
                        self.compress.close_panel();
                        self.edit.pending_reopen_mode = None;
                        self.maybe_restore_sidebar_after_edit();
                    }
                }
            }
        }

        self.poll_tiff_cache(tasks);
        self.poll_pdf_cache(tasks);
    }

    pub(super) fn open_file_dialog(&self) -> Task<Message> {
        if self.is_non_rotate_save_busy() {
            return Task::none();
        }
        let start_dir = self.catalog.dir().map(Path::to_path_buf);
        Task::perform(
            async move {
                let mut dialog = rfd::AsyncFileDialog::new();
                if let Some(dir) = start_dir {
                    dialog = dialog.set_directory(dir);
                }
                dialog
                    .pick_file()
                    .await
                    .map(|handle| handle.path().to_path_buf())
            },
            Message::FileDialogPicked,
        )
    }

    pub(super) fn copy_active_image(&mut self) {
        let Some(frame) = self.current_annotated_rgba() else {
            return;
        };
        if let Ok(clip) = ClipboardRgba::new(
            frame.width as usize,
            frame.height as usize,
            frame.into_pixels_vec(),
        ) && copy_rgba_image(&clip).is_ok()
        {
            self.notify_toast(ToastNotice::new(
                NotificationCategory::Clipboard,
                ToastTone::Success,
                t!("msg.copied_image"),
            ));
        }
    }

    pub(crate) fn paste_clipboard_image(&mut self) -> Task<Message> {
        if self.is_non_rotate_save_busy() {
            return Task::none();
        }
        if let Some(task) = self.flush_rotation_before(AfterRotateFlush::PasteClipboard) {
            return task;
        }
        if let Some(task) = self.intercept_unsaved_annotations(PendingUnsavedAction::PasteClipboard)
        {
            return task;
        }
        if self.has_uncommitted_changes() {
            self.edit.pending_unsaved = Some(PendingUnsavedAction::PasteClipboard);
            return Task::none();
        }
        let Ok(clip) = paste_rgba_image() else {
            return Task::none();
        };
        let Ok(frame) = RgbaFrame::new(clip.width as u32, clip.height as u32, clip.bytes) else {
            return Task::none();
        };
        self.capture_stale_visual();
        self.pdf_cache.close_document();
        self.clear_pdf_buffers();
        self.pdf_auth.prompt = None;
        self.pdf_auth.password_needed = false;
        self.tiff.cache.close_document();
        self.tiff.pending_state = None;
        self.tiff.active_is_tiff = false;
        self.tiff.clear_downscale();
        self.frame_state.active_is_pdf = false;
        self.active_path = None;
        self.svg_state.clear();
        self.reset_edit_state();
        self.reset_annotations();
        self.pending_delete_confirm = None;
        self.maybe_restore_sidebar_after_edit();
        self.apply_filmstrip_auto_visibility(false);
        self.active_media = Some(Arc::new(DecodedMedia::Static(frame.clone())));
        self.notify_toast(ToastNotice::new(
            NotificationCategory::Clipboard,
            ToastTone::Info,
            t!("msg.pasted_image"),
        ));
        self.schedule_frame_commit(
            frame.clone(),
            frame,
            PendingImageZoom::DefaultImage,
            false,
            false,
        )
    }

    pub(crate) fn clear_viewer_after_empty_catalog(&mut self) {
        self.active_path = None;
        self.active_media = None;
        self.active_handle = None;
        self.source_rgba = None;
        self.active_rgba = None;
        self.active_properties = None;
        self.reset_edit_state();
        self.reset_annotations();
        self.tiff.cache.close_document();
        self.tiff.pending_state = None;
        self.tiff.active_is_tiff = false;
        self.tiff.clear_downscale();
        self.frame_state = FrameTransitionState::default();
        self.pdf_cache.close_document();
        self.clear_pdf_buffers();
        self.pdf_auth.prompt = None;
        self.pdf_auth.password_needed = false;
        self.pdf_zoom_debounce = None;
        self.svg_state.clear();
        self.maybe_restore_sidebar_after_edit();
        self.file_thumbs_pending = false;
        self.apply_filmstrip_auto_visibility(false);
        self.update_taskbar_position();
    }

    pub(crate) fn commit_tiff_page_frame(&mut self, rgba: RgbaFrame) -> Task<Message> {
        self.is_loading = false;
        let reopen_edit = self.edit.pending_reopen_mode.is_some();
        let saved_tiff = self.tiff.pending_state.take();
        let zoom = if reopen_edit {
            PendingImageZoom::FitEdit {
                allow_upscale: self.image_fit_allows_upscale(),
            }
        } else if let Some(st) = saved_tiff
            && !self.fullscreen
        {
            PendingImageZoom::SavedState(st)
        } else {
            PendingImageZoom::KeepIfSameDims
        };
        let commit_task = self.schedule_frame_commit(rgba.clone(), rgba, zoom, true, false);
        if reopen_edit {
            return Task::batch([commit_task, self.reopen_pending_edit_mode()]);
        }
        commit_task
    }

    pub(crate) fn active_tiff_doc(&self) -> Option<LazyTiffDocument> {
        match self.active_media.as_deref() {
            Some(DecodedMedia::MultiPageTiff(doc)) => Some(doc.clone()),
            _ => None,
        }
    }

    pub(crate) fn apply_tiff_page_edit_update(&mut self, update: TiffEditUpdate) -> bool {
        let Ok(new_doc) = update.reindexed else {
            return false;
        };
        self.active_media = Some(Arc::new(DecodedMedia::MultiPageTiff(new_doc.clone())));
        self.tiff.cache.update_document_after_page_edit(
            self.media_generation,
            new_doc.clone(),
            update.page_index,
            Some(update.frame),
            self.current_page,
        );
        self.file_thumb_worker.reset_tiff_pages();
        if update.page_index == 0 {
            self.insert_tiff_thumb_ready(0, new_doc.first_thumb());
        } else if let Some(thumb) = update.page_thumb {
            self.insert_tiff_thumb_ready(update.page_index, &thumb);
        } else {
            self.tiff_thumbs.remove(&update.page_index);
        }
        self.sync_tiff_page_thumbs();
        true
    }

    fn handle_tiff_page_error(&mut self, err: String) {
        self.is_loading = false;
        self.frame_state.stale_visual = None;
        self.edit.active_tool = None;
        self.compress.close_panel();
        self.edit.pending_reopen_mode = None;
        self.maybe_restore_sidebar_after_edit();
        if self.active_handle.is_none() {
            self.load_error = Some(err.clone());
        }
        self.show_toast(ToastTone::Warning, err, None);
    }

    fn poll_tiff_cache(&mut self, tasks: &mut Vec<Task<Message>>) {
        for ev in self.tiff.cache.poll_events() {
            if ev.generation != self.media_generation {
                continue;
            }
            match ev.outcome {
                TiffPageOutcome::Ready { frame, thumb } => {
                    if !self.tiff_thumbs.contains_key(&ev.page_index) {
                        self.insert_tiff_thumb_ready(ev.page_index, &thumb);
                    }
                    if ev.page_index == self.current_page {
                        tasks.push(self.commit_tiff_page_frame(frame));
                    }
                }
                TiffPageOutcome::Failed(err) => {
                    if ev.page_index == self.current_page {
                        self.handle_tiff_page_error(err);
                    }
                }
            }
        }
    }

    fn handle_tiff_downscaled(
        &self,
        generation: u64,
        seq: u64,
        frame: Option<RgbaFrame>,
    ) -> Task<Message> {
        if generation == self.media_generation
            && seq == self.frame_state.active_image_seq
            && self.tiff.active_is_tiff
            && self.is_image_unedited()
            && let Some(rgba) = frame
        {
            let handle = ImageHandle::from_rgba(rgba.width, rgba.height, rgba.into_pixels_vec());
            let alloc_handle = handle.clone();
            return allocate_image(alloc_handle).map(move |res| Message::TiffDownscaleAllocated {
                generation,
                seq,
                handle: handle.clone(),
                allocation: res.ok(),
            });
        }
        Task::none()
    }

    pub(super) fn handle_async_media_message(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::SvgRerendered {
                generation,
                region_uv,
                frame,
            } => {
                if generation == self.media_generation
                    && self.is_image_unedited()
                    && let Ok(rgba) = frame
                {
                    let handle =
                        ImageHandle::from_rgba(rgba.width, rgba.height, rgba.into_pixels_vec());
                    let alloc_handle = handle.clone();
                    return allocate_image(alloc_handle).map(move |res| {
                        Message::SvgOverlayAllocated {
                            generation,
                            region_uv,
                            handle: handle.clone(),
                            allocation: res.ok(),
                        }
                    });
                }
                Task::none()
            }
            Message::ImageFrameAllocated {
                seq,
                generation,
                allocation,
            } => {
                if generation == self.media_generation
                    && self
                        .frame_state
                        .pending_image
                        .as_ref()
                        .is_some_and(|pending| pending.seq == seq)
                    && let Some(commit) = self.frame_state.pending_image.take()
                {
                    return self.apply_committed_frame(commit, allocation);
                }
                Task::none()
            }
            Message::SvgOverlayAllocated {
                generation,
                region_uv,
                handle,
                allocation,
            } => {
                if generation == self.media_generation && self.is_image_unedited() {
                    self.svg_state.overlay = Some(SvgOverlay {
                        handle,
                        region_uv,
                        _allocation: allocation,
                    });
                }
                Task::none()
            }
            Message::TiffDownscaled {
                generation,
                seq,
                frame,
            } => self.handle_tiff_downscaled(generation, seq, frame),
            Message::TiffDownscaleAllocated {
                generation,
                seq,
                handle,
                allocation,
            } => {
                if generation == self.media_generation && seq == self.frame_state.active_image_seq {
                    self.tiff.downscale_overlay = Some(TiffDownscaleOverlay {
                        handle,
                        _allocation: allocation,
                    });
                }
                Task::none()
            }
            Message::PdfPageAllocated {
                generation,
                reading_mode,
                key,
                handle,
                allocation,
            } => {
                self.handle_pdf_page_allocated(generation, reading_mode, key, handle, allocation);
                Task::none()
            }
            Message::PdfRegionAllocated {
                generation,
                reading_mode,
                key,
                handle,
                allocation,
            } => {
                self.handle_pdf_region_allocated(generation, reading_mode, key, handle, allocation);
                Task::none()
            }
            Message::PropertiesLoaded { generation, props } => {
                if generation == self.media_generation {
                    self.active_properties = props;
                }
                Task::none()
            }
            Message::SaveAsDialogPicked(path) => self.handle_save_as_picked(path),
            Message::EditSaveCompleted(result) => self.handle_save_completed(result),
            Message::RotateSaveCompleted(result) => self.handle_rotate_save_completed(result),
            Message::PdfRotateSaveCompleted(result) => {
                self.handle_pdf_rotate_save_completed(result)
            }
            Message::TiffPageDeleteCompleted(result) => {
                self.handle_tiff_page_delete_completed(result)
            }
            _ => Task::none(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{FilmstripTab, FolderThumbGate, should_enqueue_folder_thumbs};

    #[test]
    fn lazy_folder_thumbs_wait_for_visible_files_tab() {
        let base = FolderThumbGate {
            filmstrip_visible: true,
            fullscreen: false,
            has_doc_tabs: false,
            tab: FilmstripTab::Files,
            catalog_len: 5,
        };
        assert!(!should_enqueue_folder_thumbs(FolderThumbGate {
            filmstrip_visible: false,
            ..base
        }));
        assert!(!should_enqueue_folder_thumbs(FolderThumbGate {
            fullscreen: true,
            ..base
        }));
        assert!(!should_enqueue_folder_thumbs(FolderThumbGate {
            has_doc_tabs: true,
            tab: FilmstripTab::Pages,
            ..base
        }));
        assert!(!should_enqueue_folder_thumbs(FolderThumbGate {
            catalog_len: 0,
            ..base
        }));
        assert!(should_enqueue_folder_thumbs(FolderThumbGate {
            tab: FilmstripTab::Pages,
            ..base
        }));
        assert!(should_enqueue_folder_thumbs(FolderThumbGate {
            has_doc_tabs: true,
            ..base
        }));
    }
}
