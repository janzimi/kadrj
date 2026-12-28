//! Unified resize & live compression controller for `KadrjApp`: cached exact resize,
//! debounced in-memory size estimation, live GPU-allocated visual preview, `EditHistory`
//! apply, Explorer preset pinning, and atomic save with recycle-bin backup.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use iced::Task;
use iced::widget::image::{Allocation, Handle as ImageHandle, allocate as allocate_image};
use kadrj_platform::{ResolvedLanguage, TrashError, move_to_trash, normalize_file_state_key};
use kadrj_resizer::fs_ops::{remove_file_force, to_fs_path};
use kadrj_resizer::{
    DynamicImage, LiveCommitOutcome, LiveEncoded, MessageLocale, OutputFormat, commit_live_encoded,
    commit_live_encoded_with_backup, commit_live_to_path, decode_live_preview_rgba,
    encode_live_image, prepare_resized_exact,
};
use kadrj_ui::ToastTone;
use kadrj_viewer::{
    CompressSession, CompressSourceInfo, DecodedMedia, FolderWatcher, ResizePreset,
    ResizePresetAxis, ResizeUnits, RgbaFrame, SaveAsReason, SaveError, SavePolicy, TargetPage,
    TiffPdfExportSession, WatchPauseGuard, format_bytes_compact, format_delta_label,
    format_quick_badge, overwrite_policy, read_properties, rgba_frame_to_dynamic,
    with_file_save_lock,
};
use rust_i18n::t;

use crate::app::{GPU_SYNC_UPLOAD_LIMIT, KadrjApp, Message, PendingImageZoom};
use crate::edit_flow::{ActiveEditModeKind, PendingUnsavedAction, sanitize_numeric_input};
use crate::pdf_compress_flow::PdfCompressPanelState;
use crate::pdf_export_flow::PdfExportPanelState;
use crate::progress::{ActiveProgress, ProgressKind};
use crate::rotate_flow::AfterRotateFlush;
use crate::undo_snapshot::{
    DiskReplaceUndo, UndoSnapshot, restore_snapshot_to_path_with_progress,
    snapshot_original_for_undo,
};

const ESTIMATE_DEBOUNCE_FAST_MS: u64 = 90;
const ESTIMATE_DEBOUNCE_AVIF_MS: u64 = 280;
const MAX_DISK_UNDO_RAM_BYTES: usize = 128 * 1024 * 1024;
const MAX_DISK_UNDO_TEMP_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_DISK_UNDO_ENTRIES: usize = 16;

pub(crate) type EncodeKey = (u32, u32, OutputFormat, u8);

#[derive(Debug)]
pub(crate) struct CompressPanelState {
    pub(crate) session: CompressSession,
    pub(crate) width_text: String,
    pub(crate) height_text: String,
    pub(crate) source_frame: Arc<RgbaFrame>,
    resized_cache: Option<((u32, u32), Arc<DynamicImage>)>,
    pub(crate) cached_encoded: Option<(EncodeKey, LiveEncoded)>,
    pub(crate) preview_handle: Option<ImageHandle>,
    preview_allocation: Option<Allocation>,
    pub(crate) preview_dims: Option<(u32, u32)>,
    preview_key: Option<EncodeKey>,
    pub(crate) user_interacted: bool,
    pub(crate) compare_original: bool,
    estimate_seq: u64,
    in_flight_seq: Option<u64>,
    estimate_dirty: bool,
    estimate_due: Option<Instant>,
    pub(crate) estimating: bool,
    pub(crate) estimate_error: Option<String>,
    pub(crate) committing: bool,
    save_as_generation: Option<u64>,
    saved_revision: u64,
    pub(crate) tiff_session: Option<TiffPdfExportSession>,
    pub(crate) tiff_dpi_text: String,
    pub(crate) tiff_exporting: bool,
    pub(crate) tiff_preview_key: Option<(u32, u8)>,
    pub(crate) tiff_preview_handle: Option<ImageHandle>,
    pub(crate) tiff_preview_allocation: Option<Allocation>,
    pub(crate) tiff_preview_page_bytes: Option<u64>,
    pub(crate) tiff_preview_seq: u64,
    pub(crate) tiff_preview_in_flight: Option<u64>,
    pub(crate) tiff_preview_dirty: bool,
    pub(crate) tiff_preview_progress: Option<ActiveProgress>,
    pub(crate) tiff_export_progress: Option<ActiveProgress>,
    pub(crate) tiff_save_as_generation: Option<u64>,
}

impl CompressPanelState {
    pub(crate) const fn is_tiff_pdf(&self) -> bool {
        self.tiff_session.is_some()
    }

    fn clear_preview(&mut self) {
        self.preview_handle = None;
        self.preview_allocation = None;
        self.preview_dims = None;
        self.preview_key = None;
    }

    pub(crate) fn clear_tiff_preview(&mut self) {
        self.tiff_preview_handle = None;
        self.tiff_preview_allocation = None;
        self.tiff_preview_key = None;
        self.tiff_preview_page_bytes = None;
        self.tiff_preview_in_flight = None;
        self.tiff_preview_dirty = false;
        if let Some(prog) = self.tiff_preview_progress.take() {
            prog.cancel();
        }
        self.tiff_preview_seq = 0;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CompressReopenSpec {
    format: OutputFormat,
    quality: u8,
    units: ResizeUnits,
    preset_axis: ResizePresetAxis,
    lock_aspect: bool,
    no_upscale: bool,
    from_edit_flow: bool,
    tiff_dpi: u32,
    tiff_quality: u8,
    tiff_save_next_to: bool,
}

impl CompressReopenSpec {
    pub(crate) const fn without_edit_flow(mut self) -> Self {
        self.from_edit_flow = false;
        self
    }
}

#[derive(Debug, Default)]
pub(crate) struct CompressState {
    pub(crate) panel: Option<CompressPanelState>,
    pub(crate) pdf_panel: Option<PdfCompressPanelState>,
    pub(crate) pdf_export: Option<PdfExportPanelState>,
    disk_undos: Vec<DiskReplaceUndo>,
    pub(crate) undo_restoring: bool,
    pub(crate) undo_restore_progress: Option<ActiveProgress>,
    next_seq: u64,
}

impl CompressState {
    pub(crate) fn next_seq(&mut self) -> u64 {
        self.next_seq = self.next_seq.saturating_add(1).max(1);
        self.next_seq
    }

    pub(crate) const fn is_panel_open(&self) -> bool {
        self.panel.is_some() || self.pdf_panel.is_some() || self.pdf_export.is_some()
    }

    pub(crate) fn is_busy(&self) -> bool {
        self.undo_restoring
            || self.panel.as_ref().is_some_and(|p| {
                p.committing
                    || p.save_as_generation.is_some()
                    || p.tiff_exporting
                    || p.tiff_save_as_generation.is_some()
            })
            || self
                .pdf_panel
                .as_ref()
                .is_some_and(|p| p.committing || p.save_as_generation.is_some())
            || self
                .pdf_export
                .as_ref()
                .is_some_and(|p| p.exporting || p.dialog_generation.is_some())
    }

    pub(crate) fn has_pending_work(&self) -> bool {
        self.undo_restoring
            || self.undo_restore_progress.is_some()
            || self.panel.as_ref().is_some_and(|p| {
                p.estimate_due.is_some()
                    || p.in_flight_seq.is_some()
                    || p.estimating
                    || p.committing
                    || p.tiff_exporting
                    || p.tiff_preview_in_flight.is_some()
                    || p.tiff_preview_progress.is_some()
                    || p.tiff_export_progress.is_some()
            })
            || self.pdf_panel.as_ref().is_some_and(|p| {
                p.estimating
                    || p.committing
                    || p.estimate_progress.is_some()
                    || p.commit_progress.is_some()
            })
            || self
                .pdf_export
                .as_ref()
                .is_some_and(|p| p.exporting || p.progress.is_some())
    }

    pub(crate) fn close_panel(&mut self) {
        if let Some(panel) = self.panel.as_mut() {
            panel.clear_tiff_preview();
            if let Some(prog) = panel.tiff_export_progress.take() {
                prog.cancel();
            }
        }
        if let Some(pdf_panel) = self.pdf_panel.as_mut() {
            pdf_panel.cancel_all();
        }
        if let Some(pdf_export) = self.pdf_export.as_mut() {
            pdf_export.cancel();
        }
        self.panel = None;
        self.pdf_panel = None;
        self.pdf_export = None;
    }

    pub(crate) fn suspend_panel_for_switch(&mut self) {
        if let Some(pdf_panel) = self.pdf_panel.as_mut() {
            pdf_panel.cancel_all();
        }
        self.pdf_panel = None;
        if let Some(pdf_export) = self.pdf_export.as_mut() {
            pdf_export.cancel();
        }
        self.pdf_export = None;
        if let Some(panel) = self.panel.as_mut() {
            panel.user_interacted = false;
            panel.compare_original = false;
            panel.estimate_seq = 0;
            panel.in_flight_seq = None;
            panel.estimate_dirty = false;
            panel.estimate_due = None;
            panel.estimating = false;
            panel.estimate_error = None;
            panel.committing = false;
            panel.save_as_generation = None;
            panel.tiff_exporting = false;
            panel.tiff_save_as_generation = None;
            panel.clear_preview();
            panel.clear_tiff_preview();
            if let Some(prog) = panel.tiff_export_progress.take() {
                prog.cancel();
            }
        }
    }

    pub(crate) fn push_disk_undo(&mut self, undo: DiskReplaceUndo) {
        self.disk_undos.push(undo);
        while self.disk_undos.len() > 1 {
            let ram_bytes: usize = self
                .disk_undos
                .iter()
                .map(|entry| entry.snapshot.memory_bytes())
                .sum();
            let temp_bytes: u64 = self
                .disk_undos
                .iter()
                .map(|entry| entry.snapshot.temp_file_bytes())
                .sum();
            if self.disk_undos.len() <= MAX_DISK_UNDO_ENTRIES
                && ram_bytes <= MAX_DISK_UNDO_RAM_BYTES
                && temp_bytes <= MAX_DISK_UNDO_TEMP_BYTES
            {
                break;
            }
            self.disk_undos.remove(0);
        }
    }

    pub(crate) fn has_disk_undo_for(&self, active_path: Option<&Path>) -> bool {
        let Some(cur) = active_path else {
            return false;
        };
        let key = normalize_file_state_key(cur);
        self.disk_undos
            .iter()
            .any(|undo| normalize_file_state_key(&undo.active_path) == key)
    }

    pub(crate) fn pop_disk_undo_for(&mut self, active_path: &Path) -> Option<DiskReplaceUndo> {
        let key = normalize_file_state_key(active_path);
        let idx = self
            .disk_undos
            .iter()
            .rposition(|undo| normalize_file_state_key(&undo.active_path) == key)?;
        Some(self.disk_undos.remove(idx))
    }

    pub(crate) fn clear_disk_undo_for_path(&mut self, path: &Path) {
        let key = normalize_file_state_key(path);
        self.disk_undos.retain(|undo| {
            normalize_file_state_key(&undo.active_path) != key
                && normalize_file_state_key(&undo.original_path) != key
        });
    }

    pub(crate) fn prune_missing_files(&mut self) {
        self.disk_undos
            .retain(|undo| to_fs_path(&undo.active_path).is_file());
    }

    pub(crate) fn clear_all_disk_undos(&mut self) {
        self.disk_undos.clear();
    }
}

#[derive(Debug, Clone)]
pub struct CompressEstimateResult {
    pub seq: u64,
    pub generation: u64,
    pub key: EncodeKey,
    pub resized: Option<Arc<DynamicImage>>,
    pub encoded: Result<LiveEncoded, String>,
    pub preview_rgba: Option<RgbaFrame>,
}

#[derive(Debug, Clone)]
pub struct LiveCompressResult {
    pub generation: u64,
    pub saved_revision: u64,
    pub from_edit_flow: bool,
    pub source_path: Option<PathBuf>,
    pub outcome: Result<LiveCommitOutcome, String>,
    pub undo_snapshot: Option<UndoSnapshot>,
    pub committed_frame: Option<RgbaFrame>,
}

#[derive(Debug, Clone)]
pub struct DiskUndoResult {
    pub generation: u64,
    pub restore_page: usize,
    pub was_pdf: bool,
    pub undo: DiskReplaceUndo,
    pub outcome: Result<(), SaveError>,
}

struct LiveCommitJob {
    source_path: Option<PathBuf>,
    explicit_target: Option<PathBuf>,
    source_frame: Arc<RgbaFrame>,
    cached_resized: Option<Arc<DynamicImage>>,
    cached_encoded: Option<LiveEncoded>,
    target_dims: (u32, u32),
    format: OutputFormat,
    quality: u8,
    replace_original: bool,
    backup_original_to_trash: bool,
    locale: MessageLocale,
    pause_guard: Option<WatchPauseGuard>,
}

struct LiveCommitExec {
    outcome: Result<LiveCommitOutcome, String>,
    undo_snapshot: Option<UndoSnapshot>,
    committed_frame: Option<RgbaFrame>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReplaceToastNote {
    None,
    UndoCtrlZ,
    OriginalInTrash,
}

pub(crate) const fn resizer_locale(lang: ResolvedLanguage) -> MessageLocale {
    match lang {
        ResolvedLanguage::Ru => MessageLocale::Ru,
        ResolvedLanguage::En => MessageLocale::En,
    }
}

fn os_menu_saved_title() -> String {
    #[cfg(windows)]
    {
        t!("compress.explorer_saved").into_owned()
    }
    #[cfg(not(windows))]
    {
        t!("compress.dolphin_saved").into_owned()
    }
}

fn is_protected_source(policy: SavePolicy) -> bool {
    matches!(
        policy,
        SavePolicy::RequireSaveAs(
            SaveAsReason::VectorSvg
                | SaveAsReason::CameraRaw
                | SaveAsReason::Animated
                | SaveAsReason::MultiPageContainer
                | SaveAsReason::Document
        )
    )
}

pub(crate) fn backup_path_to_trash(path: &Path) -> Result<bool, String> {
    if !to_fs_path(path).is_file() {
        return Ok(false);
    }
    match move_to_trash(path) {
        Ok(()) => Ok(true),
        Err(TrashError::PathNotFound(_)) => Ok(false),
        Err(err) => Err(err.to_string()),
    }
}

fn execute_live_commit(job: LiveCommitJob) -> LiveCommitExec {
    let mut undo_snapshot = None;
    let encoded = if let Some(ready) = job.cached_encoded {
        ready
    } else {
        let resized = if let Some(arc) = job.cached_resized {
            (*arc).clone()
        } else if let Some(src_img) = rgba_frame_to_dynamic(&job.source_frame) {
            prepare_resized_exact(&src_img, job.target_dims.0, job.target_dims.1)
        } else {
            drop(job.pause_guard);
            return LiveCommitExec {
                outcome: Err(job
                    .locale
                    .pick("Некорректный буфер изображения", "Invalid image buffer")
                    .to_string()),
                undo_snapshot: None,
                committed_frame: None,
            };
        };
        match encode_live_image(&resized, job.format, job.quality, job.locale) {
            Ok(enc) => enc,
            Err(err) => {
                drop(job.pause_guard);
                return LiveCommitExec {
                    outcome: Err(err),
                    undo_snapshot: None,
                    committed_frame: None,
                };
            }
        }
    };

    let outcome = if let Some(target) = job.explicit_target {
        with_file_save_lock(&target, || {
            commit_live_to_path(&target, &encoded, job.locale)
        })
        .map(|bytes| LiveCommitOutcome {
            output_path: target,
            replaced_in_place: false,
            removed_original: false,
            backed_up_original: false,
            original_bytes: 0,
            output_bytes: bytes,
            warning: None,
        })
    } else if let Some(source) = &job.source_path {
        with_file_save_lock(source, || {
            if job.replace_original {
                undo_snapshot = snapshot_original_for_undo(source);
            }
            if job.replace_original && job.backup_original_to_trash {
                commit_live_encoded_with_backup(
                    source,
                    &encoded,
                    true,
                    Some(backup_path_to_trash),
                    job.locale,
                )
            } else {
                commit_live_encoded(source, &encoded, job.replace_original, job.locale)
            }
        })
    } else {
        Err(job
            .locale
            .pick("Путь сохранения не задан", "No output path specified")
            .to_string())
    };
    let committed_frame = outcome
        .as_ref()
        .ok()
        .filter(|out| out.replaced_in_place || out.removed_original)
        .and_then(|_| decode_live_preview_rgba(&encoded, job.locale).ok())
        .and_then(|(w, h, pixels)| RgbaFrame::new(w, h, pixels).ok());
    drop(job.pause_guard);
    LiveCommitExec {
        outcome,
        undo_snapshot,
        committed_frame,
    }
}

fn build_disk_undo_and_note(
    outcome: &LiveCommitOutcome,
    source_path: Option<&Path>,
    undo_snapshot: Option<UndoSnapshot>,
    show_hints: bool,
) -> (Option<DiskReplaceUndo>, ReplaceToastNote) {
    let disk_undo = if outcome.replaced_in_place || outcome.removed_original {
        source_path
            .zip(undo_snapshot)
            .map(|(orig_path, snapshot)| DiskReplaceUndo {
                active_path: outcome.output_path.clone(),
                original_path: orig_path.to_path_buf(),
                snapshot,
                replaced_in_place: outcome.replaced_in_place,
            })
    } else {
        None
    };
    let note = if disk_undo.is_some() && show_hints {
        ReplaceToastNote::UndoCtrlZ
    } else if outcome.backed_up_original {
        ReplaceToastNote::OriginalInTrash
    } else {
        ReplaceToastNote::None
    };
    (disk_undo, note)
}

fn format_compressed_toast_body(
    output_path: &Path,
    bytes_before: u64,
    bytes_after: u64,
    note: ReplaceToastNote,
    warning: Option<&str>,
    locale: MessageLocale,
) -> String {
    let name = output_path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let after_str = format_bytes_compact(bytes_after, locale);
    let mut summary = if bytes_before > 0 {
        let before_str = format_bytes_compact(bytes_before, locale);
        match format_delta_label(bytes_before, bytes_after) {
            Some(delta) => format!("{name} · {before_str} → {after_str} ({delta})"),
            None => format!("{name} · {before_str} → {after_str}"),
        }
    } else {
        format!("{name} · {after_str}")
    };
    match note {
        ReplaceToastNote::UndoCtrlZ => {
            summary.push_str(" · ");
            summary.push_str(locale.pick(
                "оригинал заменён (Ctrl+Z — вернуть)",
                "original replaced (Ctrl+Z to undo)",
            ));
        }
        ReplaceToastNote::OriginalInTrash => {
            summary.push_str(" · ");
            summary.push_str(locale.pick("оригинал в корзине", "original in Trash"));
        }
        ReplaceToastNote::None => {}
    }
    match warning {
        Some(warn) if !warn.is_empty() => format!("{summary} — {warn}"),
        _ => summary,
    }
}

fn estimate_debounce_ms(format: OutputFormat) -> u64 {
    if format == OutputFormat::Avif {
        ESTIMATE_DEBOUNCE_AVIF_MS
    } else {
        ESTIMATE_DEBOUNCE_FAST_MS
    }
}

pub(crate) fn format_filter_spec(format: OutputFormat) -> (&'static str, &'static [&'static str]) {
    match format {
        OutputFormat::Jpg => ("JPEG", &["jpg", "jpeg"]),
        OutputFormat::Png => ("PNG", &["png"]),
        OutputFormat::Webp => ("WebP", &["webp"]),
        OutputFormat::Avif => ("AVIF", &["avif"]),
    }
}

fn format_session_value(units: ResizeUnits, val: f64) -> String {
    match units {
        ResizeUnits::Pixels => (val.round() as u32).to_string(),
        ResizeUnits::Millimeters | ResizeUnits::Percent => format!("{val:.1}"),
    }
}

fn format_compress_dim(session: &CompressSession, is_width: bool) -> String {
    let (val_w, val_h) = session.display_values();
    format_session_value(session.units(), if is_width { val_w } else { val_h })
}

fn format_compress_target_dim(session: &CompressSession, is_width: bool) -> String {
    let (val_w, val_h) = session.target_display_values();
    format_session_value(session.units(), if is_width { val_w } else { val_h })
}

impl KadrjApp {
    pub(crate) const fn is_compress_panel_open(&self) -> bool {
        self.compress.is_panel_open()
    }

    pub(crate) fn has_pending_compress_changes(&self) -> bool {
        self.compress
            .panel
            .as_ref()
            .is_some_and(|panel| panel.user_interacted)
    }

    pub(crate) fn active_compress_reopen_spec(&self) -> Option<CompressReopenSpec> {
        let panel = self.compress.panel.as_ref()?;
        let (tiff_dpi, tiff_quality, tiff_save_next_to) =
            panel.tiff_session.as_ref().map_or((0, 0, false), |ts| {
                (
                    ts.effective_dpi(),
                    ts.effective_quality(),
                    ts.save_next_to_source(),
                )
            });
        Some(CompressReopenSpec {
            format: panel.session.format(),
            quality: panel.session.quality(),
            units: panel.session.units(),
            preset_axis: panel.session.preset_axis(),
            lock_aspect: panel.session.lock_aspect(),
            no_upscale: panel.session.no_upscale(),
            from_edit_flow: panel.session.from_edit_flow(),
            tiff_dpi,
            tiff_quality,
            tiff_save_next_to,
        })
    }

    pub(crate) fn open_compress_panel(&mut self, from_edit_flow: bool) -> Task<Message> {
        self.open_compress_panel_internal(from_edit_flow, None)
    }

    pub(crate) fn reopen_compress_panel(&mut self, spec: CompressReopenSpec) -> Task<Message> {
        self.open_compress_panel_internal(spec.from_edit_flow, Some(spec))
    }

    fn build_tiff_session_for_panel(
        &self,
        reopen: Option<CompressReopenSpec>,
    ) -> (Option<TiffPdfExportSession>, String) {
        let mut tiff_session = self.active_media.as_deref().and_then(|media| {
            if let DecodedMedia::MultiPageTiff(doc) = media {
                Some(TiffPdfExportSession::new(
                    doc.page_count(),
                    &self.config.resizer,
                ))
            } else {
                None
            }
        });
        if let Some(spec) = reopen
            && spec.tiff_dpi > 0
            && let Some(ts) = tiff_session.as_mut()
        {
            ts.set_custom_dpi(spec.tiff_dpi);
            ts.set_custom_quality(spec.tiff_quality);
            let _ = ts.set_save_next_to_source(spec.tiff_save_next_to);
        }
        let tiff_dpi_text = tiff_session
            .as_ref()
            .map_or_else(String::new, |s| s.effective_dpi().to_string());
        (tiff_session, tiff_dpi_text)
    }

    fn build_compress_source_info(
        &self,
        frame: &RgbaFrame,
        from_edit_flow: bool,
    ) -> CompressSourceInfo {
        let is_animated = self
            .active_media
            .as_deref()
            .is_some_and(|media| matches!(media, DecodedMedia::Animated(_)));
        let (original_bytes, can_replace_original) = if let Some(path) = self.active_path.as_deref()
        {
            let bytes = self
                .active_properties
                .as_ref()
                .map(|props| props.size_bytes)
                .or_else(|| fs::metadata(to_fs_path(path)).ok().map(|m| m.len()));
            let policy = overwrite_policy(path, is_animated, self.total_pages());
            (bytes, !is_protected_source(policy))
        } else {
            (None, false)
        };
        CompressSourceInfo {
            dimensions: (frame.width, frame.height),
            original_bytes,
            can_replace_original,
            from_edit_flow,
        }
    }

    pub(crate) fn open_compress_panel_internal(
        &mut self,
        from_edit_flow: bool,
        reopen: Option<CompressReopenSpec>,
    ) -> Task<Message> {
        self.close_all_menus_and_popovers();
        if self.is_pdf_active() {
            return self.open_pdf_compress_panel();
        }
        if self.is_non_rotate_save_busy() {
            return Task::none();
        }
        if let Some(task) = self.flush_rotation_before(AfterRotateFlush::OpenCompress {
            from_edit_flow,
            reopen,
        }) {
            return task;
        }
        if !from_edit_flow && self.has_pending_tool_changes() {
            self.edit.pending_unsaved = Some(PendingUnsavedAction::OpenCompress {
                from_edit_flow,
                reopen,
            });
            return Task::none();
        }
        let apply_task = if from_edit_flow && self.has_pending_tool_changes() {
            self.commit_active_edit_tool_without_reopen()
        } else {
            Task::none()
        };
        let restore_task = self.discard_active_edit_tool_for_switch();

        let Some(frame) = self.current_committed_rgba() else {
            return Task::batch([apply_task, restore_task]);
        };
        let source = self.build_compress_source_info(&frame, from_edit_flow);
        let mut session = CompressSession::new(source, &self.config.resizer);
        if let Some(spec) = reopen {
            session.set_format(spec.format);
            session.set_quality(spec.quality);
            session.set_units(spec.units);
            session.set_preset_axis(spec.preset_axis);
            session.set_lock_aspect(spec.lock_aspect);
            session.set_no_upscale(spec.no_upscale);
        }
        let width_text = format_compress_dim(&session, true);
        let height_text = format_compress_dim(&session, false);
        let (tiff_session, tiff_dpi_text) = self.build_tiff_session_for_panel(reopen);
        let is_tiff_pdf = tiff_session.is_some();
        self.compress.close_panel();
        self.compress.panel = Some(CompressPanelState {
            session,
            width_text,
            height_text,
            source_frame: Arc::new(frame),
            resized_cache: None,
            cached_encoded: None,
            preview_handle: None,
            preview_allocation: None,
            preview_dims: None,
            preview_key: None,
            user_interacted: false,
            compare_original: false,
            estimate_seq: 0,
            in_flight_seq: None,
            estimate_dirty: false,
            estimate_due: None,
            estimating: false,
            estimate_error: None,
            committing: false,
            save_as_generation: None,
            saved_revision: self.edit.history.revision(),
            tiff_session,
            tiff_dpi_text,
            tiff_exporting: false,
            tiff_preview_key: None,
            tiff_preview_handle: None,
            tiff_preview_allocation: None,
            tiff_preview_page_bytes: None,
            tiff_preview_seq: 0,
            tiff_preview_in_flight: None,
            tiff_preview_dirty: false,
            tiff_preview_progress: None,
            tiff_export_progress: None,
            tiff_save_as_generation: None,
        });
        self.fit_for_edit_tool();
        let sidebar_task = self.maybe_auto_open_sidebar_for_edit();
        let preview_task = if is_tiff_pdf {
            self.spawn_tiff_pdf_preview()
        } else {
            Task::none()
        };
        Task::batch([apply_task, restore_task, sidebar_task, preview_task])
    }

    fn schedule_compress_estimate(&mut self, immediate: bool) -> Task<Message> {
        let Some(panel) = self.compress.panel.as_mut() else {
            return Task::none();
        };
        let key = panel.session.encode_key();
        if panel
            .cached_encoded
            .as_ref()
            .is_some_and(|(cached_key, _)| *cached_key == key)
            && panel.preview_key == Some(key)
        {
            panel.estimate_seq = 0;
            panel.estimate_due = None;
            panel.estimate_dirty = false;
            panel.estimating = false;
            panel.estimate_error = None;
            return Task::none();
        }
        panel.estimate_error = None;
        if immediate {
            panel.estimate_due = None;
            return self.spawn_compress_estimate();
        }
        let delay = estimate_debounce_ms(panel.session.format());
        panel.estimate_due = Some(Instant::now() + Duration::from_millis(delay));
        panel.estimating = true;
        Task::none()
    }

    pub(crate) fn poll_compress_debounce(&mut self, now: Instant) -> Option<Task<Message>> {
        let due = self.compress.panel.as_ref()?.estimate_due?;
        if now >= due {
            if let Some(panel) = self.compress.panel.as_mut() {
                panel.estimate_due = None;
            }
            return Some(self.spawn_compress_estimate());
        }
        None
    }

    fn spawn_compress_estimate(&mut self) -> Task<Message> {
        let generation = self.media_generation;
        let locale = resizer_locale(self.config.resolved_language());
        let seq = self.compress.next_seq();
        let Some(panel) = self.compress.panel.as_mut() else {
            return Task::none();
        };
        if panel.in_flight_seq.is_some() {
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

        let key = panel.session.encode_key();
        let (target_w, target_h, format, quality) = key;
        let cached_resized = panel
            .resized_cache
            .as_ref()
            .filter(|(dims, _)| *dims == (target_w, target_h))
            .map(|(_, img)| Arc::clone(img));
        let source_frame = Arc::clone(&panel.source_frame);

        Task::perform(
            async move {
                let (resized_arc, fresh_resized) = if let Some(cached) = cached_resized {
                    (cached, None)
                } else if let Some(source_image) = rgba_frame_to_dynamic(&source_frame) {
                    let resized =
                        Arc::new(prepare_resized_exact(&source_image, target_w, target_h));
                    (Arc::clone(&resized), Some(resized))
                } else {
                    return CompressEstimateResult {
                        seq,
                        generation,
                        key,
                        resized: None,
                        encoded: Err(locale
                            .pick("Некорректный буфер изображения", "Invalid image buffer")
                            .to_string()),
                        preview_rgba: None,
                    };
                };
                let encoded = encode_live_image(&resized_arc, format, quality, locale);
                let preview_rgba = encoded.as_ref().ok().and_then(|enc| {
                    if format == OutputFormat::Png {
                        let rgba = resized_arc.to_rgba8();
                        RgbaFrame::new(rgba.width(), rgba.height(), rgba.into_raw()).ok()
                    } else {
                        decode_live_preview_rgba(enc, locale)
                            .ok()
                            .and_then(|(w, h, pixels)| RgbaFrame::new(w, h, pixels).ok())
                    }
                });
                CompressEstimateResult {
                    seq,
                    generation,
                    key,
                    resized: fresh_resized,
                    encoded,
                    preview_rgba,
                }
            },
            Message::CompressEstimateReady,
        )
    }

    pub(crate) fn handle_compress_estimate_ready(
        &mut self,
        result: CompressEstimateResult,
    ) -> Task<Message> {
        if result.generation != self.media_generation {
            return Task::none();
        }
        let (should_respawn, is_current) = {
            let Some(panel) = self.compress.panel.as_mut() else {
                return Task::none();
            };
            if panel.in_flight_seq == Some(result.seq) {
                panel.in_flight_seq = None;
            }
            if let Some(resized) = result.resized {
                panel.resized_cache = Some(((result.key.0, result.key.1), resized));
            }
            let respawn =
                panel.estimate_dirty && panel.in_flight_seq.is_none() && !panel.committing;
            let current = result.seq == panel.estimate_seq && !respawn;
            if current {
                panel.estimating = false;
            }
            (respawn, current)
        };
        if should_respawn {
            return self.spawn_compress_estimate();
        }
        if !is_current {
            return Task::none();
        }
        let Some(panel) = self.compress.panel.as_mut() else {
            return Task::none();
        };
        match result.encoded {
            Ok(encoded) => {
                panel.cached_encoded = Some((result.key, encoded));
                panel.estimate_error = None;
                if let Some(rgba) = result.preview_rgba {
                    let dims = (rgba.width, rgba.height);
                    let needs_alloc = rgba.pixels.len() > GPU_SYNC_UPLOAD_LIMIT;
                    let handle =
                        ImageHandle::from_rgba(rgba.width, rgba.height, rgba.into_pixels_vec());
                    if needs_alloc {
                        let alloc_handle = handle.clone();
                        let seq = result.seq;
                        let generation = result.generation;
                        return allocate_image(alloc_handle).map(move |res| {
                            Message::CompressPreviewAllocated {
                                seq,
                                generation,
                                dims,
                                handle: handle.clone(),
                                allocation: res.ok(),
                            }
                        });
                    }
                    panel.preview_handle = Some(handle);
                    panel.preview_allocation = None;
                    panel.preview_dims = Some(dims);
                    panel.preview_key = Some(result.key);
                } else {
                    panel.clear_preview();
                }
            }
            Err(err) => {
                panel.cached_encoded = None;
                panel.estimate_error = Some(err);
                panel.clear_preview();
            }
        }
        Task::none()
    }

    pub(crate) fn handle_compress_preview_allocated(
        &mut self,
        seq: u64,
        generation: u64,
        dims: (u32, u32),
        handle: ImageHandle,
        allocation: Option<Allocation>,
    ) {
        if generation != self.media_generation {
            return;
        }
        if let Some(panel) = self.compress.panel.as_mut()
            && panel.estimate_seq == seq
        {
            panel.preview_handle = Some(handle);
            panel.preview_allocation = allocation;
            panel.preview_dims = Some(dims);
            panel.preview_key = panel.cached_encoded.as_ref().map(|(key, _)| *key);
        }
    }

    fn sync_compress_dim_texts(&mut self) {
        if let Some(panel) = self.compress.panel.as_mut() {
            panel.width_text = format_compress_dim(&panel.session, true);
            panel.height_text = format_compress_dim(&panel.session, false);
        }
    }

    fn apply_compress_change(&mut self, changed: bool, immediate: bool) -> Task<Message> {
        if changed {
            if let Some(panel) = self.compress.panel.as_mut() {
                panel.user_interacted = true;
            }
            self.schedule_compress_estimate(immediate)
        } else {
            Task::none()
        }
    }

    fn handle_compress_format(&mut self, fmt: OutputFormat) -> Task<Message> {
        let changed = self
            .compress
            .panel
            .as_mut()
            .is_some_and(|p| p.session.set_format(fmt));
        self.apply_compress_change(changed, fmt != OutputFormat::Avif)
    }

    fn handle_compress_units(&mut self, units: ResizeUnits) {
        if let Some(panel) = self.compress.panel.as_mut() {
            panel.session.set_units(units);
            panel.width_text = format_compress_dim(&panel.session, true);
            panel.height_text = format_compress_dim(&panel.session, false);
        }
    }

    fn handle_compress_preset_axis(&mut self, axis: ResizePresetAxis) {
        if let Some(panel) = self.compress.panel.as_mut() {
            panel.session.set_preset_axis(axis);
        }
    }

    fn handle_compress_apply_preset(&mut self, preset: Option<ResizePreset>) -> Task<Message> {
        let changed = if let Some(panel) = self.compress.panel.as_mut() {
            let updated = if let Some(target) = preset {
                panel.session.apply_preset(target)
            } else {
                let (orig_w, orig_h) = panel.session.source_size();
                let w_ch = panel.session.set_width_px(orig_w);
                let h_ch = panel.session.set_height_px(orig_h);
                w_ch || h_ch
            };
            panel.width_text = format_compress_dim(&panel.session, true);
            panel.height_text = format_compress_dim(&panel.session, false);
            updated
        } else {
            false
        };
        self.apply_compress_change(changed, true)
    }

    fn handle_compress_size_slider(&mut self, side: u32) -> Task<Message> {
        let (changed, is_avif) = if let Some(panel) = self.compress.panel.as_mut() {
            let updated = match panel.session.preset_axis() {
                ResizePresetAxis::Width => panel.session.set_width_px(side),
                ResizePresetAxis::Height => panel.session.set_height_px(side),
            };
            if updated {
                panel.width_text = format_compress_dim(&panel.session, true);
                panel.height_text = format_compress_dim(&panel.session, false);
                panel.user_interacted = true;
            }
            (updated, panel.session.format() == OutputFormat::Avif)
        } else {
            (false, false)
        };
        if !changed || is_avif {
            return Task::none();
        }
        self.schedule_compress_estimate(false)
    }

    fn handle_compress_width_input(&mut self, raw: &str) -> Task<Message> {
        let changed = if let Some(panel) = self.compress.panel.as_mut() {
            let units = panel.session.units();
            panel.width_text = match units {
                ResizeUnits::Pixels => sanitize_numeric_input(raw, false, 6),
                ResizeUnits::Millimeters | ResizeUnits::Percent => {
                    sanitize_numeric_input(raw, true, 8)
                }
            };
            let (parsed, dims_changed) = match units {
                ResizeUnits::Pixels => panel
                    .width_text
                    .parse::<u32>()
                    .ok()
                    .filter(|&v| v >= 1)
                    .map_or((false, false), |val| {
                        (true, panel.session.set_width_px(val))
                    }),
                ResizeUnits::Millimeters | ResizeUnits::Percent => panel
                    .width_text
                    .replace(',', ".")
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .map_or((false, false), |val| {
                        let ch = if units == ResizeUnits::Millimeters {
                            panel.session.set_width_mm(val)
                        } else {
                            panel.session.set_width_percent(val)
                        };
                        (true, ch)
                    }),
            };
            if parsed && panel.session.lock_aspect() {
                panel.height_text = format_compress_target_dim(&panel.session, false);
            }
            dims_changed
        } else {
            false
        };
        self.apply_compress_change(changed, false)
    }

    fn handle_compress_height_input(&mut self, raw: &str) -> Task<Message> {
        let changed = if let Some(panel) = self.compress.panel.as_mut() {
            let units = panel.session.units();
            panel.height_text = match units {
                ResizeUnits::Pixels => sanitize_numeric_input(raw, false, 6),
                ResizeUnits::Millimeters | ResizeUnits::Percent => {
                    sanitize_numeric_input(raw, true, 8)
                }
            };
            let (parsed, dims_changed) = match units {
                ResizeUnits::Pixels => panel
                    .height_text
                    .parse::<u32>()
                    .ok()
                    .filter(|&v| v >= 1)
                    .map_or((false, false), |val| {
                        (true, panel.session.set_height_px(val))
                    }),
                ResizeUnits::Millimeters | ResizeUnits::Percent => panel
                    .height_text
                    .replace(',', ".")
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .map_or((false, false), |val| {
                        let ch = if units == ResizeUnits::Millimeters {
                            panel.session.set_height_mm(val)
                        } else {
                            panel.session.set_height_percent(val)
                        };
                        (true, ch)
                    }),
            };
            if parsed && panel.session.lock_aspect() {
                panel.width_text = format_compress_target_dim(&panel.session, true);
            }
            dims_changed
        } else {
            false
        };
        self.apply_compress_change(changed, false)
    }

    fn handle_compress_toggle_lock_aspect(&mut self) -> Task<Message> {
        let changed = self.compress.panel.as_mut().is_some_and(|p| {
            let next = !p.session.lock_aspect();
            p.session.set_lock_aspect(next)
        });
        self.sync_compress_dim_texts();
        self.apply_compress_change(changed, true)
    }

    fn handle_compress_quality(&mut self, quality: u8) -> Task<Message> {
        let (changed, is_avif) = if let Some(panel) = self.compress.panel.as_mut() {
            let updated = panel.session.set_quality(quality);
            if updated {
                panel.user_interacted = true;
            }
            (updated, panel.session.format() == OutputFormat::Avif)
        } else {
            (false, false)
        };
        if !changed || is_avif {
            return Task::none();
        }
        self.schedule_compress_estimate(false)
    }

    fn handle_compress_slider_released(&mut self) -> Task<Message> {
        let needs_update = self.compress.panel.as_ref().is_some_and(|panel| {
            panel.user_interacted
                && (panel.estimate_due.is_some()
                    || panel.preview_key != Some(panel.session.encode_key()))
        });
        if needs_update {
            self.schedule_compress_estimate(true)
        } else {
            Task::none()
        }
    }

    fn handle_compress_toggle_no_upscale(&mut self) -> Task<Message> {
        let changed = self.compress.panel.as_mut().is_some_and(|p| {
            let next = !p.session.no_upscale();
            p.session.set_no_upscale(next)
        });
        self.sync_compress_dim_texts();
        self.apply_compress_change(changed, true)
    }

    pub(crate) fn handle_compress_reset(&mut self) -> Task<Message> {
        let mut refresh_tiff = false;
        if let Some(panel) = self.compress.panel.as_mut() {
            let _ = panel.session.reset();
            panel.user_interacted = false;
            panel.compare_original = false;
            panel.estimate_seq = 0;
            panel.estimate_dirty = false;
            panel.estimate_due = None;
            panel.estimating = false;
            panel.estimate_error = None;
            panel.cached_encoded = None;
            panel.clear_preview();
            panel.width_text = format_compress_dim(&panel.session, true);
            panel.height_text = format_compress_dim(&panel.session, false);
            if let Some(ts) = panel.tiff_session.as_mut() {
                ts.reset();
                panel.tiff_dpi_text = ts.effective_dpi().to_string();
                panel.clear_tiff_preview();
                refresh_tiff = true;
            }
        }
        if refresh_tiff {
            return self.spawn_tiff_pdf_preview();
        }
        Task::none()
    }

    fn save_compress_explorer_defaults(&mut self) {
        let Some(panel) = self.compress.panel.as_mut() else {
            return;
        };
        panel
            .session
            .apply_to_explorer_config(&mut self.config.resizer);
        panel
            .session
            .sync_defaults_from_config(&self.config.resizer);
        self.settings_resizer_width = self.config.resizer.target_width.to_string();
        let badge = format_quick_badge(&self.config.resizer);
        self.persist();
        self.show_toast(ToastTone::Success, os_menu_saved_title(), Some(badge));
    }

    pub(crate) fn open_tiff_pdf_export_panel(&mut self) -> Task<Message> {
        self.close_all_menus_and_popovers();
        if !matches!(
            self.active_media.as_deref(),
            Some(DecodedMedia::MultiPageTiff(_))
        ) {
            return Task::none();
        }
        if self.edit.active_tool.is_none()
            && self.compress.pdf_export.is_none()
            && self
                .compress
                .panel
                .as_ref()
                .is_some_and(CompressPanelState::is_tiff_pdf)
        {
            return Task::none();
        }
        self.open_compress_panel(false)
    }

    pub(crate) fn try_update_compress_message(
        &mut self,
        slot: &mut Option<Message>,
    ) -> Option<Task<Message>> {
        let message = slot.take()?;
        match message {
            Message::CompressSetFormat(fmt) => Some(self.handle_compress_format(fmt)),
            Message::CompressSetUnits(units) => {
                self.handle_compress_units(units);
                Some(Task::none())
            }
            Message::CompressSetPresetAxis(axis) => {
                self.handle_compress_preset_axis(axis);
                Some(Task::none())
            }
            Message::CompressApplyPreset(preset) => Some(self.handle_compress_apply_preset(preset)),
            Message::CompressSetSizeSlider(side) => Some(self.handle_compress_size_slider(side)),
            Message::CompressSliderReleased => Some(self.handle_compress_slider_released()),
            Message::CompressWidthChanged(raw) => Some(self.handle_compress_width_input(&raw)),
            Message::CompressHeightChanged(raw) => Some(self.handle_compress_height_input(&raw)),
            Message::CompressToggleLockAspect => Some(self.handle_compress_toggle_lock_aspect()),
            Message::CompressSetQuality(quality) => Some(self.handle_compress_quality(quality)),
            Message::CompressToggleNoUpscale => Some(self.handle_compress_toggle_no_upscale()),
            Message::CompressToggleCompareOriginal => {
                if let Some(panel) = self.compress.panel.as_mut() {
                    panel.compare_original = !panel.compare_original;
                }
                Some(Task::none())
            }
            Message::CompressToggleReplaceOriginal => {
                if let Some(panel) = self.compress.panel.as_mut() {
                    let next = !panel.session.replace_original();
                    panel.session.set_replace_original(next);
                }
                Some(Task::none())
            }
            Message::CompressToggleSaveNextTo => {
                if let Some(panel) = self.compress.panel.as_mut() {
                    let next = !panel.session.save_next_to_source();
                    let _ = panel.session.set_save_next_to_source(next);
                }
                Some(Task::none())
            }
            Message::CompressSaveExplorerDefaults => {
                self.save_compress_explorer_defaults();
                Some(Task::none())
            }
            Message::CompressReset => Some(self.handle_compress_reset()),
            Message::CompressCancel => Some(self.request_exit_edit_mode()),
            Message::CompressCommit => Some(self.commit_compress_panel()),
            Message::CompressEstimateReady(res) => Some(self.handle_compress_estimate_ready(res)),
            Message::CompressPreviewAllocated {
                seq,
                generation,
                dims,
                handle,
                allocation,
            } => {
                self.handle_compress_preview_allocated(seq, generation, dims, handle, allocation);
                Some(Task::none())
            }
            Message::CompressSaveAsPicked(path) => Some(self.handle_compress_save_as_picked(path)),
            Message::LiveCompressCompleted(res) => Some(self.handle_live_compress_completed(res)),
            Message::DiskUndoCompleted(res) => Some(self.handle_disk_undo_completed(res)),
            other => {
                *slot = Some(other);
                self.try_update_pdf_and_tiff_message(slot)
            }
        }
    }

    pub(crate) fn commit_compress_panel(&mut self) -> Task<Message> {
        if self.is_saving() || self.compress.is_busy() {
            return Task::none();
        }
        let needs_save_as = self.active_path.is_none()
            || self.compress.panel.as_ref().is_some_and(|panel| {
                !panel.session.can_replace_original() && !panel.session.save_next_to_source()
            });
        if needs_save_as {
            return self.open_compress_save_as_dialog();
        }
        self.spawn_live_compress_commit(None)
    }

    fn open_compress_save_as_dialog(&mut self) -> Task<Message> {
        let generation = self.media_generation;
        let Some(panel) = self.compress.panel.as_mut() else {
            return Task::none();
        };
        panel.save_as_generation = Some(generation);
        let format = panel.session.format();
        let (filter_name, filter_exts) = format_filter_spec(format);
        let stem = self
            .active_path
            .as_deref()
            .and_then(Path::file_stem)
            .map_or_else(|| "image".to_string(), |s| s.to_string_lossy().into_owned());
        let suggested = format!("{stem}.{}", format.extension());
        let start_dir = self
            .active_path
            .as_deref()
            .and_then(Path::parent)
            .or_else(|| self.catalog.dir())
            .map(Path::to_path_buf);
        Task::perform(
            async move {
                let mut dialog = rfd::AsyncFileDialog::new()
                    .set_file_name(suggested)
                    .add_filter(filter_name, filter_exts);
                if let Some(dir) = start_dir {
                    dialog = dialog.set_directory(dir);
                }
                dialog
                    .save_file()
                    .await
                    .map(|handle| handle.path().to_path_buf())
            },
            Message::CompressSaveAsPicked,
        )
    }

    pub(crate) fn handle_compress_save_as_picked(
        &mut self,
        picked: Option<PathBuf>,
    ) -> Task<Message> {
        let expected = self
            .compress
            .panel
            .as_mut()
            .and_then(|p| p.save_as_generation.take());
        let Some(mut target) = picked else {
            self.edit.after_save_action = None;
            self.edit.pending_reopen_mode = None;
            return Task::none();
        };
        if expected != Some(self.media_generation) {
            self.edit.after_save_action = None;
            self.edit.pending_reopen_mode = None;
            return Task::none();
        }
        if target.extension().is_none()
            && let Some(panel) = self.compress.panel.as_ref()
        {
            target.set_extension(panel.session.format().extension());
        }
        self.spawn_live_compress_commit(Some(target))
    }

    fn spawn_live_compress_commit(&mut self, explicit_target: Option<PathBuf>) -> Task<Message> {
        let generation = self.media_generation;
        let locale = resizer_locale(self.config.resolved_language());
        let source_path = self.active_path.clone();
        let pause_guard = self.watcher.as_ref().map(FolderWatcher::pause);
        let backup_original_to_trash = self.config.viewer.backup_original_to_trash;
        let Some(panel) = self.compress.panel.as_mut() else {
            return Task::none();
        };
        panel.committing = true;
        panel.estimate_due = None;
        panel.estimate_dirty = false;
        let key = panel.session.encode_key();
        let cached_encoded = panel
            .cached_encoded
            .as_ref()
            .filter(|(cached_key, _)| *cached_key == key)
            .map(|(_, encoded)| encoded.clone());
        let cached_resized = panel
            .resized_cache
            .as_ref()
            .filter(|(dims, _)| *dims == (key.0, key.1))
            .map(|(_, img)| Arc::clone(img));
        let replace_original = panel.session.replace_original();
        let from_edit_flow = panel.session.from_edit_flow();
        let saved_revision = panel.saved_revision;
        let source_frame = Arc::clone(&panel.source_frame);

        if replace_original && let Some(src) = &source_path {
            self.edit.last_self_saved = Some((src.clone(), Instant::now()));
        }
        let job = LiveCommitJob {
            source_path: source_path.clone(),
            explicit_target,
            source_frame,
            cached_resized,
            cached_encoded,
            target_dims: (key.0, key.1),
            format: key.2,
            quality: key.3,
            replace_original,
            backup_original_to_trash,
            locale,
            pause_guard,
        };

        Task::perform(
            async move {
                let exec = execute_live_commit(job);
                LiveCompressResult {
                    generation,
                    saved_revision,
                    from_edit_flow,
                    source_path,
                    outcome: exec.outcome,
                    undo_snapshot: exec.undo_snapshot,
                    committed_frame: exec.committed_frame,
                }
            },
            Message::LiveCompressCompleted,
        )
    }

    fn notify_live_compress_outcome(
        &mut self,
        outcome: &LiveCommitOutcome,
        toast_note: ReplaceToastNote,
        locale: MessageLocale,
    ) {
        let tone = if outcome.warning.is_some() {
            ToastTone::Warning
        } else {
            ToastTone::Success
        };
        let body = format_compressed_toast_body(
            &outcome.output_path,
            outcome.original_bytes,
            outcome.output_bytes,
            toast_note,
            outcome.warning.as_deref(),
            locale,
        );
        self.show_toast(
            tone,
            locale.pick("Сжатие завершено", "Compression complete"),
            Some(body),
        );
    }

    fn close_compress_before_reload(
        &mut self,
        stay_in_compress: bool,
        reopen_spec: Option<CompressReopenSpec>,
    ) {
        self.compress.close_panel();
        if stay_in_compress {
            self.edit.pending_reopen_mode = Some(ActiveEditModeKind::Compress(reopen_spec));
        } else {
            self.maybe_restore_sidebar_after_edit();
        }
    }

    fn apply_in_place_compress_result(
        &mut self,
        outcome: &LiveCommitOutcome,
        committed_frame: RgbaFrame,
        reopen_spec: Option<CompressReopenSpec>,
    ) -> Task<Message> {
        let dims = (committed_frame.width, committed_frame.height);
        self.active_path = Some(outcome.output_path.clone());
        self.active_media = Some(Arc::new(DecodedMedia::Static(committed_frame.clone())));
        self.edit.history.clear();
        self.svg_state.clear();

        let source = CompressSourceInfo {
            dimensions: dims,
            original_bytes: Some(outcome.output_bytes),
            can_replace_original: true,
            from_edit_flow: false,
        };
        let mut session = CompressSession::new(source, &self.config.resizer);
        if let Some(spec) = reopen_spec {
            session.set_format(spec.format);
            session.set_quality(spec.quality);
            session.set_units(spec.units);
            session.set_preset_axis(spec.preset_axis);
            session.set_lock_aspect(spec.lock_aspect);
            session.set_no_upscale(spec.no_upscale);
        }
        let width_text = format_compress_dim(&session, true);
        let height_text = format_compress_dim(&session, false);
        self.compress.panel = Some(CompressPanelState {
            session,
            width_text,
            height_text,
            source_frame: Arc::new(committed_frame.clone()),
            resized_cache: None,
            cached_encoded: None,
            preview_handle: None,
            preview_allocation: None,
            preview_dims: None,
            preview_key: None,
            user_interacted: false,
            compare_original: false,
            estimate_seq: 0,
            in_flight_seq: None,
            estimate_dirty: false,
            estimate_due: None,
            estimating: false,
            estimate_error: None,
            committing: false,
            save_as_generation: None,
            saved_revision: self.edit.history.revision(),
            tiff_session: None,
            tiff_dpi_text: String::new(),
            tiff_exporting: false,
            tiff_preview_key: None,
            tiff_preview_handle: None,
            tiff_preview_allocation: None,
            tiff_preview_page_bytes: None,
            tiff_preview_seq: 0,
            tiff_preview_in_flight: None,
            tiff_preview_dirty: false,
            tiff_preview_progress: None,
            tiff_export_progress: None,
            tiff_save_as_generation: None,
        });

        let generation = self.media_generation;
        let props_path = outcome.output_path.clone();
        let props_task = Task::perform(
            async move { read_properties(&props_path).ok() },
            move |props| Message::PropertiesLoaded { generation, props },
        );
        if outcome.removed_original
            && let Some(dir) = self.catalog.dir().map(Path::to_path_buf)
        {
            self.spawn_folder_scan(dir, Some(outcome.output_path.clone()));
        }
        let commit_task = self.schedule_frame_commit(
            committed_frame.clone(),
            committed_frame,
            PendingImageZoom::KeepIfSameDims,
            false,
            false,
        );
        Task::batch([commit_task, props_task])
    }

    fn finish_pending_after_live_compress(
        &mut self,
        pending: PendingUnsavedAction,
        outcome: &LiveCommitOutcome,
        committed_frame: Option<RgbaFrame>,
        saved_revision: u64,
    ) -> Task<Message> {
        self.compress.close_panel();
        self.edit.history.mark_saved_at(saved_revision);
        let stays_on_file = matches!(
            pending,
            PendingUnsavedAction::ExitEditMode
                | PendingUnsavedAction::ApplyEditOp(_)
                | PendingUnsavedAction::OpenCropHorizon
        );
        let mut tasks = Vec::new();
        if stays_on_file
            && (outcome.replaced_in_place || outcome.removed_original)
            && let Some(frame) = committed_frame
        {
            self.active_path = Some(outcome.output_path.clone());
            self.active_media = Some(Arc::new(DecodedMedia::Static(frame.clone())));
            self.edit.history.clear();
            self.svg_state.clear();
            tasks.push(self.schedule_frame_commit(
                frame.clone(),
                frame,
                PendingImageZoom::KeepIfSameDims,
                false,
                false,
            ));
            let generation = self.media_generation;
            let props_path = outcome.output_path.clone();
            tasks.push(Task::perform(
                async move { read_properties(&props_path).ok() },
                move |props| Message::PropertiesLoaded { generation, props },
            ));
        }
        let needs_rescan = !outcome.replaced_in_place
            && !matches!(
                pending,
                PendingUnsavedAction::CloseWindow
                    | PendingUnsavedAction::OpenTarget {
                        rescan_folder: true,
                        ..
                    }
            );
        tasks.push(self.execute_pending_unsaved(pending));
        if needs_rescan && let Some(dir) = self.catalog.dir().map(Path::to_path_buf) {
            self.spawn_folder_scan(dir, self.active_path.clone());
        }
        Task::batch(tasks)
    }

    pub(crate) fn handle_live_compress_completed(
        &mut self,
        result: LiveCompressResult,
    ) -> Task<Message> {
        let locale = resizer_locale(self.config.resolved_language());
        match result.outcome {
            Ok(outcome) => {
                if let Some(src) = &result.source_path {
                    self.preloader.invalidate_path(src);
                }
                self.preloader.invalidate_path(&outcome.output_path);
                let (disk_undo, toast_note) = build_disk_undo_and_note(
                    &outcome,
                    result.source_path.as_deref(),
                    result.undo_snapshot,
                    self.config.show_hints,
                );
                if let Some(undo) = disk_undo {
                    self.compress.push_disk_undo(undo);
                }
                self.edit.last_self_saved = Some((outcome.output_path.clone(), Instant::now()));
                if outcome.removed_original
                    && let Some(src) = &result.source_path
                {
                    self.file_states.remove(src);
                    self.file_thumbs.remove(src);
                }
                self.file_thumb_worker.refresh(&outcome.output_path);
                self.notify_live_compress_outcome(&outcome, toast_note, locale);

                if result.generation != self.media_generation {
                    if !outcome.replaced_in_place
                        && let Some(dir) = self.catalog.dir().map(Path::to_path_buf)
                    {
                        self.spawn_folder_scan(dir, self.active_path.clone());
                    }
                    return Task::none();
                }
                let stay_in_compress = self.config.ui_layout.keep_edit_mode_on_file_switch;
                let reopen_spec = stay_in_compress
                    .then(|| {
                        self.active_compress_reopen_spec()
                            .map(CompressReopenSpec::without_edit_flow)
                    })
                    .flatten();
                if let Some(pending) = self.edit.after_save_action.take() {
                    return self.finish_pending_after_live_compress(
                        pending,
                        &outcome,
                        result.committed_frame,
                        result.saved_revision,
                    );
                }
                if result.source_path.is_none() {
                    self.close_compress_before_reload(stay_in_compress, reopen_spec);
                    self.edit.history.clear();
                    return self.open_target_path(outcome.output_path, true);
                }
                let marks_clean = outcome.replaced_in_place
                    || outcome.removed_original
                    || !self.can_overwrite_in_place();
                if (result.from_edit_flow || self.has_unsaved_edits()) && marks_clean {
                    self.edit.history.mark_saved_at(result.saved_revision);
                }
                if outcome.replaced_in_place && !self.has_unsaved_edits() {
                    if stay_in_compress && let Some(frame) = result.committed_frame {
                        return self.apply_in_place_compress_result(&outcome, frame, reopen_spec);
                    }
                    self.close_compress_before_reload(stay_in_compress, reopen_spec);
                    return self.begin_load_file(
                        outcome.output_path,
                        TargetPage::Exact(self.current_page),
                    );
                }
                if outcome.removed_original && !self.has_unsaved_edits() {
                    if stay_in_compress && let Some(frame) = result.committed_frame {
                        return self.apply_in_place_compress_result(&outcome, frame, reopen_spec);
                    }
                    self.close_compress_before_reload(stay_in_compress, reopen_spec);
                    return self.open_target_path(outcome.output_path, true);
                }
                if stay_in_compress && let Some(panel) = self.compress.panel.as_mut() {
                    panel.committing = false;
                    panel.user_interacted = false;
                    panel.saved_revision = self.edit.history.revision();
                } else {
                    self.compress.close_panel();
                    self.maybe_restore_sidebar_after_edit();
                }
                if let Some(dir) = self.catalog.dir().map(Path::to_path_buf) {
                    self.spawn_folder_scan(dir, self.active_path.clone());
                }
                Task::none()
            }
            Err(err) => {
                if result.generation == self.media_generation {
                    if let Some(panel) = self.compress.panel.as_mut() {
                        panel.committing = false;
                    }
                    self.edit.after_save_action = None;
                    self.edit.pending_reopen_mode = None;
                }
                self.show_toast(
                    ToastTone::Danger,
                    locale.pick("Ошибка сжатия", "Compression failed"),
                    Some(err),
                );
                Task::none()
            }
        }
    }

    pub(crate) fn undo_compress_disk_replace(&mut self) -> Option<Task<Message>> {
        if self.compress.undo_restoring {
            return Some(Task::none());
        }
        let active = self.active_path.as_deref()?;
        if !to_fs_path(active).is_file() {
            self.compress.clear_disk_undo_for_path(active);
            return None;
        }
        let undo = self.compress.pop_disk_undo_for(active)?;
        let generation = self.media_generation;
        let restore_page = self.current_page;
        let was_pdf = self.is_pdf_active();
        if was_pdf {
            self.pdf_cache.close_document();
        }
        let pause_guard = self.watcher.as_ref().map(FolderWatcher::pause);
        self.edit.last_self_saved = Some((undo.original_path.clone(), Instant::now()));
        let progress = ActiveProgress::start(ProgressKind::Restoring);
        let percent = Arc::clone(&progress.percent);
        let cancel = Arc::clone(&progress.cancel_flag);
        self.compress.undo_restoring = true;
        self.compress.undo_restore_progress = Some(progress);

        Some(Task::perform(
            async move {
                let outcome = restore_snapshot_to_path_with_progress(
                    &undo.snapshot,
                    &undo.original_path,
                    &cancel,
                    |pct| percent.store(pct, Ordering::Relaxed),
                )
                .map(|_| {
                    if !undo.replaced_in_place
                        && normalize_file_state_key(&undo.active_path)
                            != normalize_file_state_key(&undo.original_path)
                    {
                        let _ = remove_file_force(&undo.active_path);
                    }
                });
                drop(pause_guard);
                DiskUndoResult {
                    generation,
                    restore_page,
                    was_pdf,
                    undo,
                    outcome,
                }
            },
            Message::DiskUndoCompleted,
        ))
    }

    pub(crate) fn handle_disk_undo_completed(&mut self, result: DiskUndoResult) -> Task<Message> {
        self.compress.undo_restoring = false;
        self.compress.undo_restore_progress = None;
        let locale = resizer_locale(self.config.resolved_language());
        match result.outcome {
            Ok(()) => {
                self.edit.last_self_saved =
                    Some((result.undo.original_path.clone(), Instant::now()));
                self.preloader.invalidate_path(&result.undo.active_path);
                self.preloader.invalidate_path(&result.undo.original_path);
                if !result.undo.replaced_in_place || result.was_pdf {
                    self.file_thumbs.remove(&result.undo.active_path);
                }
                if result.was_pdf {
                    self.file_thumbs.remove(&result.undo.original_path);
                } else {
                    self.file_thumb_worker.refresh(&result.undo.original_path);
                }
                self.show_toast(
                    ToastTone::Info,
                    locale.pick("Оригинал восстановлен", "Original restored"),
                    None,
                );
                if result.generation != self.media_generation {
                    if !result.undo.replaced_in_place
                        && let Some(dir) = self.catalog.dir().map(Path::to_path_buf)
                    {
                        self.spawn_folder_scan(dir, self.active_path.clone());
                    }
                    return Task::none();
                }
                if result.undo.replaced_in_place {
                    return self.begin_load_file(
                        result.undo.original_path,
                        TargetPage::Exact(result.restore_page),
                    );
                }
                let preserve = self.take_edit_mode_for_file_switch();
                self.edit.active_tool = None;
                self.compress.close_panel();
                self.edit.pending_reopen_mode = preserve;
                self.open_target_path(result.undo.original_path, true)
            }
            Err(SaveError::Cancelled) => {
                if result.was_pdf && result.generation == self.media_generation {
                    self.reopen_pdf_handle_silently();
                }
                self.compress.push_disk_undo(result.undo);
                Task::none()
            }
            Err(err) => {
                if result.was_pdf && result.generation == self.media_generation {
                    self.reopen_pdf_handle_silently();
                }
                self.compress.push_disk_undo(result.undo);
                self.show_toast(
                    ToastTone::Danger,
                    locale.pick("Не удалось вернуть оригинал", "Failed to restore original"),
                    Some(err.to_string()),
                );
                Task::none()
            }
        }
    }
}
