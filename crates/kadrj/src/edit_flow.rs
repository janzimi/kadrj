//! Image editing controller for `KadrjApp`: undo/redo history, instant persisted
//! rotations when clean, atomic `Ctrl+S` / `Ctrl+Shift+S`, and watcher echo guard.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant};

use iced::widget::image::Handle as ImageHandle;
use iced::{Point, Task};
use kadrj_platform::normalize_file_state_key;
use kadrj_ui::ToastTone;
use kadrj_viewer::{
    CropHandle, CropPreset, CropSession, CropUnits, DecodedMedia, EditHistory, EditOp,
    FolderWatcher, HorizonSession, LazyTiffDocument, OverwriteOp, ReservedSpace, RgbaFrame,
    SaveAsReason, SaveError, SaveFormat, SaveImageOptions, SaveOutcome, SavePolicy, TargetPage,
    TiffPageSaveOutcome, WatchPauseGuard, apply_edit_ops_rgba, overwrite_policy_for,
    quarter_turns_from_op, read_properties, replace_tiff_page_with_progress,
    rotate_tiff_page_with_progress, save_rgba_frame_with_progress, suggest_save_as_filename,
};
use rust_i18n::t;

use crate::app::{KadrjApp, Message, PendingImageZoom, TiffEditUpdate, reindex_tiff_after_edit_bg};
use crate::compress_flow::{CompressPanelState, CompressReopenSpec};
use crate::edit_canvas::EditOverlay;
use crate::progress::{ActiveProgress, ProgressKind};
use crate::rotate_flow::{AfterRotateFlush, write_restored_snapshot_with_progress};
use crate::thumb_worker::{MAX_FILE_THUMB_SIDE, downscale_rgba};
use crate::undo_snapshot::{DiskReplaceUndo, UndoSnapshot, snapshot_original_for_undo_cancellable};

const SELF_SAVE_WATCHER_GRACE: Duration = Duration::from_secs(2);
const HORIZON_PREVIEW_MAX_PIXELS: u64 = 520_000;
const HORIZON_PREVIEW_MAX_SIDE: u32 = 1100;
const APPLY_BLINK_HALF_CYCLE_MS: u64 = 300;
const APPLY_BLINK_DURATION_MS: u64 = APPLY_BLINK_HALF_CYCLE_MS * 6;

#[derive(Debug, Clone)]
pub(crate) enum PendingUnsavedAction {
    OpenTarget {
        path: PathBuf,
        rescan_folder: bool,
    },
    SelectCatalog {
        index: usize,
        target_page: TargetPage,
    },
    SelectPage(usize),
    PasteClipboard,
    ApplyEditOp(EditOp),
    OpenCropHorizon,
    OpenCompress {
        from_edit_flow: bool,
        reopen: Option<CompressReopenSpec>,
    },
    ExitEditMode,
    CloseWindow,
}

#[derive(Debug, Clone)]
pub(crate) struct CropHorizonTool {
    pub(crate) crop: CropSession,
    pub(crate) horizon: HorizonSession,
    pub(crate) orig_size: (u32, u32),
    preview_proxy: Option<RgbaFrame>,
    pub(crate) preview_dirty: bool,
    pub(crate) line_mode: bool,
    pub(crate) line: Option<(Point, Point)>,
    pub(crate) apply_blink_since: Option<Instant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ActiveEditModeKind {
    CropHorizon,
    Compress(Option<CompressReopenSpec>),
    DocExport,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SwitchMediaTarget {
    SingleImage,
    MultiPageTiff,
    Pdf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResolvedReopenAction {
    None,
    CropHorizon,
    CompressImageOrTiff(Option<CompressReopenSpec>),
    CompressPdf,
    ExportPdfImages,
    ExportTiffImages,
}

pub(crate) const fn filter_edit_mode_for_file_switch(
    mode: Option<ActiveEditModeKind>,
    target_is_pdf: bool,
) -> Option<ActiveEditModeKind> {
    match (mode, target_is_pdf) {
        (Some(ActiveEditModeKind::CropHorizon), true) => None,
        (Some(ActiveEditModeKind::Compress(_)), true) => Some(ActiveEditModeKind::Compress(None)),
        (other, _) => other,
    }
}

pub(crate) const fn resolve_reopen_action(
    mode: Option<ActiveEditModeKind>,
    target: SwitchMediaTarget,
) -> ResolvedReopenAction {
    match (mode, target) {
        (None, _) | (Some(ActiveEditModeKind::CropHorizon), SwitchMediaTarget::Pdf) => {
            ResolvedReopenAction::None
        }
        (
            Some(ActiveEditModeKind::CropHorizon),
            SwitchMediaTarget::SingleImage | SwitchMediaTarget::MultiPageTiff,
        ) => ResolvedReopenAction::CropHorizon,
        (Some(ActiveEditModeKind::Compress(_)), SwitchMediaTarget::Pdf) => {
            ResolvedReopenAction::CompressPdf
        }
        (
            Some(ActiveEditModeKind::Compress(spec)),
            SwitchMediaTarget::SingleImage | SwitchMediaTarget::MultiPageTiff,
        ) => ResolvedReopenAction::CompressImageOrTiff(spec),
        (Some(ActiveEditModeKind::DocExport), SwitchMediaTarget::Pdf) => {
            ResolvedReopenAction::ExportPdfImages
        }
        (Some(ActiveEditModeKind::DocExport), SwitchMediaTarget::MultiPageTiff) => {
            ResolvedReopenAction::ExportTiffImages
        }
        (Some(ActiveEditModeKind::DocExport), SwitchMediaTarget::SingleImage) => {
            ResolvedReopenAction::CompressImageOrTiff(None)
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct CropHorizonReopenSpec {
    units: CropUnits,
    auto_crop: bool,
}

#[derive(Debug, Clone, Copy)]
struct ActiveSave {
    id: u64,
    in_place: bool,
}

#[derive(Debug, Clone, Copy)]
struct SaveTaskMode {
    in_place: bool,
    auto_persist: bool,
    record_disk_undo: bool,
    backup_to_trash: bool,
    tiff_rotate_turns: Option<u8>,
}

#[derive(Debug, Default)]
pub(crate) struct EditState {
    pub(crate) history: EditHistory,
    active_save: Option<ActiveSave>,
    pub(crate) save_progress: Option<ActiveProgress>,
    next_save_id: u64,
    save_dialog_generation: Option<u64>,
    pub(crate) last_self_saved: Option<(PathBuf, Instant)>,
    pub(crate) pending_unsaved: Option<PendingUnsavedAction>,
    pub(crate) after_save_action: Option<PendingUnsavedAction>,
    pub(crate) active_tool: Option<CropHorizonTool>,
    pub(crate) pending_reopen_mode: Option<ActiveEditModeKind>,
    pub(crate) width_text: String,
    pub(crate) height_text: String,
}

#[derive(Debug, Clone)]
pub struct EditSaveResult {
    pub save_id: u64,
    pub generation: u64,
    pub saved_revision: u64,
    pub in_place: bool,
    pub auto_persist: bool,
    pub outcome: Result<SaveOutcome, SaveError>,
    pub thumb: Option<RgbaFrame>,
    pub undo_snapshot: Option<UndoSnapshot>,
    pub restore_fallback: Option<(PathBuf, UndoSnapshot)>,
    pub tiff_update: Option<TiffEditUpdate>,
}

struct EditSaveBgJob {
    save_id: u64,
    generation: u64,
    saved_revision: u64,
    target: PathBuf,
    page_index: usize,
    is_tiff_in_place: bool,
    tiff_doc: Option<LazyTiffDocument>,
    frame: RgbaFrame,
    mode: SaveTaskMode,
    restore_snapshot: Option<UndoSnapshot>,
    options: SaveImageOptions,
    pause_guard: Option<WatchPauseGuard>,
    percent: Arc<AtomicU8>,
    cancel: Arc<AtomicBool>,
}

struct SaveOkFinish {
    outcome: SaveOutcome,
    saved_revision: u64,
    in_place: bool,
    auto_persist: bool,
    generation: u64,
    tiff_update: Option<TiffEditUpdate>,
}

fn execute_edit_save_bg(job: EditSaveBgJob) -> EditSaveResult {
    let (undo_snapshot, restore_fallback, outcome) = if let Some(snapshot) = job.restore_snapshot {
        let res = if job.cancel.load(Ordering::Relaxed) {
            Err(SaveError::Cancelled)
        } else {
            write_restored_snapshot_with_progress(&snapshot, &job.target, &job.cancel, |pct| {
                job.percent.store(pct, Ordering::Relaxed);
            })
        };
        let fallback = res.is_err().then_some((job.target.clone(), snapshot));
        (None, fallback, res)
    } else if job.cancel.load(Ordering::Relaxed) {
        (None, None, Err(SaveError::Cancelled))
    } else {
        let undo = if job.mode.in_place && job.mode.record_disk_undo {
            snapshot_original_for_undo_cancellable(&job.target, &job.cancel)
        } else {
            None
        };
        if job.cancel.load(Ordering::Relaxed) {
            (None, None, Err(SaveError::Cancelled))
        } else if job.is_tiff_in_place {
            let res = if let Some(turns) = job.mode.tiff_rotate_turns.filter(|&t| t % 4 != 0) {
                rotate_tiff_page_with_progress(
                    &job.target,
                    job.page_index,
                    turns,
                    job.options.backup_original_to_trash,
                    &job.cancel,
                    |pct| job.percent.store(pct, Ordering::Relaxed),
                )
                .map(TiffPageSaveOutcome::into_save_outcome)
            } else {
                replace_tiff_page_with_progress(
                    &job.frame,
                    &job.target,
                    job.page_index,
                    job.options.backup_original_to_trash,
                    &job.cancel,
                    |pct| job.percent.store(pct, Ordering::Relaxed),
                )
                .map(TiffPageSaveOutcome::into_save_outcome)
            };
            (undo, None, res)
        } else {
            let res = save_rgba_frame_with_progress(
                &job.frame,
                &job.target,
                job.options,
                &job.cancel,
                |pct| job.percent.store(pct, Ordering::Relaxed),
            );
            (undo, None, res)
        }
    };
    let tiff_update = if outcome.is_ok() {
        reindex_tiff_after_edit_bg(job.tiff_doc, job.page_index, &job.frame)
    } else {
        None
    };
    let thumb = (outcome.is_ok() && job.page_index == 0)
        .then(|| downscale_rgba(&job.frame, MAX_FILE_THUMB_SIDE));
    drop(job.pause_guard);
    EditSaveResult {
        save_id: job.save_id,
        generation: job.generation,
        saved_revision: job.saved_revision,
        in_place: job.mode.in_place,
        auto_persist: job.mode.auto_persist,
        outcome,
        thumb,
        undo_snapshot,
        restore_fallback,
        tiff_update,
    }
}

const fn save_as_reason_key(reason: SaveAsReason) -> &'static str {
    match reason {
        SaveAsReason::VectorSvg => "edit.protect_svg",
        SaveAsReason::CameraRaw => "edit.protect_raw",
        SaveAsReason::Animated => "edit.protect_animated",
        SaveAsReason::MultiPageContainer => "edit.protect_multipage",
        SaveAsReason::ExtensionMismatch => "edit.protect_mismatch",
        SaveAsReason::Document | SaveAsReason::UnsupportedFormat => "edit.protect_format",
    }
}

const fn should_mark_saved_after_save(
    in_place: bool,
    can_overwrite_in_place: bool,
    has_after_save_action: bool,
) -> bool {
    in_place || !can_overwrite_in_place || has_after_save_action
}

pub(crate) fn edit_op_osd(op: EditOp) -> String {
    match op {
        EditOp::RotateCw => "+90°".to_string(),
        EditOp::RotateCcw => "−90°".to_string(),
        EditOp::Rotate180 => "180°".to_string(),
        EditOp::FlipHorizontal => t!("edit.osd_flip_h").into_owned(),
        EditOp::FlipVertical => t!("edit.osd_flip_v").into_owned(),
        EditOp::Crop(rect) => format!("{} × {}", rect.width, rect.height),
        EditOp::Horizon { degrees, .. } => format!("{degrees:+.1}°"),
        EditOp::Resize { width, height } => format!("{width} × {height}"),
    }
}

fn format_tool_apply_osd(horizon_deg: Option<f32>, crop_dims: Option<(u32, u32)>) -> String {
    match (horizon_deg, crop_dims) {
        (Some(deg), Some((w, h))) => format!("{deg:+.1}° · {w} × {h}"),
        (Some(deg), None) => format!("{deg:+.1}°"),
        (None, Some((w, h))) => format!("{w} × {h}"),
        (None, None) => String::new(),
    }
}

fn update_tool_apply_blink(tool: &mut CropHorizonTool) {
    let pending = !tool.crop.is_full_frame() || !tool.horizon.is_identity();
    if pending {
        if tool.apply_blink_since.is_none() {
            tool.apply_blink_since = Some(Instant::now());
        }
    } else {
        tool.apply_blink_since = None;
    }
}

fn downscale_horizon_proxy(frame: &RgbaFrame, max_side: u32) -> RgbaFrame {
    let limit = max_side.max(1);
    if frame.width <= limit && frame.height <= limit {
        return frame.clone();
    }
    let (dst_w, dst_h) = if frame.width >= frame.height {
        let h =
            ((u64::from(frame.height) * u64::from(limit)) / u64::from(frame.width.max(1))).max(1);
        (limit, h as u32)
    } else {
        let w =
            ((u64::from(frame.width) * u64::from(limit)) / u64::from(frame.height.max(1))).max(1);
        (w as u32, limit)
    };
    apply_edit_ops_rgba(
        frame,
        &[EditOp::Resize {
            width: dst_w,
            height: dst_h,
        }],
    )
}

fn make_horizon_proxy(frame: &RgbaFrame) -> RgbaFrame {
    let pixels = u64::from(frame.width) * u64::from(frame.height);
    let max_side = frame.width.max(frame.height);
    if pixels <= HORIZON_PREVIEW_MAX_PIXELS && max_side <= HORIZON_PREVIEW_MAX_SIDE {
        return frame.clone();
    }
    let area_side = if pixels > HORIZON_PREVIEW_MAX_PIXELS {
        let ratio = (HORIZON_PREVIEW_MAX_PIXELS as f64 / pixels as f64).sqrt();
        (f64::from(max_side) * ratio).floor().max(64.0) as u32
    } else {
        max_side
    };
    let target_side = area_side.clamp(1, HORIZON_PREVIEW_MAX_SIDE);
    downscale_horizon_proxy(frame, target_side)
}

fn bounded_horizon_preview_input(proxy: &RgbaFrame, session: HorizonSession) -> RgbaFrame {
    let (out_w, out_h) = session.output_dimensions((proxy.width, proxy.height));
    let out_pixels = u64::from(out_w) * u64::from(out_h);
    if out_pixels <= HORIZON_PREVIEW_MAX_PIXELS {
        return proxy.clone();
    }
    let ratio = (HORIZON_PREVIEW_MAX_PIXELS as f64 / out_pixels as f64).sqrt();
    let target_side = (f64::from(proxy.width.max(proxy.height)) * ratio)
        .floor()
        .max(64.0) as u32;
    downscale_horizon_proxy(proxy, target_side)
}

fn format_crop_dim(session: &CropSession, is_width: bool) -> String {
    match session.units() {
        CropUnits::Pixels => {
            if is_width {
                session.rect().width.to_string()
            } else {
                session.rect().height.to_string()
            }
        }
        CropUnits::Millimeters => {
            let (mm_w, mm_h) = session.dimensions_mm();
            format!("{:.1}", if is_width { mm_w } else { mm_h })
        }
    }
}

pub(crate) fn sanitize_numeric_input(raw: &str, allow_decimal: bool, max_len: usize) -> String {
    let mut out = String::with_capacity(raw.len().min(max_len));
    let mut seen_sep = false;
    for ch in raw.chars() {
        if out.len() >= max_len {
            break;
        }
        if ch.is_ascii_digit() {
            out.push(ch);
        } else if allow_decimal && (ch == '.' || ch == ',') && !seen_sep {
            seen_sep = true;
            out.push(ch);
        }
    }
    out
}

impl KadrjApp {
    pub(crate) fn reset_edit_state(&mut self) {
        self.reset_edit_state_for_switch(None, false);
    }

    pub(crate) fn reset_edit_state_for_switch(
        &mut self,
        preserve: Option<ActiveEditModeKind>,
        target_is_pdf: bool,
    ) {
        self.edit.history.clear();
        self.rotate.reset();
        self.edit.active_save = None;
        self.edit.save_progress = None;
        self.edit.save_dialog_generation = None;
        self.edit.pending_unsaved = None;
        self.edit.after_save_action = None;
        self.edit.pending_reopen_mode = preserve;
        match preserve {
            Some(ActiveEditModeKind::CropHorizon) => {
                self.compress.close_panel();
                if let Some(tool) = self.edit.active_tool.as_mut() {
                    tool.crop.reset();
                    tool.horizon.reset();
                    tool.preview_dirty = false;
                    tool.line_mode = false;
                    tool.line = None;
                    tool.apply_blink_since = None;
                }
            }
            Some(ActiveEditModeKind::Compress(_)) if !target_is_pdf => {
                self.edit.active_tool = None;
                self.compress.suspend_panel_for_switch();
            }
            Some(ActiveEditModeKind::Compress(_) | ActiveEditModeKind::DocExport) | None => {
                self.edit.active_tool = None;
                self.compress.close_panel();
            }
        }
    }

    pub(crate) fn is_saving(&self) -> bool {
        self.edit.active_save.is_some()
            || self.rotate.is_saving()
            || self.compress.undo_restoring
            || self.delete_page.active
    }

    pub(crate) fn is_non_rotate_save_busy(&self) -> bool {
        self.edit.active_save.is_some()
            || self.edit.save_dialog_generation.is_some()
            || self.compress.is_busy()
            || self.delete_page.active
    }

    fn is_save_busy(&self) -> bool {
        self.is_non_rotate_save_busy() || self.rotate.is_saving()
    }

    pub(crate) fn is_editing_tool_active(&self) -> bool {
        self.edit.active_tool.is_some()
    }

    pub(crate) fn can_undo_active(&self) -> bool {
        !self.is_save_busy()
            && (self.rotate.is_pending()
                || self.has_pending_tool_changes()
                || self.has_pending_compress_changes()
                || self.edit.history.can_undo()
                || self.compress.has_disk_undo_for(self.active_path.as_deref()))
    }

    pub(crate) fn can_redo_active(&self) -> bool {
        !self.is_save_busy() && self.rotate.is_idle() && self.edit.history.can_redo()
    }

    pub(crate) fn is_apply_blink_active(&self) -> bool {
        if self.system_prefs.reduced_motion {
            return false;
        }
        self.edit.active_tool.as_ref().is_some_and(|tool| {
            tool.apply_blink_since.is_some_and(|since| {
                since.elapsed() < Duration::from_millis(APPLY_BLINK_DURATION_MS)
            })
        })
    }

    pub(crate) fn is_apply_blink_bright(&self) -> bool {
        if self.system_prefs.reduced_motion {
            return false;
        }
        self.edit.active_tool.as_ref().is_some_and(|tool| {
            tool.apply_blink_since.is_some_and(|since| {
                let ms = since.elapsed().as_millis() as u64;
                ms < APPLY_BLINK_DURATION_MS && (ms / APPLY_BLINK_HALF_CYCLE_MS).is_multiple_of(2)
            })
        })
    }

    pub(crate) fn active_edit_mode_kind(&self) -> Option<ActiveEditModeKind> {
        if self.compress.pdf_export.is_some() {
            return Some(ActiveEditModeKind::DocExport);
        }
        if self.is_compress_panel_open() {
            let spec = self
                .active_compress_reopen_spec()
                .map(CompressReopenSpec::without_edit_flow);
            return Some(ActiveEditModeKind::Compress(spec));
        }
        self.edit
            .active_tool
            .as_ref()
            .map(|_| ActiveEditModeKind::CropHorizon)
    }

    pub(crate) fn has_uncommitted_changes(&self) -> bool {
        self.has_unsaved_edits()
            || self.has_pending_tool_changes()
            || self.has_pending_compress_changes()
    }

    pub(crate) fn take_edit_mode_for_file_switch(&mut self) -> Option<ActiveEditModeKind> {
        self.edit.pending_reopen_mode.take().or_else(|| {
            self.config
                .ui_layout
                .keep_edit_mode_on_file_switch
                .then(|| self.active_edit_mode_kind())
                .flatten()
        })
    }

    pub(crate) fn reopen_pending_edit_mode(&mut self) -> Task<Message> {
        let target = if self.is_pdf_active() {
            SwitchMediaTarget::Pdf
        } else if matches!(
            self.active_media.as_deref(),
            Some(DecodedMedia::MultiPageTiff(_))
        ) {
            SwitchMediaTarget::MultiPageTiff
        } else {
            SwitchMediaTarget::SingleImage
        };
        match resolve_reopen_action(self.edit.pending_reopen_mode.take(), target) {
            ResolvedReopenAction::None => Task::none(),
            ResolvedReopenAction::CropHorizon => {
                self.edit.active_tool = None;
                self.open_crop_horizon_tool()
            }
            ResolvedReopenAction::CompressImageOrTiff(Some(spec)) => {
                self.reopen_compress_panel(spec)
            }
            ResolvedReopenAction::CompressImageOrTiff(None) => self.open_compress_panel(false),
            ResolvedReopenAction::CompressPdf => self.open_pdf_compress_panel(),
            ResolvedReopenAction::ExportPdfImages => self.open_pdf_export_panel(),
            ResolvedReopenAction::ExportTiffImages => self.open_tiff_export_panel(),
        }
    }

    pub(crate) fn has_pending_tool_changes(&self) -> bool {
        self.edit
            .active_tool
            .as_ref()
            .is_some_and(|tool| !tool.crop.is_full_frame() || !tool.horizon.is_identity())
    }

    pub(crate) fn fit_for_edit_tool(&mut self) {
        self.fitter
            .set_allow_upscale_on_fit(self.image_fit_allows_upscale());
        self.fitter.set_fit_window();
        self.schedule_svg_rerender();
    }

    fn active_reopen_spec(&self) -> Option<CropHorizonReopenSpec> {
        let tool = self.edit.active_tool.as_ref()?;
        Some(CropHorizonReopenSpec {
            units: tool.crop.units(),
            auto_crop: tool.horizon.auto_crop(),
        })
    }

    fn reopen_crop_horizon_tool(&mut self, spec: CropHorizonReopenSpec) {
        let Some(frame) = self.current_committed_rgba() else {
            return;
        };
        let mut crop = CropSession::new(frame.width, frame.height);
        crop.set_units(spec.units);
        let mut horizon = HorizonSession::new();
        horizon.set_auto_crop(spec.auto_crop);
        let orig_size = (frame.width, frame.height);
        self.edit.active_tool = Some(CropHorizonTool {
            crop,
            horizon,
            orig_size,
            preview_proxy: None,
            preview_dirty: false,
            line_mode: false,
            line: None,
            apply_blink_since: None,
        });
        self.sync_crop_input_texts();
        self.fit_for_edit_tool();
    }

    pub(crate) fn active_edit_overlay(&self) -> Option<EditOverlay> {
        let tool = self.edit.active_tool.as_ref()?;
        if tool.line_mode {
            Some(EditOverlay::Horizon { line: tool.line })
        } else {
            Some(EditOverlay::Crop {
                rect: tool.crop.rect(),
                frame_size: tool.crop.frame_size(),
            })
        }
    }

    fn sync_crop_input_texts(&mut self) {
        let Some(tool) = self.edit.active_tool.as_ref() else {
            return;
        };
        self.edit.width_text = format_crop_dim(&tool.crop, true);
        self.edit.height_text = format_crop_dim(&tool.crop, false);
    }

    pub(crate) fn open_crop_horizon_tool(&mut self) -> Task<Message> {
        if self.is_pdf_active() || self.is_non_rotate_save_busy() {
            return Task::none();
        }
        if let Some(task) = self.flush_rotation_before(AfterRotateFlush::OpenCropHorizon) {
            return task;
        }
        if self.has_pending_compress_changes() {
            self.edit.pending_unsaved = Some(PendingUnsavedAction::OpenCropHorizon);
            return Task::none();
        }
        self.compress.close_panel();
        if self.edit.active_tool.is_some() {
            return Task::none();
        }
        let Some(frame) = self.current_committed_rgba() else {
            return Task::none();
        };
        let orig_size = (frame.width, frame.height);
        self.edit.active_tool = Some(CropHorizonTool {
            crop: CropSession::new(frame.width, frame.height),
            horizon: HorizonSession::new(),
            orig_size,
            preview_proxy: None,
            preview_dirty: false,
            line_mode: false,
            line: None,
            apply_blink_since: None,
        });
        self.sync_crop_input_texts();
        self.fit_for_edit_tool();
        self.maybe_auto_open_sidebar_for_edit()
    }

    pub(crate) fn discard_active_edit_tool_for_switch(&mut self) -> Task<Message> {
        let restore_full = self
            .edit
            .active_tool
            .take()
            .is_some_and(|tool| tool.preview_dirty);
        if restore_full {
            return self
                .render_history_and_commit()
                .map_or_else(Task::none, |(_, task)| task);
        }
        Task::none()
    }

    pub(crate) fn request_exit_edit_mode(&mut self) -> Task<Message> {
        if self.is_save_busy() {
            return Task::none();
        }
        if self.has_uncommitted_changes() {
            self.edit.pending_unsaved = Some(PendingUnsavedAction::ExitEditMode);
            return Task::none();
        }
        self.force_exit_edit_mode(false)
    }

    fn force_exit_edit_mode(&mut self, discard_edits: bool) -> Task<Message> {
        let was_dirty = self.has_unsaved_edits();
        let was_preview_dirty = self.is_horizon_preview_dirty();
        self.edit.active_tool = None;
        self.compress.close_panel();
        self.edit.pending_reopen_mode = None;
        self.maybe_restore_sidebar_after_edit();
        self.fitter
            .set_allow_upscale_on_fit(self.image_fit_allows_upscale());
        self.fitter
            .clamp_pan(self.viewport_size, ReservedSpace::default());
        if discard_edits && was_dirty {
            self.edit.history.clear();
            if let Some(path) = self.active_path.clone() {
                return self.begin_load_file(path, TargetPage::Exact(self.current_page));
            }
            return self
                .render_history_and_commit()
                .map_or_else(Task::none, |(_, task)| task);
        }
        if was_preview_dirty {
            return self
                .render_history_and_commit()
                .map_or_else(Task::none, |(_, task)| task);
        }
        Task::none()
    }

    pub(crate) fn apply_active_edit_tool(&mut self) -> Task<Message> {
        self.apply_active_edit_tool_inner(true)
    }

    pub(crate) fn commit_active_edit_tool_without_reopen(&mut self) -> Task<Message> {
        self.apply_active_edit_tool_inner(false)
    }

    fn apply_active_edit_tool_inner(&mut self, allow_reopen: bool) -> Task<Message> {
        if self.is_save_busy() {
            return Task::none();
        }
        let reopen_spec = allow_reopen.then(|| self.active_reopen_spec()).flatten();
        let Some(tool) = self.edit.active_tool.take() else {
            return Task::none();
        };
        let has_horizon = !tool.horizon.is_identity();
        let has_crop = !tool.crop.is_full_frame();
        self.fitter
            .set_allow_upscale_on_fit(self.image_fit_allows_upscale());
        if !has_horizon && !has_crop {
            if allow_reopen {
                self.edit.active_tool = Some(CropHorizonTool {
                    preview_dirty: false,
                    line: None,
                    apply_blink_since: None,
                    ..tool
                });
            } else {
                self.fitter
                    .clamp_pan(self.viewport_size, ReservedSpace::default());
            }
            if tool.preview_dirty {
                return self
                    .render_history_and_commit()
                    .map_or_else(Task::none, |(_, task)| task);
            }
            return Task::none();
        }
        if has_horizon {
            self.edit.history.push(
                EditOp::Horizon {
                    degrees: tool.horizon.degrees(),
                    auto_crop: tool.horizon.auto_crop(),
                },
                false,
            );
        }
        if has_crop {
            self.edit
                .history
                .push(EditOp::Crop(tool.crop.rect().to_crop_rect()), false);
        }
        let Some((_, commit_task)) = self.render_history_and_commit() else {
            return Task::none();
        };
        let osd = format_tool_apply_osd(
            has_horizon.then_some(tool.horizon.degrees()),
            has_crop.then(|| (tool.crop.rect().width, tool.crop.rect().height)),
        );
        if !osd.is_empty() {
            self.show_osd(osd);
        }
        if let Some(spec) = reopen_spec {
            self.reopen_crop_horizon_tool(spec);
        }
        commit_task
    }

    fn sync_after_horizon_change(&mut self) -> Task<Message> {
        let needs_proxy = self
            .edit
            .active_tool
            .as_ref()
            .is_some_and(|tool| !tool.horizon.is_identity() && tool.preview_proxy.is_none());
        let lazy_proxy = if needs_proxy {
            self.current_committed_rgba()
                .map(|frame| make_horizon_proxy(&frame))
        } else {
            None
        };
        let Some(tool) = self.edit.active_tool.as_mut() else {
            return Task::none();
        };
        if let Some(proxy) = lazy_proxy {
            tool.preview_proxy = Some(proxy);
        }
        let rotated_size = tool.horizon.output_dimensions(tool.orig_size);
        tool.crop.resize_frame(rotated_size);
        update_tool_apply_blink(tool);
        let is_identity = tool.horizon.is_identity();
        let was_dirty = tool.preview_dirty;
        if is_identity {
            tool.preview_dirty = false;
            self.sync_crop_input_texts();
            if was_dirty {
                let zoom = PendingImageZoom::FitEdit {
                    allow_upscale: self.image_fit_allows_upscale(),
                };
                return self
                    .render_history_and_commit_with_zoom(zoom)
                    .map_or_else(Task::none, |(_, task)| task);
            }
            return Task::none();
        }
        let Some(proxy) = tool.preview_proxy.as_ref() else {
            return Task::none();
        };
        let preview_input = bounded_horizon_preview_input(proxy, tool.horizon);
        let downscaled = tool.orig_size != (preview_input.width, preview_input.height);
        let degrees = tool.horizon.degrees();
        let auto_crop = tool.horizon.auto_crop();
        tool.preview_dirty = true;
        self.sync_crop_input_texts();
        let displayed =
            apply_edit_ops_rgba(&preview_input, &[EditOp::Horizon { degrees, auto_crop }]);
        self.svg_state.clear();
        let Some(base) = self.current_base_rgba() else {
            return Task::none();
        };
        let allow_upscale = downscaled || self.image_fit_allows_upscale();
        self.schedule_frame_commit(
            base,
            displayed,
            PendingImageZoom::FitEdit { allow_upscale },
            false,
            false,
        )
    }

    pub(crate) fn handle_horizon_degrees(&mut self, degrees: f32) -> Task<Message> {
        if let Some(tool) = self.edit.active_tool.as_mut() {
            tool.horizon.set_degrees(degrees);
            tool.line = None;
            return self.sync_after_horizon_change();
        }
        Task::none()
    }

    pub(crate) fn handle_horizon_step(&mut self, steps: i32) -> Task<Message> {
        if let Some(tool) = self.edit.active_tool.as_mut() {
            tool.horizon.step(steps);
            tool.line = None;
            return self.sync_after_horizon_change();
        }
        Task::none()
    }

    pub(crate) fn handle_horizon_auto_crop(&mut self) -> Task<Message> {
        if let Some(tool) = self.edit.active_tool.as_mut() {
            tool.horizon.set_auto_crop(!tool.horizon.auto_crop());
            return self.sync_after_horizon_change();
        }
        Task::none()
    }

    pub(crate) fn handle_toggle_horizon_line_mode(&mut self) {
        if let Some(tool) = self.edit.active_tool.as_mut() {
            tool.line_mode = !tool.line_mode;
            tool.line = None;
        }
    }

    pub(crate) fn handle_horizon_line_update(&mut self, start: Point, end: Point) {
        if let Some(tool) = self.edit.active_tool.as_mut() {
            tool.line = Some((start, end));
        }
    }

    pub(crate) fn handle_horizon_line_commit(&mut self, start: Point, end: Point) -> Task<Message> {
        let applied = if let Some(tool) = self.edit.active_tool.as_mut() {
            tool.line = None;
            let ok = tool.horizon.apply_line((start.x, start.y), (end.x, end.y));
            if ok {
                tool.line_mode = false;
            }
            ok
        } else {
            false
        };
        if applied {
            return self.sync_after_horizon_change();
        }
        Task::none()
    }

    pub(crate) fn handle_crop_drag_start(&mut self, handle: CropHandle) {
        if let Some(tool) = self.edit.active_tool.as_mut() {
            tool.crop.begin_drag(handle);
        }
    }

    pub(crate) fn handle_crop_drag_update(&mut self, dx: i32, dy: i32) {
        if let Some(tool) = self.edit.active_tool.as_mut() {
            tool.crop.update_drag((dx, dy));
            self.sync_crop_input_texts();
        }
    }

    pub(crate) fn handle_crop_drag_end(&mut self) {
        if let Some(tool) = self.edit.active_tool.as_mut() {
            tool.crop.end_drag();
            update_tool_apply_blink(tool);
            self.sync_crop_input_texts();
        }
    }

    pub(crate) fn handle_crop_preset(&mut self, preset: CropPreset) {
        if let Some(tool) = self.edit.active_tool.as_mut() {
            tool.crop.set_preset(preset);
            update_tool_apply_blink(tool);
            self.sync_crop_input_texts();
        }
    }

    pub(crate) fn handle_crop_units(&mut self, units: CropUnits) {
        if let Some(tool) = self.edit.active_tool.as_mut() {
            tool.crop.set_units(units);
            self.sync_crop_input_texts();
        }
    }

    pub(crate) fn handle_crop_width_input(&mut self, raw: &str) {
        let Some(tool) = self.edit.active_tool.as_ref() else {
            return;
        };
        let units = tool.crop.units();
        self.edit.width_text = match units {
            CropUnits::Pixels => sanitize_numeric_input(raw, false, 6),
            CropUnits::Millimeters => sanitize_numeric_input(raw, true, 8),
        };
        let Some(tool) = self.edit.active_tool.as_mut() else {
            return;
        };
        let session = &mut tool.crop;
        let applied = match units {
            CropUnits::Pixels => self
                .edit
                .width_text
                .parse::<u32>()
                .ok()
                .filter(|&v| v >= 1)
                .is_some_and(|val| {
                    session.set_width_px(val);
                    true
                }),
            CropUnits::Millimeters => self
                .edit
                .width_text
                .replace(',', ".")
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v > 0.0)
                .is_some_and(|val| {
                    session.set_width_mm(val);
                    true
                }),
        };
        if applied
            && session
                .preset()
                .aspect_ratio(session.frame_size())
                .is_some()
        {
            self.edit.height_text = format_crop_dim(session, false);
        }
        update_tool_apply_blink(tool);
    }

    pub(crate) fn handle_crop_height_input(&mut self, raw: &str) {
        let Some(tool) = self.edit.active_tool.as_ref() else {
            return;
        };
        let units = tool.crop.units();
        self.edit.height_text = match units {
            CropUnits::Pixels => sanitize_numeric_input(raw, false, 6),
            CropUnits::Millimeters => sanitize_numeric_input(raw, true, 8),
        };
        let Some(tool) = self.edit.active_tool.as_mut() else {
            return;
        };
        let session = &mut tool.crop;
        let applied = match units {
            CropUnits::Pixels => self
                .edit
                .height_text
                .parse::<u32>()
                .ok()
                .filter(|&v| v >= 1)
                .is_some_and(|val| {
                    session.set_height_px(val);
                    true
                }),
            CropUnits::Millimeters => self
                .edit
                .height_text
                .replace(',', ".")
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v > 0.0)
                .is_some_and(|val| {
                    session.set_height_mm(val);
                    true
                }),
        };
        if applied
            && session
                .preset()
                .aspect_ratio(session.frame_size())
                .is_some()
        {
            self.edit.width_text = format_crop_dim(session, true);
        }
        update_tool_apply_blink(tool);
    }

    pub(crate) fn handle_reset_active_tool(&mut self) -> Task<Message> {
        let Some(tool) = self.edit.active_tool.as_mut() else {
            return Task::none();
        };
        let units = tool.crop.units();
        let mut fresh_crop = CropSession::new(tool.orig_size.0, tool.orig_size.1);
        fresh_crop.set_units(units);
        tool.crop = fresh_crop;
        tool.horizon.reset();
        tool.line_mode = false;
        tool.line = None;
        tool.apply_blink_since = None;
        let was_dirty = tool.preview_dirty;
        tool.preview_dirty = false;
        self.sync_crop_input_texts();
        if was_dirty {
            let zoom = PendingImageZoom::FitEdit {
                allow_upscale: self.image_fit_allows_upscale(),
            };
            return self
                .render_history_and_commit_with_zoom(zoom)
                .map_or_else(Task::none, |(_, task)| task);
        }
        Task::none()
    }

    pub(crate) fn is_horizon_preview_dirty(&self) -> bool {
        self.edit
            .active_tool
            .as_ref()
            .is_some_and(|tool| tool.preview_dirty)
    }

    pub(crate) fn is_horizon_preview_downscaled(&self) -> bool {
        self.edit.active_tool.as_ref().is_some_and(|tool| {
            tool.preview_dirty
                && tool
                    .preview_proxy
                    .as_ref()
                    .is_some_and(|proxy| tool.orig_size != (proxy.width, proxy.height))
        })
    }

    pub(crate) fn is_image_unedited(&self) -> bool {
        self.edit.history.cursor() == 0 && !self.is_horizon_preview_dirty() && self.rotate.is_idle()
    }

    pub(crate) fn has_unsaved_edits(&self) -> bool {
        !self.is_pdf_active() && self.edit.history.is_dirty()
    }

    pub(crate) fn is_recent_self_save(&self, path: &Path) -> bool {
        self.edit
            .last_self_saved
            .as_ref()
            .is_some_and(|(saved, at)| {
                at.elapsed() < SELF_SAVE_WATCHER_GRACE
                    && normalize_file_state_key(saved) == normalize_file_state_key(path)
            })
    }

    pub(crate) fn is_recent_in_place_save(&self) -> bool {
        self.edit.active_save.is_some_and(|active| active.in_place)
            || self.rotate.is_saving()
            || self.compress.undo_restoring
            || self.delete_page.active
            || self
                .edit
                .last_self_saved
                .as_ref()
                .is_some_and(|(_, at)| at.elapsed() < SELF_SAVE_WATCHER_GRACE)
    }

    pub(crate) fn current_base_rgba(&self) -> Option<RgbaFrame> {
        self.frame_state
            .pending_source()
            .cloned()
            .or_else(|| self.source_rgba.clone())
    }

    fn current_displayed_rgba(&self) -> Option<RgbaFrame> {
        self.frame_state
            .pending_displayed()
            .cloned()
            .or_else(|| self.active_rgba.clone())
    }

    pub(crate) fn current_committed_rgba(&self) -> Option<RgbaFrame> {
        if self.is_horizon_preview_dirty() {
            let base = self.current_base_rgba()?;
            let ops = self.edit.history.active_ops();
            return Some(apply_edit_ops_rgba(&base, &ops));
        }
        self.current_displayed_rgba()
    }

    pub(crate) fn active_overwrite_policy_for(&self, op: OverwriteOp) -> Option<SavePolicy> {
        let path = self.active_path.as_deref()?;
        let is_animated = self
            .active_media
            .as_deref()
            .is_some_and(|media| matches!(media, DecodedMedia::Animated(_)));
        Some(overwrite_policy_for(
            path,
            is_animated,
            self.total_pages(),
            op,
        ))
    }

    fn active_overwrite_policy(&self) -> Option<SavePolicy> {
        self.active_overwrite_policy_for(OverwriteOp::PixelEdit)
    }

    pub(crate) fn can_overwrite_in_place(&self) -> bool {
        matches!(
            self.active_overwrite_policy(),
            Some(SavePolicy::Overwrite(_))
        )
    }

    pub(crate) fn render_history_and_commit(&mut self) -> Option<(RgbaFrame, Task<Message>)> {
        self.render_history_and_commit_with_zoom(PendingImageZoom::KeepIfSameDims)
    }

    fn render_history_and_commit_with_zoom(
        &mut self,
        zoom: PendingImageZoom,
    ) -> Option<(RgbaFrame, Task<Message>)> {
        let base = self.current_base_rgba()?;
        let ops = self.edit.history.active_ops();
        let displayed = apply_edit_ops_rgba(&base, &ops);
        self.svg_state.clear();
        let is_svg = self
            .active_media
            .as_deref()
            .is_some_and(|media| matches!(media, DecodedMedia::VectorSvg(_)));
        let rerender_svg = is_svg && ops.is_empty();
        let commit_task =
            self.schedule_frame_commit(base, displayed.clone(), zoom, false, rerender_svg);
        Some((displayed, commit_task))
    }

    fn spawn_save_task(
        &mut self,
        frame: RgbaFrame,
        target: PathBuf,
        mode: SaveTaskMode,
        restore_snapshot: Option<UndoSnapshot>,
    ) -> Task<Message> {
        let generation = self.media_generation;
        let saved_revision = self.edit.history.revision();
        self.edit.next_save_id = self.edit.next_save_id.saturating_add(1);
        let save_id = self.edit.next_save_id;
        let options = SaveImageOptions {
            backup_original_to_trash: mode.backup_to_trash
                && self.config.viewer.backup_original_to_trash,
            quality_override: None,
        };
        let pause_guard = mode
            .in_place
            .then(|| self.watcher.as_ref().map(FolderWatcher::pause))
            .flatten();
        if mode.in_place {
            self.edit.last_self_saved = Some((target.clone(), Instant::now()));
        }
        let progress_kind = if restore_snapshot.is_some() {
            ProgressKind::Restoring
        } else {
            ProgressKind::Saving
        };
        let progress = ActiveProgress::start(progress_kind);
        let percent = Arc::clone(&progress.percent);
        let cancel = Arc::clone(&progress.cancel_flag);
        let is_tiff_in_place = mode.in_place
            && matches!(
                self.active_overwrite_policy_for(OverwriteOp::PixelEdit),
                Some(SavePolicy::Overwrite(SaveFormat::Tiff))
            );
        let tiff_doc = mode.in_place.then(|| self.active_tiff_doc()).flatten();
        let page_index = if tiff_doc.is_some() {
            self.current_page
        } else {
            0
        };
        self.edit.active_save = Some(ActiveSave {
            id: save_id,
            in_place: mode.in_place,
        });
        self.edit.save_progress = Some(progress);
        let job = EditSaveBgJob {
            save_id,
            generation,
            saved_revision,
            target,
            page_index,
            is_tiff_in_place,
            tiff_doc,
            frame,
            mode,
            restore_snapshot,
            options,
            pause_guard,
            percent,
            cancel,
        };
        Task::perform(
            async move { execute_edit_save_bg(job) },
            Message::EditSaveCompleted,
        )
    }

    pub(crate) fn apply_edit_op(&mut self, op: EditOp) -> Task<Message> {
        if self.is_pdf_active() {
            self.show_toast(
                ToastTone::Info,
                t!("msg.future_feature"),
                Some("v0.4.0".to_string()),
            );
            return Task::none();
        }
        if op.is_quarter_rotation() {
            return self.handle_quarter_rotation(op);
        }
        if self.is_non_rotate_save_busy() || self.current_base_rgba().is_none() {
            return Task::none();
        }
        if let Some(task) = self.flush_rotation_before(AfterRotateFlush::ApplyEditOp(op)) {
            return task;
        }
        if self.has_pending_tool_changes() || self.has_pending_compress_changes() {
            self.edit.pending_unsaved = Some(PendingUnsavedAction::ApplyEditOp(op));
            return Task::none();
        }
        self.edit.active_tool = None;
        self.compress.close_panel();
        self.maybe_restore_sidebar_after_edit();
        self.fitter
            .set_allow_upscale_on_fit(self.image_fit_allows_upscale());
        self.edit.history.push(op, false);
        let Some((_, commit_task)) = self.render_history_and_commit() else {
            return Task::none();
        };
        self.show_osd(edit_op_osd(op));
        commit_task
    }

    pub(crate) fn handle_undo(&mut self) -> Task<Message> {
        if self.is_save_busy() {
            return Task::none();
        }
        if let Some(task) = self.cancel_pending_rotation() {
            return task;
        }
        if self.has_pending_tool_changes() {
            self.show_osd(t!("edit.undone"));
            return self.handle_reset_active_tool();
        }
        if self.has_pending_compress_changes() {
            self.show_osd(t!("edit.undone"));
            return self.handle_compress_reset();
        }
        let reopen_spec = self.active_reopen_spec();
        let reopen_compress = self.active_compress_reopen_spec();
        let last_op_before_undo = self.edit.history.active_ops().last().copied();
        let Some(undone) = self.edit.history.undo() else {
            if let Some(task) = self.undo_compress_disk_replace() {
                return task;
            }
            return Task::none();
        };
        self.edit.active_tool = None;
        self.compress.close_panel();
        let auto_revert =
            self.edit.history.is_undo_of_auto_persisted(undone) && self.can_overwrite_in_place();
        let Some((displayed, commit_task)) = self.render_history_and_commit() else {
            return Task::none();
        };
        let mut tasks = vec![commit_task];
        if let Some(spec) = reopen_spec {
            self.reopen_crop_horizon_tool(spec);
        } else if let Some(spec) = reopen_compress {
            tasks.push(self.reopen_compress_panel(spec));
        }
        self.show_osd(t!("edit.undone"));
        if auto_revert && let Some(path) = self.active_path.clone() {
            let restore_snapshot = self
                .compress
                .pop_disk_undo_for(&path)
                .map(|undo| undo.snapshot);
            let inverse_turns = last_op_before_undo
                .and_then(quarter_turns_from_op)
                .map(|turns| (4 - turns) % 4);
            let save_task = self.spawn_save_task(
                displayed,
                path,
                SaveTaskMode {
                    in_place: true,
                    auto_persist: true,
                    record_disk_undo: false,
                    backup_to_trash: false,
                    tiff_rotate_turns: inverse_turns,
                },
                restore_snapshot,
            );
            tasks.push(save_task);
        }
        Task::batch(tasks)
    }

    pub(crate) fn handle_redo(&mut self) -> Task<Message> {
        if self.is_save_busy() || !self.rotate.is_idle() {
            return Task::none();
        }
        let reopen_spec = self.active_reopen_spec();
        let reopen_compress = self.active_compress_reopen_spec();
        let Some(redone) = self.edit.history.redo() else {
            return Task::none();
        };
        self.edit.active_tool = None;
        self.compress.close_panel();
        let auto_reapply =
            self.edit.history.is_redo_of_auto_persisted(redone) && self.can_overwrite_in_place();
        let Some((displayed, commit_task)) = self.render_history_and_commit() else {
            return Task::none();
        };
        let mut tasks = vec![commit_task];
        if let Some(spec) = reopen_spec {
            self.reopen_crop_horizon_tool(spec);
        } else if let Some(spec) = reopen_compress {
            tasks.push(self.reopen_compress_panel(spec));
        }
        self.show_osd(t!("edit.redone"));
        if auto_reapply && let Some(path) = self.active_path.clone() {
            let redo_turns = self
                .edit
                .history
                .active_ops()
                .last()
                .copied()
                .and_then(quarter_turns_from_op);
            let save_task = self.spawn_save_task(
                displayed,
                path,
                SaveTaskMode {
                    in_place: true,
                    auto_persist: true,
                    record_disk_undo: true,
                    backup_to_trash: true,
                    tiff_rotate_turns: redo_turns,
                },
                None,
            );
            tasks.push(save_task);
        }
        Task::batch(tasks)
    }

    fn commit_active_compress_or_export(&mut self) -> Task<Message> {
        if self.compress.pdf_export.is_some() {
            return self.pdf_export_commit();
        }
        if let Some(pdf_panel) = self.compress.pdf_panel.as_ref() {
            if pdf_panel.estimate_error.is_some() {
                return Task::none();
            }
            return self.pdf_compress_commit();
        }
        if self
            .compress
            .panel
            .as_ref()
            .is_some_and(CompressPanelState::is_tiff_pdf)
        {
            return self.start_tiff_pdf_export();
        }
        self.commit_compress_panel()
    }

    pub(crate) fn handle_save_overwrite(&mut self) -> Task<Message> {
        if self.is_non_rotate_save_busy() {
            return Task::none();
        }
        if let Some(task) = self.flush_rotation_before(AfterRotateFlush::NotifySaved) {
            return task;
        }
        if self.is_compress_panel_open() && self.edit.after_save_action.is_none() {
            return self.commit_active_compress_or_export();
        }
        if self.is_pdf_active() {
            return Task::none();
        }
        let keep_open = self.config.ui_layout.keep_edit_mode_on_file_switch
            && self.edit.after_save_action.is_none();
        let apply_task = if self.has_pending_tool_changes() {
            if keep_open {
                self.apply_active_edit_tool()
            } else {
                self.commit_active_edit_tool_without_reopen()
            }
        } else {
            Task::none()
        };
        if !keep_open && self.edit.after_save_action.is_none() && self.is_editing_tool_active() {
            self.edit.active_tool = None;
            self.maybe_restore_sidebar_after_edit();
        }
        let Some(frame) = self.current_committed_rgba() else {
            return apply_task;
        };
        let Some(path) = self.active_path.clone() else {
            return Task::batch([apply_task, self.handle_save_as_dialog()]);
        };
        if !self.has_unsaved_edits() {
            return apply_task;
        }
        let save_task = match self.active_overwrite_policy() {
            Some(SavePolicy::Overwrite(_)) => self.spawn_save_task(
                frame,
                path,
                SaveTaskMode {
                    in_place: true,
                    auto_persist: false,
                    record_disk_undo: true,
                    backup_to_trash: true,
                    tiff_rotate_turns: None,
                },
                None,
            ),
            Some(SavePolicy::RequireSaveAs(reason) | SavePolicy::Blocked(reason)) => {
                self.show_toast(ToastTone::Info, t!(save_as_reason_key(reason)), None);
                self.handle_save_as_dialog()
            }
            None => self.handle_save_as_dialog(),
        };
        Task::batch([apply_task, save_task])
    }

    pub(crate) fn handle_save_as_dialog(&mut self) -> Task<Message> {
        if self.is_pdf_active() || self.is_non_rotate_save_busy() {
            return Task::none();
        }
        if let Some(task) = self.flush_rotation_before(AfterRotateFlush::SaveAsDialog) {
            return task;
        }
        let apply_task = if self.has_pending_tool_changes() {
            self.apply_active_edit_tool()
        } else {
            Task::none()
        };
        if self.current_committed_rgba().is_none() {
            return apply_task;
        }
        self.edit.save_dialog_generation = Some(self.media_generation);
        let start_dir = self
            .active_path
            .as_deref()
            .and_then(Path::parent)
            .or_else(|| self.catalog.dir())
            .map(Path::to_path_buf);
        let suggested = suggest_save_as_filename(self.active_path.as_deref());
        let dialog_task = Task::perform(
            async move {
                let mut dialog = rfd::AsyncFileDialog::new()
                    .set_file_name(suggested)
                    .add_filter("PNG", &["png"])
                    .add_filter("JPEG", &["jpg", "jpeg"])
                    .add_filter("WebP", &["webp"])
                    .add_filter("AVIF", &["avif"])
                    .add_filter("BMP", &["bmp"])
                    .add_filter("TIFF", &["tif", "tiff"])
                    .add_filter("QOI", &["qoi"]);
                if let Some(dir) = start_dir {
                    dialog = dialog.set_directory(dir);
                }
                dialog
                    .save_file()
                    .await
                    .map(|handle| handle.path().to_path_buf())
            },
            Message::SaveAsDialogPicked,
        );
        Task::batch([apply_task, dialog_task])
    }

    pub(crate) fn handle_save_as_picked(&mut self, picked: Option<PathBuf>) -> Task<Message> {
        let expected_gen = self.edit.save_dialog_generation.take();
        let Some(mut target) = picked else {
            self.edit.after_save_action = None;
            self.edit.pending_reopen_mode = None;
            return Task::none();
        };
        if expected_gen != Some(self.media_generation) || self.is_saving() {
            self.edit.after_save_action = None;
            self.edit.pending_reopen_mode = None;
            return Task::none();
        }
        if SaveFormat::from_path(&target).is_none() && target.extension().is_none() {
            target.set_extension("png");
        }
        let Some(frame) = self.current_committed_rgba() else {
            return Task::none();
        };
        let in_place = self
            .active_path
            .as_deref()
            .is_some_and(|cur| normalize_file_state_key(cur) == normalize_file_state_key(&target));
        self.spawn_save_task(
            frame,
            target,
            SaveTaskMode {
                in_place,
                auto_persist: false,
                record_disk_undo: in_place,
                backup_to_trash: true,
                tiff_rotate_turns: None,
            },
            None,
        )
    }

    fn restore_failed_disk_undo(&mut self, fallback: Option<(PathBuf, UndoSnapshot)>) {
        if let Some((path, snapshot)) = fallback {
            self.compress.push_disk_undo(DiskReplaceUndo {
                active_path: path.clone(),
                original_path: path,
                snapshot,
                replaced_in_place: true,
            });
        }
    }

    fn finish_current_gen_save_ok(&mut self, done: SaveOkFinish) -> Task<Message> {
        let tiff_reindex_failed = done
            .tiff_update
            .is_some_and(|update| !self.apply_tiff_page_edit_update(update));
        let has_pending_action = self.edit.after_save_action.is_some();
        let marks_clean = should_mark_saved_after_save(
            done.in_place,
            self.can_overwrite_in_place(),
            has_pending_action,
        );
        let marked = if marks_clean {
            self.edit.history.mark_saved_at(done.saved_revision)
        } else {
            false
        };
        if let Some(pending) = self.edit.after_save_action.take() {
            if marked || !self.has_unsaved_edits() {
                let leaves_file = matches!(
                    pending,
                    PendingUnsavedAction::OpenTarget { .. }
                        | PendingUnsavedAction::SelectCatalog { .. }
                        | PendingUnsavedAction::PasteClipboard
                        | PendingUnsavedAction::CloseWindow
                );
                if tiff_reindex_failed && !leaves_file {
                    let fallback_page = match pending {
                        PendingUnsavedAction::SelectPage(page) => page,
                        _ => self.current_page,
                    };
                    return self
                        .begin_load_file(done.outcome.path, TargetPage::Exact(fallback_page));
                }
                return self.execute_pending_unsaved(pending);
            }
            self.edit.pending_unsaved = Some(pending);
            if tiff_reindex_failed {
                return self
                    .begin_load_file(done.outcome.path, TargetPage::Exact(self.current_page));
            }
            return Task::none();
        }
        if !done.auto_persist {
            let name = done
                .outcome
                .path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned());
            self.show_toast(ToastTone::Success, t!("edit.saved"), name);
        }
        if tiff_reindex_failed {
            return self.begin_load_file(done.outcome.path, TargetPage::Exact(self.current_page));
        }
        if done.in_place {
            let props_path = done.outcome.path;
            let generation = done.generation;
            return Task::perform(
                async move { read_properties(&props_path).ok() },
                move |props| Message::PropertiesLoaded { generation, props },
            );
        }
        Task::none()
    }

    pub(crate) fn handle_save_completed(&mut self, result: EditSaveResult) -> Task<Message> {
        if self
            .edit
            .active_save
            .is_some_and(|active| active.id == result.save_id)
        {
            self.edit.active_save = None;
            self.edit.save_progress = None;
        }
        match result.outcome {
            Ok(outcome) => {
                self.preloader.invalidate_path(&outcome.path);
                if result.in_place {
                    self.edit.last_self_saved = Some((outcome.path.clone(), Instant::now()));
                    if let Some(snapshot) = result.undo_snapshot {
                        self.compress.push_disk_undo(DiskReplaceUndo {
                            active_path: outcome.path.clone(),
                            original_path: outcome.path.clone(),
                            snapshot,
                            replaced_in_place: true,
                        });
                    }
                }
                if let Some(thumb) = result.thumb {
                    self.file_thumbs.insert(
                        outcome.path.clone(),
                        ImageHandle::from_rgba(thumb.width, thumb.height, thumb.into_pixels_vec()),
                    );
                }
                if result.generation == self.media_generation {
                    return self.finish_current_gen_save_ok(SaveOkFinish {
                        outcome,
                        saved_revision: result.saved_revision,
                        in_place: result.in_place,
                        auto_persist: result.auto_persist,
                        generation: result.generation,
                        tiff_update: result.tiff_update,
                    });
                }
                Task::none()
            }
            Err(SaveError::Cancelled) => {
                self.restore_failed_disk_undo(result.restore_fallback);
                if result.generation == self.media_generation {
                    self.edit.after_save_action = None;
                    self.edit.pending_reopen_mode = None;
                }
                Task::none()
            }
            Err(err) => {
                self.restore_failed_disk_undo(result.restore_fallback);
                if result.generation == self.media_generation {
                    self.edit.after_save_action = None;
                    self.edit.pending_reopen_mode = None;
                }
                self.show_toast(
                    ToastTone::Danger,
                    t!("edit.save_failed"),
                    Some(err.to_string()),
                );
                Task::none()
            }
        }
    }

    pub(crate) fn request_close_window(&mut self) -> Task<Message> {
        if let Some(task) = self.flush_rotation_before(AfterRotateFlush::CloseWindow) {
            return task;
        }
        let compress_committing = self.compress.panel.as_ref().is_some_and(|p| p.committing);
        if self.edit.active_save.is_some_and(|active| active.in_place) || compress_committing {
            self.edit.after_save_action = Some(PendingUnsavedAction::CloseWindow);
            return Task::none();
        }
        if self.edit.save_dialog_generation.is_some()
            || self.compress.is_busy()
            || self.delete_page.active
        {
            return Task::none();
        }
        if self.has_uncommitted_changes() {
            self.edit.pending_unsaved = Some(PendingUnsavedAction::CloseWindow);
            return Task::none();
        }
        self.shutdown_and_exit()
    }

    pub(crate) fn confirm_unsaved_save(&mut self) -> Task<Message> {
        let Some(action) = self.edit.pending_unsaved.take() else {
            return Task::none();
        };
        let keep_mode = matches!(
            action,
            PendingUnsavedAction::OpenTarget { .. }
                | PendingUnsavedAction::SelectCatalog { .. }
                | PendingUnsavedAction::SelectPage(_)
                | PendingUnsavedAction::PasteClipboard
        ) && self.config.ui_layout.keep_edit_mode_on_file_switch;
        if keep_mode {
            self.edit.pending_reopen_mode = self.active_edit_mode_kind();
        }
        self.edit.after_save_action = Some(action);
        if self.is_save_busy() {
            return Task::none();
        }
        let commit_via_compress = self.has_pending_compress_changes()
            || self
                .compress
                .panel
                .as_ref()
                .is_some_and(|p| p.session.from_edit_flow());
        if commit_via_compress {
            return self.commit_compress_panel();
        }
        self.handle_save_overwrite()
    }

    pub(crate) fn confirm_unsaved_discard(&mut self) -> Task<Message> {
        let Some(action) = self.edit.pending_unsaved.take() else {
            return Task::none();
        };
        self.edit.after_save_action = None;
        if matches!(action, PendingUnsavedAction::ExitEditMode) {
            return self.force_exit_edit_mode(true);
        }
        if matches!(
            action,
            PendingUnsavedAction::ApplyEditOp(_)
                | PendingUnsavedAction::OpenCropHorizon
                | PendingUnsavedAction::OpenCompress { .. }
        ) {
            let was_preview_dirty = self.is_horizon_preview_dirty();
            self.edit.active_tool = None;
            self.compress.close_panel();
            self.maybe_restore_sidebar_after_edit();
            self.fitter
                .set_allow_upscale_on_fit(self.image_fit_allows_upscale());
            let restore_task = if was_preview_dirty {
                self.render_history_and_commit()
                    .map_or_else(Task::none, |(_, task)| task)
            } else {
                Task::none()
            };
            return Task::batch([restore_task, self.execute_pending_unsaved(action)]);
        }
        let preserve = (!matches!(action, PendingUnsavedAction::CloseWindow)
            && self.config.ui_layout.keep_edit_mode_on_file_switch)
            .then(|| self.active_edit_mode_kind())
            .flatten();
        self.edit.history.clear();
        self.edit.active_tool = None;
        self.compress.close_panel();
        self.edit.pending_reopen_mode = preserve;
        if preserve.is_none() {
            self.maybe_restore_sidebar_after_edit();
        }
        self.execute_pending_unsaved(action)
    }

    pub(crate) fn cancel_unsaved_prompt(&mut self) {
        self.edit.pending_unsaved = None;
        self.edit.after_save_action = None;
        self.edit.pending_reopen_mode = None;
        self.sync_page_input();
    }

    pub(crate) fn execute_pending_unsaved(
        &mut self,
        action: PendingUnsavedAction,
    ) -> Task<Message> {
        match action {
            PendingUnsavedAction::OpenTarget {
                path,
                rescan_folder,
            } => self.open_target_path(path, rescan_folder),
            PendingUnsavedAction::SelectCatalog { index, target_page } => {
                self.open_catalog_entry_at(index, target_page)
            }
            PendingUnsavedAction::SelectPage(page) => self.select_page(page),
            PendingUnsavedAction::PasteClipboard => self.paste_clipboard_image(),
            PendingUnsavedAction::ApplyEditOp(op) => self.apply_edit_op(op),
            PendingUnsavedAction::OpenCropHorizon => self.open_crop_horizon_tool(),
            PendingUnsavedAction::OpenCompress {
                from_edit_flow,
                reopen,
            } => self.open_compress_panel_internal(from_edit_flow, reopen),
            PendingUnsavedAction::ExitEditMode => self.force_exit_edit_mode(false),
            PendingUnsavedAction::CloseWindow => self.shutdown_and_exit(),
        }
    }
}

#[cfg(test)]
mod tests {
    use kadrj_viewer::{HorizonSession, RgbaFrame};

    use super::{
        ActiveEditModeKind, HORIZON_PREVIEW_MAX_PIXELS, HORIZON_PREVIEW_MAX_SIDE,
        ResolvedReopenAction, SwitchMediaTarget, bounded_horizon_preview_input,
        filter_edit_mode_for_file_switch, make_horizon_proxy, resolve_reopen_action,
        sanitize_numeric_input, should_mark_saved_after_save,
    };

    #[test]
    fn save_as_copy_of_overwritable_file_keeps_original_dirty() {
        assert!(should_mark_saved_after_save(true, true, false));
        assert!(!should_mark_saved_after_save(false, true, false));
        assert!(should_mark_saved_after_save(false, false, false));
        assert!(should_mark_saved_after_save(false, true, true));
    }

    #[test]
    fn horizon_proxy_bounds_narrow_panoramas_and_expanded_45deg_output() {
        let panorama = RgbaFrame::new(10_000, 200, vec![0u8; 10_000 * 200 * 4]).unwrap();
        let pano_proxy = make_horizon_proxy(&panorama);
        assert!(pano_proxy.width <= HORIZON_PREVIEW_MAX_SIDE);
        assert!(
            u64::from(pano_proxy.width) * u64::from(pano_proxy.height)
                <= HORIZON_PREVIEW_MAX_PIXELS
        );

        let mut session = HorizonSession::new();
        session.set_degrees(45.0);
        session.set_auto_crop(false);
        let pano_in = bounded_horizon_preview_input(&pano_proxy, session);
        let (pw, ph) = session.output_dimensions((pano_in.width, pano_in.height));
        assert!(u64::from(pw) * u64::from(ph) <= HORIZON_PREVIEW_MAX_PIXELS);

        let square = RgbaFrame::new(2000, 2000, vec![0u8; 2000 * 2000 * 4]).unwrap();
        let sq_proxy = make_horizon_proxy(&square);
        let sq_in = bounded_horizon_preview_input(&sq_proxy, session);
        let (sw, sh) = session.output_dimensions((sq_in.width, sq_in.height));
        assert!(u64::from(sw) * u64::from(sh) <= HORIZON_PREVIEW_MAX_PIXELS);

        let tiny = RgbaFrame::new(1, 1, vec![255, 0, 0, 255]).unwrap();
        let tiny_proxy = make_horizon_proxy(&tiny);
        assert_eq!((tiny_proxy.width, tiny_proxy.height), (1, 1));
    }

    #[test]
    fn sanitize_numeric_input_strips_garbage_and_extra_separators() {
        assert_eq!(sanitize_numeric_input("120abc", false, 6), "120");
        assert_eq!(sanitize_numeric_input("100.5", false, 6), "1005");
        assert_eq!(sanitize_numeric_input("12,5.3", true, 8), "12,53");
        assert_eq!(sanitize_numeric_input("inf", true, 8), "");
        assert_eq!(sanitize_numeric_input("-45.2", true, 8), "45.2");
        assert_eq!(sanitize_numeric_input("123456789", false, 6), "123456");
    }

    #[test]
    fn media_switch_mode_transitions_match_compatibility_matrix() {
        assert_eq!(
            filter_edit_mode_for_file_switch(Some(ActiveEditModeKind::CropHorizon), true),
            None
        );
        assert_eq!(
            filter_edit_mode_for_file_switch(Some(ActiveEditModeKind::CropHorizon), false),
            Some(ActiveEditModeKind::CropHorizon)
        );
        assert_eq!(
            filter_edit_mode_for_file_switch(Some(ActiveEditModeKind::Compress(None)), true),
            Some(ActiveEditModeKind::Compress(None))
        );
        assert_eq!(
            resolve_reopen_action(
                Some(ActiveEditModeKind::Compress(None)),
                SwitchMediaTarget::Pdf
            ),
            ResolvedReopenAction::CompressPdf
        );
        assert_eq!(
            resolve_reopen_action(
                Some(ActiveEditModeKind::Compress(None)),
                SwitchMediaTarget::SingleImage
            ),
            ResolvedReopenAction::CompressImageOrTiff(None)
        );
        assert_eq!(
            resolve_reopen_action(Some(ActiveEditModeKind::DocExport), SwitchMediaTarget::Pdf),
            ResolvedReopenAction::ExportPdfImages
        );
        assert_eq!(
            resolve_reopen_action(
                Some(ActiveEditModeKind::DocExport),
                SwitchMediaTarget::MultiPageTiff
            ),
            ResolvedReopenAction::ExportTiffImages
        );
        assert_eq!(
            resolve_reopen_action(
                Some(ActiveEditModeKind::DocExport),
                SwitchMediaTarget::SingleImage
            ),
            ResolvedReopenAction::CompressImageOrTiff(None)
        );
    }
}
