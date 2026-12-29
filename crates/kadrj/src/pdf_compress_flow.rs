//! Controllers for open-PDF compression (`on_release` live preview via single-threaded `PdfPageCache`,
//! atomic progress `0..100%`, Save As / Next-to / Replace with `Ctrl+Z` undo) and single-pass parallel
//! multi-page `TIFF -> compressed PDF` export with single-page visual preview.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::Instant;

use iced::Task;
use iced::widget::image::{Allocation, Handle as ImageHandle, allocate as allocate_image};
use kadrj_pdf::PdfRgbaPage;
use kadrj_platform::{NotificationCategory, normalize_file_state_key};
use kadrj_resizer::fs_ops::{commit_temp_file, next_temp_path, save_bytes_atomic, to_fs_path};
use kadrj_resizer::{
    LiveEncoded, MessageLocale, OutputFormat, PdfCompressOptions, PdfCompressOutcome,
    TiffToPdfRequest, compress_pdf_file_with_progress, decode_live_preview_rgba,
    export_tiff_to_pdf_with_progress, prepare_dynamic_page_for_dpi,
};
use kadrj_ui::ToastTone;
use kadrj_viewer::{
    DecodedMedia, FolderWatcher, MAX_PDF_COMPRESS_DPI, MIN_PDF_COMPRESS_DPI, PdfCompressSession,
    PdfCompressSourceInfo, PdfQualityProfile, PdfSaveMode, RgbaFrame, TargetPage,
    TiffPdfExportOutcome, WatchPauseGuard, format_bytes_compact, rgba_frame_to_dynamic,
    with_file_save_lock,
};

use crate::app::{GPU_SYNC_UPLOAD_LIMIT, KadrjApp, Message, PDF_RESERVED};
use crate::compress_flow::{backup_path_to_trash, resizer_locale};
use crate::edit_flow::sanitize_numeric_input;
use crate::notifications::{ToastNotice, toast_delta_from_bytes};
use crate::progress::{ActiveProgress, ProgressKind};
use crate::undo_snapshot::{DiskReplaceUndo, UndoSnapshot, snapshot_original_for_undo_cancellable};

pub(crate) type PdfCacheKey = (u32, u8);
type CachedPdfPreviewBytes = (PdfCacheKey, Arc<Vec<u8>>);

#[derive(Debug)]
pub(crate) struct PdfCompressPanelState {
    pub(crate) session: PdfCompressSession,
    pub(crate) dpi_text: String,
    pub(crate) cached: Option<(PdfCacheKey, PdfCompressOutcome)>,
    cached_preview_bytes: Option<CachedPdfPreviewBytes>,
    pub(crate) preview_page_index: Option<usize>,
    pub(crate) preview_handle: Option<ImageHandle>,
    preview_allocation: Option<Allocation>,
    preview_seq: u64,
    pub(crate) compare_original: bool,
    estimate_seq: u64,
    in_flight_seq: Option<u64>,
    estimate_dirty: bool,
    pub(crate) estimate_progress: Option<ActiveProgress>,
    pub(crate) commit_progress: Option<ActiveProgress>,
    pub(crate) estimating: bool,
    pub(crate) estimate_error: Option<String>,
    pub(crate) committing: bool,
    pub(crate) save_as_generation: Option<u64>,
}

impl PdfCompressPanelState {
    pub(crate) fn clear_preview_handle(&mut self) {
        self.preview_page_index = None;
        self.preview_handle = None;
        self.preview_allocation = None;
        self.preview_seq = 0;
    }

    pub(crate) fn cancel_all(&mut self) {
        if let Some(prog) = self.estimate_progress.take() {
            prog.cancel();
        }
        if let Some(prog) = self.commit_progress.take() {
            prog.cancel();
        }
        self.in_flight_seq = None;
        self.estimate_dirty = false;
        self.estimating = false;
        self.clear_preview_handle();
    }
}

#[derive(Debug, Clone)]
pub struct PdfCompressEstimateResult {
    pub seq: u64,
    pub generation: u64,
    pub key: (u32, u8),
    pub outcome: Result<Option<PdfCompressOutcome>, String>,
}

#[derive(Debug, Clone)]
pub struct PdfCommitOutcome {
    pub output_path: PathBuf,
    pub replaced_in_place: bool,
    pub backed_up_original: bool,
    pub original_bytes: u64,
    pub output_bytes: u64,
    pub not_smaller: bool,
}

#[derive(Debug, Clone)]
pub struct PdfCompressCommitResult {
    pub generation: u64,
    pub source_path: PathBuf,
    pub outcome: Result<Option<PdfCommitOutcome>, String>,
    pub undo_snapshot: Option<UndoSnapshot>,
    pub closed_pdf_handle: bool,
}

#[derive(Debug, Clone)]
pub struct TiffPdfExportResult {
    pub generation: u64,
    pub outcome: Result<Option<TiffPdfExportOutcome>, String>,
}

#[derive(Debug, Clone)]
pub struct TiffPdfPreviewResult {
    pub seq: u64,
    pub generation: u64,
    pub key: (u32, u8),
    pub page_bytes: Option<u64>,
    pub frame: Option<RgbaFrame>,
    pub error: Option<String>,
}

struct PdfCommitJob {
    source_path: PathBuf,
    output_path: PathBuf,
    options: PdfCompressOptions,
    cached: Option<PdfCompressOutcome>,
    replace_original: bool,
    backup_original_to_trash: bool,
    locale: MessageLocale,
    pause_guard: Option<WatchPauseGuard>,
    percent: Arc<AtomicU8>,
    cancel: Arc<AtomicBool>,
}

fn format_pdf_save_err(locale: MessageLocale, err: impl std::fmt::Display) -> String {
    let prefix = locale.pick("Не удалось сохранить PDF", "Failed to save PDF");
    format!("{prefix}: {err}")
}

type PdfWriteOutcome = (Option<UndoSnapshot>, bool);

fn write_pdf_bytes_safely(
    bytes: &[u8],
    job: &PdfCommitJob,
) -> Result<Option<PdfWriteOutcome>, String> {
    with_file_save_lock(&job.output_path, || {
        if job.cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let undo_snapshot = if job.replace_original {
            snapshot_original_for_undo_cancellable(&job.source_path, &job.cancel)
        } else {
            None
        };
        if job.cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        if job.replace_original && job.backup_original_to_trash {
            let parent = job.output_path.parent().unwrap_or_else(|| Path::new(""));
            let tmp_path = next_temp_path(parent);
            let fs_tmp = to_fs_path(&tmp_path);
            if let Err(err) = fs::write(&fs_tmp, bytes) {
                let _ = fs::remove_file(&fs_tmp);
                return Err(format_pdf_save_err(job.locale, err));
            }
            if job.cancel.load(Ordering::Relaxed) {
                let _ = fs::remove_file(&fs_tmp);
                return Ok(None);
            }
            let backed_up = match backup_path_to_trash(&job.source_path) {
                Ok(flag) => flag,
                Err(err) => {
                    let _ = fs::remove_file(&fs_tmp);
                    return Err(err);
                }
            };
            commit_temp_file(&tmp_path, &job.output_path)
                .map_err(|err| format_pdf_save_err(job.locale, err))?;
            return Ok(Some((undo_snapshot, backed_up)));
        }
        save_bytes_atomic(bytes, &job.output_path)
            .map_err(|err| format_pdf_save_err(job.locale, err))?;
        Ok(Some((undo_snapshot, false)))
    })
}

fn execute_pdf_commit(
    mut job: PdfCommitJob,
) -> (
    Result<Option<PdfCommitOutcome>, String>,
    Option<UndoSnapshot>,
) {
    let outcome_res = match job.cached.take() {
        Some(ready) => {
            job.percent.store(90, Ordering::Relaxed);
            Ok(Some(ready))
        }
        None => compress_pdf_file_with_progress(
            &job.source_path,
            job.options,
            job.locale,
            &job.cancel,
            |pct| job.percent.store(pct, Ordering::Relaxed),
        ),
    };
    let compressed = match outcome_res {
        Ok(Some(PdfCompressOutcome::Compressed {
            bytes,
            original_bytes,
            compressed_bytes,
            ..
        })) => (bytes, original_bytes, compressed_bytes),
        Ok(Some(PdfCompressOutcome::NotSmaller {
            original_bytes,
            candidate_bytes,
        })) => {
            drop(job.pause_guard);
            return (
                Ok(Some(PdfCommitOutcome {
                    output_path: job.output_path,
                    replaced_in_place: false,
                    backed_up_original: false,
                    original_bytes,
                    output_bytes: candidate_bytes,
                    not_smaller: true,
                })),
                None,
            );
        }
        Ok(None) => {
            drop(job.pause_guard);
            return (Ok(None), None);
        }
        Err(err) => {
            drop(job.pause_guard);
            return (Err(err), None);
        }
    };

    let (bytes, original_bytes, output_bytes) = compressed;
    if job.cancel.load(Ordering::Relaxed) {
        drop(job.pause_guard);
        return (Ok(None), None);
    }
    let write_res = write_pdf_bytes_safely(&bytes, &job);
    drop(job.pause_guard);
    match write_res {
        Ok(Some((undo_snapshot, backed_up))) => {
            job.percent.store(100, Ordering::Relaxed);
            (
                Ok(Some(PdfCommitOutcome {
                    output_path: job.output_path,
                    replaced_in_place: job.replace_original,
                    backed_up_original: backed_up,
                    original_bytes,
                    output_bytes,
                    not_smaller: false,
                })),
                undo_snapshot,
            )
        }
        Ok(None) => (Ok(None), None),
        Err(err) => (Err(err), None),
    }
}

impl KadrjApp {
    pub(crate) fn open_pdf_compress_panel(&mut self) -> Task<Message> {
        self.close_all_menus_and_popovers();
        if !self.is_pdf_active() || self.compress.is_busy() {
            return Task::none();
        }
        if self.compress.pdf_panel.is_some() && self.compress.pdf_export.is_none() {
            return Task::none();
        }
        let Some(path) = self.active_path.as_deref() else {
            return Task::none();
        };
        let original_bytes = self
            .pdf_info
            .as_ref()
            .map(|info| info.file_size_bytes)
            .or_else(|| fs::metadata(to_fs_path(path)).ok().map(|m| m.len()));
        let page_count = self.total_pages();
        let session = PdfCompressSession::new(
            PdfCompressSourceInfo {
                original_bytes,
                page_count,
            },
            &self.config.resizer,
        );
        let dpi_text = session.dpi().to_string();
        self.compress.close_panel();
        self.compress.pdf_panel = Some(PdfCompressPanelState {
            session,
            dpi_text,
            cached: None,
            cached_preview_bytes: None,
            preview_page_index: None,
            preview_handle: None,
            preview_allocation: None,
            preview_seq: 0,
            compare_original: false,
            estimate_seq: 0,
            in_flight_seq: None,
            estimate_dirty: false,
            estimate_progress: None,
            commit_progress: None,
            estimating: false,
            estimate_error: None,
            committing: false,
            save_as_generation: None,
        });
        let sidebar_task = self.maybe_auto_open_sidebar_for_edit();
        let est_task = self.pdf_compress_estimate();
        Task::batch([sidebar_task, est_task])
    }

    pub(crate) fn on_pdf_page_changed_for_preview(&mut self) {
        if self.compress.pdf_panel.is_none() {
            return;
        }
        if let Some(panel) = self.compress.pdf_panel.as_mut() {
            panel.clear_preview_handle();
        }
        self.request_pdf_compress_preview_for_current_page();
    }

    pub(crate) fn refresh_pdf_compress_preview_for_zoom(&mut self) {
        if self
            .compress
            .pdf_panel
            .as_ref()
            .is_some_and(|panel| panel.preview_handle.is_some())
        {
            self.request_pdf_compress_preview_for_current_page();
        }
    }

    fn request_pdf_compress_preview_for_current_page(&mut self) {
        let Some(metric) = self
            .pdf_info
            .as_ref()
            .and_then(|info| info.pages.get(self.current_page).copied())
        else {
            return;
        };
        let zoom = self
            .fitter
            .effective_scale(self.viewport_size, PDF_RESERVED) as f32;
        let target_width = Self::pdf_page_render_key(metric, zoom).width_bucket;
        let seq = self.compress.next_seq();
        let Some(panel) = self.compress.pdf_panel.as_mut() else {
            return;
        };
        let key = panel.session.cache_key();
        let Some(bytes) = panel
            .cached_preview_bytes
            .as_ref()
            .filter(|(k, _)| *k == key)
            .map(|(_, data)| Arc::clone(data))
        else {
            return;
        };
        panel.preview_seq = seq;
        self.pdf_cache.request_preview_page(
            self.pdf_generation,
            seq,
            bytes,
            self.current_page,
            target_width,
        );
    }

    pub(crate) fn handle_pdf_preview_page_ready(
        &mut self,
        seq: u64,
        page_index: usize,
        page: &PdfRgbaPage,
    ) -> Option<Task<Message>> {
        let panel = self.compress.pdf_panel.as_mut()?;
        if panel.preview_seq != seq || page_index != self.current_page {
            return None;
        }
        let handle = ImageHandle::from_rgba(page.width, page.height, page.pixels.clone());
        if page.pixels.len() > GPU_SYNC_UPLOAD_LIMIT {
            let alloc_handle = handle.clone();
            let generation = self.pdf_generation;
            return Some(allocate_image(alloc_handle).map(move |res| {
                Message::PdfCompressPreviewAllocated {
                    seq,
                    generation,
                    page_index,
                    handle: handle.clone(),
                    allocation: res.ok(),
                }
            }));
        }
        panel.preview_handle = Some(handle);
        panel.preview_allocation = None;
        panel.preview_page_index = Some(page_index);
        None
    }

    pub(crate) fn pdf_compress_apply_profile(
        &mut self,
        profile: PdfQualityProfile,
    ) -> Task<Message> {
        let changed = if let Some(panel) = self.compress.pdf_panel.as_mut() {
            let ch = panel.session.apply_profile(profile);
            panel.dpi_text = panel.session.dpi().to_string();
            if ch {
                panel.estimate_error = None;
            }
            ch
        } else {
            false
        };
        if changed
            || self
                .compress
                .pdf_panel
                .as_ref()
                .is_some_and(|p| p.cached.is_none())
        {
            return self.pdf_compress_estimate();
        }
        Task::none()
    }

    pub(crate) fn pdf_compress_dpi_changed(&mut self, raw: &str) -> Task<Message> {
        let changed = if let Some(panel) = self.compress.pdf_panel.as_mut() {
            let digits = sanitize_numeric_input(raw, false, 3);
            panel.dpi_text.clone_from(&digits);
            if let Ok(val) = digits.parse::<u32>()
                && (MIN_PDF_COMPRESS_DPI..=MAX_PDF_COMPRESS_DPI).contains(&val)
                && panel.session.set_dpi(val)
            {
                panel.estimate_error = None;
                true
            } else {
                false
            }
        } else {
            false
        };
        if changed {
            return self.pdf_compress_estimate();
        }
        Task::none()
    }

    pub(crate) fn pdf_compress_set_quality(&mut self, quality: u8) {
        if let Some(panel) = self.compress.pdf_panel.as_mut()
            && panel.session.set_quality(quality)
        {
            panel.estimate_error = None;
        }
    }

    pub(crate) fn pdf_compress_set_save_mode(&mut self, mode: PdfSaveMode) {
        if let Some(panel) = self.compress.pdf_panel.as_mut() {
            let _ = panel.session.set_save_mode(mode);
        }
    }

    pub(crate) fn pdf_compress_reset(&mut self) -> Task<Message> {
        let changed = if let Some(panel) = self.compress.pdf_panel.as_mut() {
            let ch = panel.session.reset();
            panel.dpi_text = panel.session.dpi().to_string();
            panel.compare_original = false;
            panel.estimate_error = None;
            ch
        } else {
            false
        };
        if changed {
            return self.pdf_compress_estimate();
        }
        Task::none()
    }

    pub(crate) fn pdf_compress_save_defaults(&mut self) {
        let Some(panel) = self.compress.pdf_panel.as_mut() else {
            return;
        };
        panel.session.apply_to_config(&mut self.config.resizer);
        panel
            .session
            .sync_defaults_from_config(&self.config.resizer);
        self.settings_pdf_dpi = self.config.resizer.pdf_compress_dpi.to_string();
        let locale = resizer_locale(self.config.resolved_language());
        let summary = format!(
            "{} DPI · {}%",
            self.config.resizer.pdf_compress_dpi, self.config.resizer.pdf_compress_quality
        );
        self.persist();
        self.notify_toast(
            ToastNotice::new(
                NotificationCategory::Compression,
                ToastTone::Success,
                locale.pick(
                    "Параметры сжатия PDF сохранены",
                    "PDF compression defaults saved",
                ),
            )
            .with_body(summary),
        );
    }

    pub(crate) fn pdf_compress_estimate(&mut self) -> Task<Message> {
        let Some(path) = self.active_path.clone() else {
            return Task::none();
        };
        let generation = self.media_generation;
        let locale = resizer_locale(self.config.resolved_language());
        let seq = self.compress.next_seq();
        let Some(panel) = self.compress.pdf_panel.as_mut() else {
            return Task::none();
        };
        if panel.committing {
            return Task::none();
        }
        let key = panel.session.cache_key();
        if panel.cached.as_ref().is_some_and(|(k, _)| *k == key) {
            if let Some(prog) = panel.estimate_progress.take() {
                prog.cancel();
            }
            panel.estimate_seq = 0;
            panel.in_flight_seq = None;
            panel.estimate_dirty = false;
            panel.estimating = false;
            panel.estimate_error = None;
            if panel.preview_page_index != Some(self.current_page) {
                self.request_pdf_compress_preview_for_current_page();
            }
            return Task::none();
        }
        if panel.in_flight_seq.is_some() {
            if let Some(prog) = &panel.estimate_progress {
                prog.cancel();
            }
            panel.estimate_dirty = true;
            panel.estimating = true;
            panel.estimate_error = None;
            return Task::none();
        }
        panel.estimate_seq = seq;
        panel.in_flight_seq = Some(seq);
        panel.estimate_dirty = false;
        panel.estimating = true;
        panel.estimate_error = None;
        let progress = ActiveProgress::start(ProgressKind::Preview);
        let percent = Arc::clone(&progress.percent);
        let cancel = Arc::clone(&progress.cancel_flag);
        panel.estimate_progress = Some(progress);
        let options = panel.session.options();
        Task::perform(
            async move {
                let outcome =
                    compress_pdf_file_with_progress(&path, options, locale, &cancel, |pct| {
                        percent.store(pct, Ordering::Relaxed);
                    });
                PdfCompressEstimateResult {
                    seq,
                    generation,
                    key,
                    outcome,
                }
            },
            Message::PdfCompressEstimateReady,
        )
    }

    pub(crate) fn handle_pdf_compress_estimate_ready(
        &mut self,
        res: PdfCompressEstimateResult,
    ) -> Task<Message> {
        if res.generation != self.media_generation {
            return Task::none();
        }
        let should_respawn = {
            let Some(panel) = self.compress.pdf_panel.as_mut() else {
                return Task::none();
            };
            if panel.in_flight_seq == Some(res.seq) {
                panel.in_flight_seq = None;
                panel.estimate_progress = None;
            }
            let respawn =
                panel.estimate_dirty && panel.in_flight_seq.is_none() && !panel.committing;
            if !respawn && res.seq == panel.estimate_seq {
                panel.estimating = false;
            }
            respawn
        };
        if should_respawn {
            return self.pdf_compress_estimate();
        }
        let Some(panel) = self.compress.pdf_panel.as_mut() else {
            return Task::none();
        };
        if res.seq != panel.estimate_seq {
            return Task::none();
        }
        match res.outcome {
            Ok(Some(outcome)) => {
                let preview_bytes = match &outcome {
                    PdfCompressOutcome::Compressed { bytes, .. } => Some(Arc::new(bytes.clone())),
                    PdfCompressOutcome::NotSmaller { .. } => None,
                };
                panel.cached = Some((res.key, outcome));
                panel.cached_preview_bytes = preview_bytes.map(|data| (res.key, data));
                panel.estimate_error = None;
                if panel.cached_preview_bytes.is_some() {
                    self.request_pdf_compress_preview_for_current_page();
                } else {
                    panel.clear_preview_handle();
                }
            }
            Ok(None) => {}
            Err(err) => {
                panel.estimate_error = Some(err);
                panel.clear_preview_handle();
            }
        }
        Task::none()
    }

    pub(crate) fn pdf_compress_commit(&mut self) -> Task<Message> {
        if self.compress.is_busy() {
            return Task::none();
        }
        let wants_save_as = self
            .compress
            .pdf_panel
            .as_ref()
            .is_some_and(|p| p.session.save_mode() == PdfSaveMode::SaveAs);
        if wants_save_as {
            return self.open_pdf_compress_save_as_dialog();
        }
        self.spawn_pdf_compress_commit(None)
    }

    fn open_pdf_compress_save_as_dialog(&mut self) -> Task<Message> {
        let Some(source_path) = self.active_path.clone() else {
            return Task::none();
        };
        let generation = self.media_generation;
        let Some(panel) = self.compress.pdf_panel.as_mut() else {
            return Task::none();
        };
        panel.save_as_generation = Some(generation);
        let suggested = panel.session.suggested_save_as_name(&source_path);
        let start_dir = source_path.parent().map(Path::to_path_buf);
        Task::perform(
            async move {
                let mut dialog = rfd::AsyncFileDialog::new()
                    .set_file_name(suggested)
                    .add_filter("PDF", &["pdf"]);
                if let Some(dir) = start_dir {
                    dialog = dialog.set_directory(dir);
                }
                dialog
                    .save_file()
                    .await
                    .map(|handle| handle.path().to_path_buf())
            },
            Message::PdfCompressSaveAsPicked,
        )
    }

    fn handle_pdf_save_as_picked(&mut self, picked: Option<PathBuf>) -> Task<Message> {
        let expected = self
            .compress
            .pdf_panel
            .as_mut()
            .and_then(|p| p.save_as_generation.take());
        let Some(mut target) = picked else {
            return Task::none();
        };
        if expected != Some(self.media_generation) {
            return Task::none();
        }
        if target.extension().is_none() {
            target.set_extension("pdf");
        }
        self.spawn_pdf_compress_commit(Some(target))
    }

    fn spawn_pdf_compress_commit(&mut self, explicit_target: Option<PathBuf>) -> Task<Message> {
        let Some(source_path) = self.active_path.clone() else {
            return Task::none();
        };
        let generation = self.media_generation;
        let locale = resizer_locale(self.config.resolved_language());
        let backup_original_to_trash = self.config.viewer.backup_original_to_trash;
        let pause_guard = self.watcher.as_ref().map(FolderWatcher::pause);
        let Some(panel) = self.compress.pdf_panel.as_mut() else {
            return Task::none();
        };
        if let Some(prog) = panel.estimate_progress.take() {
            prog.cancel();
        }
        panel.estimate_dirty = false;
        panel.committing = true;
        let progress = ActiveProgress::start(ProgressKind::Saving);
        let percent = Arc::clone(&progress.percent);
        let cancel = Arc::clone(&progress.cancel_flag);
        panel.commit_progress = Some(progress);
        let key = panel.session.cache_key();
        let cached = panel
            .cached
            .as_ref()
            .filter(|(k, _)| *k == key)
            .map(|(_, outcome)| outcome.clone());
        let options = panel.session.options();
        let output_path =
            explicit_target.unwrap_or_else(|| panel.session.resolve_output_path(&source_path));
        let same_as_source =
            normalize_file_state_key(&output_path) == normalize_file_state_key(&source_path);
        let replace_original = panel.session.replace_original() || same_as_source;
        if replace_original {
            self.edit.last_self_saved = Some((source_path.clone(), Instant::now()));
            self.pdf_cache.close_document();
        }
        let job = PdfCommitJob {
            source_path: source_path.clone(),
            output_path,
            options,
            cached,
            replace_original,
            backup_original_to_trash,
            locale,
            pause_guard,
            percent,
            cancel,
        };
        Task::perform(
            async move {
                let (outcome, undo_snapshot) = execute_pdf_commit(job);
                PdfCompressCommitResult {
                    generation,
                    source_path,
                    outcome,
                    undo_snapshot,
                    closed_pdf_handle: replace_original,
                }
            },
            Message::PdfCompressCommitted,
        )
    }

    pub(crate) fn handle_pdf_compress_committed(
        &mut self,
        res: PdfCompressCommitResult,
    ) -> Task<Message> {
        let locale = resizer_locale(self.config.resolved_language());
        if res.generation == self.media_generation
            && let Some(panel) = self.compress.pdf_panel.as_mut()
        {
            panel.committing = false;
            panel.commit_progress = None;
        }
        match res.outcome {
            Ok(Some(out)) if out.not_smaller => {
                if res.closed_pdf_handle && res.generation == self.media_generation {
                    self.reopen_pdf_handle_silently();
                }
                self.notify_toast(
                    ToastNotice::new(
                        NotificationCategory::Compression,
                        ToastTone::Info,
                        locale.pick("PDF уже оптимален", "PDF is already optimal"),
                    )
                    .with_body(locale.pick(
                        "Сжатый вариант не меньше оригинала — файл не изменён",
                        "Compressed output is not smaller — file unchanged",
                    ))
                    .background(),
                );
                Task::none()
            }
            Ok(Some(out)) => {
                self.edit.last_self_saved = Some((out.output_path.clone(), Instant::now()));
                if out.replaced_in_place
                    && let Some(snapshot) = res.undo_snapshot
                {
                    self.compress.push_disk_undo(DiskReplaceUndo {
                        active_path: out.output_path.clone(),
                        original_path: res.source_path,
                        snapshot,
                        replaced_in_place: true,
                    });
                }
                let name = out
                    .output_path
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                let before = format_bytes_compact(out.original_bytes, locale);
                let after = format_bytes_compact(out.output_bytes, locale);
                let delta = toast_delta_from_bytes(out.original_bytes, out.output_bytes);
                let mut body = format!("{name} · {before} → {after}");
                if out.replaced_in_place && self.config.show_hints {
                    body.push_str(" · ");
                    body.push_str(locale.pick("Ctrl+Z — вернуть", "Ctrl+Z to undo"));
                } else if out.backed_up_original {
                    body.push_str(" · ");
                    body.push_str(locale.pick("оригинал в корзине", "original in Trash"));
                }
                self.notify_toast(
                    ToastNotice::new(
                        NotificationCategory::Compression,
                        ToastTone::Success,
                        locale.pick("PDF сжат", "PDF compressed"),
                    )
                    .with_body(body)
                    .with_delta(delta)
                    .background(),
                );
                if out.replaced_in_place && res.generation == self.media_generation {
                    self.file_thumbs.remove(&out.output_path);
                    self.compress.close_panel();
                    return self
                        .begin_load_file(out.output_path, TargetPage::Exact(self.current_page));
                }
                if let Some(dir) = self.catalog.dir().map(Path::to_path_buf) {
                    self.spawn_folder_scan(dir, self.active_path.clone());
                }
                Task::none()
            }
            Ok(None) => {
                if res.closed_pdf_handle && res.generation == self.media_generation {
                    self.reopen_pdf_handle_silently();
                }
                Task::none()
            }
            Err(err) => {
                if res.closed_pdf_handle && res.generation == self.media_generation {
                    self.reopen_pdf_handle_silently();
                }
                self.notify_toast(
                    ToastNotice::new(
                        NotificationCategory::Alerts,
                        ToastTone::Danger,
                        locale.pick("Ошибка сжатия PDF", "PDF compression failed"),
                    )
                    .with_body(err)
                    .background(),
                );
                Task::none()
            }
        }
    }

    pub(crate) fn spawn_tiff_pdf_preview(&mut self) -> Task<Message> {
        let generation = self.media_generation;
        let locale = resizer_locale(self.config.resolved_language());
        let seq = self.compress.next_seq();
        let Some(panel) = self.compress.panel.as_mut() else {
            return Task::none();
        };
        if !panel.is_tiff_pdf() || panel.tiff_exporting {
            return Task::none();
        }
        let Some(ts) = panel.tiff_session.as_ref() else {
            return Task::none();
        };
        let key = (ts.effective_dpi(), ts.effective_quality());
        if panel.tiff_preview_key == Some(key) && panel.tiff_preview_handle.is_some() {
            if let Some(prog) = panel.tiff_preview_progress.take() {
                prog.cancel();
            }
            panel.tiff_preview_seq = 0;
            panel.tiff_preview_in_flight = None;
            panel.tiff_preview_dirty = false;
            return Task::none();
        }
        if panel.tiff_preview_in_flight.is_some() {
            if let Some(prog) = &panel.tiff_preview_progress {
                prog.cancel();
            }
            panel.tiff_preview_dirty = true;
            return Task::none();
        }
        panel.tiff_preview_seq = seq;
        panel.tiff_preview_in_flight = Some(seq);
        panel.tiff_preview_dirty = false;
        let progress = ActiveProgress::start(ProgressKind::Preview);
        let percent = Arc::clone(&progress.percent);
        let cancel = Arc::clone(&progress.cancel_flag);
        panel.tiff_preview_progress = Some(progress);
        let source_frame = Arc::clone(&panel.source_frame);
        Task::perform(
            async move {
                if cancel.load(Ordering::Relaxed) {
                    return TiffPdfPreviewResult {
                        seq,
                        generation,
                        key,
                        page_bytes: None,
                        frame: None,
                        error: None,
                    };
                }
                percent.store(20, Ordering::Relaxed);
                let Some(dyn_img) = rgba_frame_to_dynamic(&source_frame) else {
                    return TiffPdfPreviewResult {
                        seq,
                        generation,
                        key,
                        page_bytes: None,
                        frame: None,
                        error: Some(
                            locale
                                .pick("Некорректный кадр страницы TIFF", "Invalid TIFF page frame")
                                .to_string(),
                        ),
                    };
                };
                match prepare_dynamic_page_for_dpi(&dyn_img, key.0, key.1, locale) {
                    Ok(page) => {
                        if cancel.load(Ordering::Relaxed) {
                            return TiffPdfPreviewResult {
                                seq,
                                generation,
                                key,
                                page_bytes: None,
                                frame: None,
                                error: None,
                            };
                        }
                        percent.store(70, Ordering::Relaxed);
                        let encoded = LiveEncoded {
                            bytes: page.jpeg_bytes,
                            width: page.width,
                            height: page.height,
                            format: OutputFormat::Jpg,
                        };
                        let page_bytes = encoded.byte_len();
                        let frame = decode_live_preview_rgba(&encoded, locale)
                            .ok()
                            .and_then(|(w, h, pixels)| RgbaFrame::new(w, h, pixels).ok());
                        percent.store(100, Ordering::Relaxed);
                        TiffPdfPreviewResult {
                            seq,
                            generation,
                            key,
                            page_bytes: Some(page_bytes),
                            frame,
                            error: None,
                        }
                    }
                    Err(err) => TiffPdfPreviewResult {
                        seq,
                        generation,
                        key,
                        page_bytes: None,
                        frame: None,
                        error: Some(err),
                    },
                }
            },
            Message::TiffPdfPreviewReady,
        )
    }

    fn handle_tiff_pdf_preview_ready(&mut self, res: TiffPdfPreviewResult) -> Task<Message> {
        if res.generation != self.media_generation {
            return Task::none();
        }
        let should_respawn = {
            let Some(panel) = self.compress.panel.as_mut() else {
                return Task::none();
            };
            if panel.tiff_preview_in_flight == Some(res.seq) {
                panel.tiff_preview_in_flight = None;
                panel.tiff_preview_progress = None;
            }
            panel.tiff_preview_dirty
                && panel.tiff_preview_in_flight.is_none()
                && !panel.tiff_exporting
        };
        if should_respawn {
            return self.spawn_tiff_pdf_preview();
        }
        let Some(panel) = self.compress.panel.as_mut() else {
            return Task::none();
        };
        if res.seq != panel.tiff_preview_seq || !panel.is_tiff_pdf() {
            return Task::none();
        }
        if res.error.is_some() {
            panel.tiff_preview_handle = None;
            panel.tiff_preview_allocation = None;
            panel.tiff_preview_key = None;
            panel.tiff_preview_page_bytes = None;
            return Task::none();
        }
        if res.page_bytes.is_none() && res.frame.is_none() {
            return Task::none();
        }
        panel.tiff_preview_key = Some(res.key);
        panel.tiff_preview_page_bytes = res.page_bytes;
        if let Some(rgba) = res.frame {
            let needs_alloc = rgba.pixels.len() > GPU_SYNC_UPLOAD_LIMIT;
            let handle = ImageHandle::from_rgba(rgba.width, rgba.height, rgba.into_pixels_vec());
            if needs_alloc {
                let alloc_handle = handle.clone();
                let seq = res.seq;
                let generation = res.generation;
                return allocate_image(alloc_handle).map(move |alloc_res| {
                    Message::TiffPdfPreviewAllocated {
                        seq,
                        generation,
                        handle: handle.clone(),
                        allocation: alloc_res.ok(),
                    }
                });
            }
            panel.tiff_preview_handle = Some(handle);
            panel.tiff_preview_allocation = None;
        }
        Task::none()
    }

    pub(crate) fn start_tiff_pdf_export(&mut self) -> Task<Message> {
        if self.compress.is_busy() {
            return Task::none();
        }
        let wants_save_as = self
            .compress
            .panel
            .as_ref()
            .and_then(|p| p.tiff_session.as_ref())
            .is_some_and(|ts| !ts.save_next_to_source());
        if wants_save_as {
            return self.open_tiff_pdf_save_as_dialog();
        }
        self.spawn_tiff_pdf_export(None)
    }

    fn open_tiff_pdf_save_as_dialog(&mut self) -> Task<Message> {
        let Some(DecodedMedia::MultiPageTiff(doc)) = self.active_media.as_deref() else {
            return Task::none();
        };
        let suggested = kadrj_viewer::TiffPdfExportSession::suggested_save_as_name(doc.path());
        let start_dir = doc.path().parent().map(Path::to_path_buf);
        let generation = self.media_generation;
        let Some(panel) = self.compress.panel.as_mut() else {
            return Task::none();
        };
        panel.tiff_save_as_generation = Some(generation);
        Task::perform(
            async move {
                let mut dialog = rfd::AsyncFileDialog::new()
                    .set_file_name(suggested)
                    .add_filter("PDF", &["pdf"]);
                if let Some(dir) = start_dir {
                    dialog = dialog.set_directory(dir);
                }
                dialog
                    .save_file()
                    .await
                    .map(|handle| handle.path().to_path_buf())
            },
            Message::TiffPdfSaveAsPicked,
        )
    }

    fn handle_tiff_save_as_picked(&mut self, picked: Option<PathBuf>) -> Task<Message> {
        let expected = self
            .compress
            .panel
            .as_mut()
            .and_then(|p| p.tiff_save_as_generation.take());
        let Some(mut target) = picked else {
            return Task::none();
        };
        if expected != Some(self.media_generation) {
            return Task::none();
        }
        if target.extension().is_none() {
            target.set_extension("pdf");
        }
        self.spawn_tiff_pdf_export(Some(target))
    }

    fn spawn_tiff_pdf_export(&mut self, explicit_target: Option<PathBuf>) -> Task<Message> {
        let Some(DecodedMedia::MultiPageTiff(doc)) = self.active_media.as_deref().cloned() else {
            return Task::none();
        };
        let generation = self.media_generation;
        let locale = resizer_locale(self.config.resolved_language());
        let pause_guard = self.watcher.as_ref().map(FolderWatcher::pause);
        let Some(panel) = self.compress.panel.as_mut() else {
            return Task::none();
        };
        let Some(ts) = panel.tiff_session.as_ref() else {
            return Task::none();
        };
        let dpi = ts.effective_dpi();
        let quality = ts.effective_quality();
        if let Some(prog) = panel.tiff_preview_progress.take() {
            prog.cancel();
        }
        panel.tiff_preview_dirty = false;
        panel.tiff_exporting = true;
        let progress = ActiveProgress::start(ProgressKind::Exporting);
        let percent = Arc::clone(&progress.percent);
        let cancel = Arc::clone(&progress.cancel_flag);
        panel.tiff_export_progress = Some(progress);
        let source_path = doc.path().to_path_buf();
        Task::perform(
            async move {
                let lock_path = explicit_target.as_deref().unwrap_or(&source_path);
                let req = TiffToPdfRequest {
                    source_path: &source_path,
                    target_path: explicit_target.as_deref(),
                    dpi,
                    quality,
                    locale,
                };
                let outcome = with_file_save_lock(lock_path, || {
                    export_tiff_to_pdf_with_progress(&req, &cancel, |pct| {
                        percent.store(pct, Ordering::Relaxed);
                    })
                })
                .map(|opt| {
                    opt.map(|out| TiffPdfExportOutcome {
                        output_path: out.output_path,
                        pages_exported: out.pages_exported,
                        original_bytes: out.original_bytes,
                        output_bytes: out.output_bytes,
                    })
                });
                drop(pause_guard);
                TiffPdfExportResult {
                    generation,
                    outcome,
                }
            },
            Message::TiffPdfExportCompleted,
        )
    }

    pub(crate) fn handle_tiff_pdf_export_completed(
        &mut self,
        res: TiffPdfExportResult,
    ) -> Task<Message> {
        let locale = resizer_locale(self.config.resolved_language());
        if res.generation == self.media_generation
            && let Some(panel) = self.compress.panel.as_mut()
        {
            panel.tiff_exporting = false;
            panel.tiff_export_progress = None;
        }
        match res.outcome {
            Ok(Some(out)) => {
                self.edit.last_self_saved = Some((out.output_path.clone(), Instant::now()));
                let name = out
                    .output_path
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                let after = format_bytes_compact(out.output_bytes, locale);
                let body = format!(
                    "{name} · {} {} · {after}",
                    out.pages_exported,
                    locale.pick("стр.", "p.")
                );
                self.notify_toast(
                    ToastNotice::new(
                        NotificationCategory::Compression,
                        ToastTone::Success,
                        locale.pick("TIFF экспортирован в PDF", "TIFF exported to PDF"),
                    )
                    .with_body(body)
                    .background(),
                );
                if let Some(dir) = self.catalog.dir().map(Path::to_path_buf) {
                    self.spawn_folder_scan(dir, self.active_path.clone());
                }
            }
            Ok(None) => {}
            Err(err) => {
                self.notify_toast(
                    ToastNotice::new(
                        NotificationCategory::Alerts,
                        ToastTone::Danger,
                        locale.pick("Ошибка экспорта в PDF", "PDF export failed"),
                    )
                    .with_body(err)
                    .background(),
                );
            }
        }
        Task::none()
    }

    fn tiff_pdf_save_defaults(&mut self) {
        let Some(panel) = self.compress.panel.as_mut() else {
            return;
        };
        let Some(ts) = panel.tiff_session.as_mut() else {
            return;
        };
        ts.apply_to_config(&mut self.config.resizer);
        ts.sync_defaults_from_config(&self.config.resizer);
        self.settings_pdf_dpi = self.config.resizer.pdf_compress_dpi.to_string();
        let locale = resizer_locale(self.config.resolved_language());
        let summary = format!(
            "{} DPI · {}%",
            self.config.resizer.pdf_compress_dpi, self.config.resizer.pdf_compress_quality
        );
        self.persist();
        self.notify_toast(
            ToastNotice::new(
                NotificationCategory::Compression,
                ToastTone::Success,
                locale.pick(
                    "Параметры сжатия PDF сохранены",
                    "PDF compression defaults saved",
                ),
            )
            .with_body(summary),
        );
    }

    fn try_update_pdf_message(&mut self, slot: &mut Option<Message>) -> Option<Task<Message>> {
        let message = slot.take()?;
        match message {
            Message::PdfCompressApplyProfile(prof) => Some(self.pdf_compress_apply_profile(prof)),
            Message::PdfCompressDpiChanged(raw) => Some(self.pdf_compress_dpi_changed(&raw)),
            Message::PdfCompressSetQuality(q) => {
                self.pdf_compress_set_quality(q);
                Some(Task::none())
            }
            Message::PdfCompressQualityReleased => Some(self.pdf_compress_estimate()),
            Message::PdfCompressSetSaveMode(mode) => {
                self.pdf_compress_set_save_mode(mode);
                Some(Task::none())
            }
            Message::PdfCompressToggleCompare => {
                if let Some(panel) = self.compress.pdf_panel.as_mut() {
                    panel.compare_original = !panel.compare_original;
                }
                Some(Task::none())
            }
            Message::PdfCompressEstimateReady(res) => {
                Some(self.handle_pdf_compress_estimate_ready(res))
            }
            Message::PdfCompressPreviewAllocated {
                seq,
                generation,
                page_index,
                handle,
                allocation,
            } => {
                if generation == self.pdf_generation
                    && page_index == self.current_page
                    && let Some(panel) = self.compress.pdf_panel.as_mut()
                    && panel.preview_seq == seq
                {
                    panel.preview_handle = Some(handle);
                    panel.preview_allocation = allocation;
                    panel.preview_page_index = Some(page_index);
                }
                Some(Task::none())
            }
            Message::PdfCompressSaveDefaults => {
                self.pdf_compress_save_defaults();
                Some(Task::none())
            }
            Message::PdfCompressReset => Some(self.pdf_compress_reset()),
            Message::PdfCompressCommit => Some(self.pdf_compress_commit()),
            Message::PdfCompressSaveAsPicked(path) => Some(self.handle_pdf_save_as_picked(path)),
            Message::PdfCompressCommitted(res) => Some(self.handle_pdf_compress_committed(res)),
            other => {
                *slot = Some(other);
                None
            }
        }
    }

    fn try_update_tiff_pdf_message(&mut self, slot: &mut Option<Message>) -> Option<Task<Message>> {
        let message = slot.take()?;
        match message {
            Message::OpenTiffPdfExport => Some(self.open_tiff_pdf_export_panel()),
            Message::OpenTiffExport => Some(self.open_tiff_export_panel()),
            Message::TiffPdfApplyProfile(profile) => {
                if let Some(panel) = self.compress.panel.as_mut()
                    && let Some(ts) = panel.tiff_session.as_mut()
                {
                    let _ = ts.apply_profile(profile);
                    panel.tiff_dpi_text = ts.effective_dpi().to_string();
                }
                Some(self.spawn_tiff_pdf_preview())
            }
            Message::TiffPdfDpiChanged(raw) => {
                let mut valid = false;
                if let Some(panel) = self.compress.panel.as_mut()
                    && let Some(ts) = panel.tiff_session.as_mut()
                {
                    let digits = sanitize_numeric_input(&raw, false, 3);
                    panel.tiff_dpi_text.clone_from(&digits);
                    if let Ok(val) = digits.parse::<u32>()
                        && (MIN_PDF_COMPRESS_DPI..=MAX_PDF_COMPRESS_DPI).contains(&val)
                    {
                        ts.set_custom_dpi(val);
                        valid = true;
                    }
                }
                if valid {
                    return Some(self.spawn_tiff_pdf_preview());
                }
                Some(Task::none())
            }
            Message::TiffPdfSetQuality(q) => {
                if let Some(panel) = self.compress.panel.as_mut()
                    && let Some(ts) = panel.tiff_session.as_mut()
                {
                    ts.set_custom_quality(q);
                }
                Some(Task::none())
            }
            Message::TiffPdfQualityReleased => Some(self.spawn_tiff_pdf_preview()),
            Message::TiffPdfToggleSaveNextTo => {
                if let Some(panel) = self.compress.panel.as_mut()
                    && let Some(ts) = panel.tiff_session.as_mut()
                {
                    let next = !ts.save_next_to_source();
                    let _ = ts.set_save_next_to_source(next);
                }
                Some(Task::none())
            }
            Message::TiffPdfSaveDefaults => {
                self.tiff_pdf_save_defaults();
                Some(Task::none())
            }
            Message::TiffPdfPreviewReady(res) => Some(self.handle_tiff_pdf_preview_ready(res)),
            Message::TiffPdfPreviewAllocated {
                seq,
                generation,
                handle,
                allocation,
            } => {
                if generation == self.media_generation
                    && let Some(panel) = self.compress.panel.as_mut()
                    && panel.tiff_preview_seq == seq
                {
                    panel.tiff_preview_handle = Some(handle);
                    panel.tiff_preview_allocation = allocation;
                }
                Some(Task::none())
            }
            Message::TiffPdfExportCommit => Some(self.start_tiff_pdf_export()),
            Message::TiffPdfSaveAsPicked(path) => Some(self.handle_tiff_save_as_picked(path)),
            Message::TiffPdfExportCompleted(res) => {
                Some(self.handle_tiff_pdf_export_completed(res))
            }
            other => {
                *slot = Some(other);
                None
            }
        }
    }

    pub(crate) fn try_update_pdf_and_tiff_message(
        &mut self,
        slot: &mut Option<Message>,
    ) -> Option<Task<Message>> {
        self.try_update_pdf_message(slot)
            .or_else(|| self.try_update_tiff_pdf_message(slot))
            .or_else(|| self.try_update_pdf_export_message(slot))
    }
}
