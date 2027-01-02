//! Image editing controller for `KadrjApp`: undo/redo history, instant persisted
//! rotations when clean, atomic `Ctrl+S` / `Ctrl+Shift+S`, and watcher echo guard.

mod crop_horizon;
mod save_io;

pub(crate) use self::crop_horizon::CropHorizonTool;
pub use self::save_io::{AutoPersistKind, EditSaveResult};

use self::save_io::SaveTaskMode;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use iced::Task;
use kadrj_platform::normalize_file_state_key;
use kadrj_ui::ToastTone;
use kadrj_viewer::{
    DecodedMedia, EditHistory, EditOp, OverwriteOp, RgbaFrame, SavePolicy, TargetPage,
    apply_edit_ops_rgba, overwrite_policy_for, quarter_turns_from_op,
};
use rust_i18n::t;

use crate::app::{KadrjApp, Message, PendingImageZoom};
use crate::compress_flow::CompressReopenSpec;
use crate::progress::ActiveProgress;
use crate::rotate_flow::AfterRotateFlush;

const SELF_SAVE_WATCHER_GRACE: Duration = Duration::from_secs(2);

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ActiveEditModeKind {
    CropHorizon,
    Compress(Option<CompressReopenSpec>),
    DocExport,
    PdfSign,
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
    PdfSign,
}

pub(crate) const fn filter_edit_mode_for_file_switch(
    mode: Option<ActiveEditModeKind>,
    target_is_pdf: bool,
) -> Option<ActiveEditModeKind> {
    match (mode, target_is_pdf) {
        (Some(ActiveEditModeKind::CropHorizon), true)
        | (Some(ActiveEditModeKind::PdfSign), false) => None,
        (Some(ActiveEditModeKind::Compress(_)), true) => Some(ActiveEditModeKind::Compress(None)),
        (other, _) => other,
    }
}

pub(crate) const fn resolve_reopen_action(
    mode: Option<ActiveEditModeKind>,
    target: SwitchMediaTarget,
) -> ResolvedReopenAction {
    match (mode, target) {
        (Some(ActiveEditModeKind::PdfSign), SwitchMediaTarget::Pdf) => {
            ResolvedReopenAction::PdfSign
        }
        (None | Some(ActiveEditModeKind::PdfSign), _)
        | (Some(ActiveEditModeKind::CropHorizon), SwitchMediaTarget::Pdf) => {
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
pub(super) struct ActiveSave {
    pub(super) id: u64,
    pub(super) in_place: bool,
}

#[derive(Debug, Default)]
pub(crate) struct EditState {
    pub(crate) history: EditHistory,
    pub(super) active_save: Option<ActiveSave>,
    pub(crate) save_progress: Option<ActiveProgress>,
    pub(super) next_save_id: u64,
    pub(super) save_dialog_generation: Option<u64>,
    pub(crate) last_self_saved: Option<(PathBuf, Instant)>,
    pub(crate) pending_unsaved: Option<PendingUnsavedAction>,
    pub(crate) after_save_action: Option<PendingUnsavedAction>,
    pub(crate) active_tool: Option<CropHorizonTool>,
    pub(crate) pending_reopen_mode: Option<ActiveEditModeKind>,
    pub(crate) width_text: String,
    pub(crate) height_text: String,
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
        self.pdf_sign.close_panel();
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
            Some(
                ActiveEditModeKind::Compress(_)
                | ActiveEditModeKind::DocExport
                | ActiveEditModeKind::PdfSign,
            )
            | None => {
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
            || self.pdf_sign.is_busy()
            || self.annotate.saving
    }

    pub(crate) fn is_non_rotate_save_busy(&self) -> bool {
        self.edit.active_save.is_some()
            || self.edit.save_dialog_generation.is_some()
            || self.compress.is_busy()
            || self.delete_page.active
            || self.pdf_sign.is_busy()
            || self.annotate.is_busy()
    }

    pub(super) fn is_save_busy(&self) -> bool {
        self.is_non_rotate_save_busy() || self.rotate.is_saving()
    }

    pub(crate) fn is_editing_tool_active(&self) -> bool {
        self.edit.active_tool.is_some()
    }

    pub(crate) fn can_undo_active(&self) -> bool {
        !self.is_save_busy()
            && (self.annotate.session.can_undo()
                || self.rotate.is_pending()
                || self.has_pending_tool_changes()
                || self.has_pending_compress_changes()
                || self.edit.history.can_undo()
                || self.compress.has_disk_undo_for(self.active_path.as_deref()))
    }

    pub(crate) fn can_redo_active(&self) -> bool {
        !self.is_save_busy()
            && (self.annotate.session.can_redo()
                || (self.rotate.is_idle() && self.edit.history.can_redo()))
    }

    pub(crate) fn active_edit_mode_kind(&self) -> Option<ActiveEditModeKind> {
        if self.is_pdf_sign_open() {
            return Some(ActiveEditModeKind::PdfSign);
        }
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
            ResolvedReopenAction::PdfSign => self.open_pdf_sign_panel(),
        }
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
            || self.pdf_sign.committing
            || self.annotate.saving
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

    pub(super) fn active_overwrite_policy(&self) -> Option<SavePolicy> {
        self.active_overwrite_policy_for(OverwriteOp::PixelEdit)
    }

    pub(crate) fn can_overwrite_in_place(&self) -> bool {
        matches!(
            self.active_overwrite_policy(),
            Some(SavePolicy::Overwrite(_))
        )
    }

    fn can_auto_persist_rotation(&self) -> bool {
        matches!(
            self.active_overwrite_policy_for(OverwriteOp::RotationOnly),
            Some(SavePolicy::Overwrite(_))
        )
    }

    pub(crate) fn render_history_and_commit(&mut self) -> Option<(RgbaFrame, Task<Message>)> {
        self.render_history_and_commit_with_zoom(PendingImageZoom::KeepIfSameDims)
    }

    pub(super) fn render_history_and_commit_with_zoom(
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

    pub(crate) fn apply_edit_op(&mut self, op: EditOp) -> Task<Message> {
        if self.is_pdf_active() {
            if op.is_quarter_rotation() {
                return self.handle_pdf_quarter_rotation(op);
            }
            self.show_toast(ToastTone::Info, t!("msg.future_feature"), None);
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
        if self.try_annotate_undo() {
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
            self.edit.history.is_undo_of_auto_persisted(undone) && self.can_auto_persist_rotation();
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
                    auto_persist: AutoPersistKind::Undo,
                    record_disk_undo: false,
                    backup_to_trash: false,
                    rotate_turns: inverse_turns,
                },
                restore_snapshot,
            );
            tasks.push(save_task);
        }
        Task::batch(tasks)
    }

    pub(crate) fn handle_redo(&mut self) -> Task<Message> {
        if self.is_save_busy() {
            return Task::none();
        }
        if self.try_annotate_redo() {
            return Task::none();
        }
        if !self.rotate.is_idle() {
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
            self.edit.history.is_redo_of_auto_persisted(redone) && self.can_auto_persist_rotation();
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
                    auto_persist: AutoPersistKind::Redo,
                    record_disk_undo: true,
                    backup_to_trash: true,
                    rotate_turns: redo_turns,
                },
                None,
            );
            tasks.push(save_task);
        }
        Task::batch(tasks)
    }

    pub(crate) fn request_close_window(&mut self) -> Task<Message> {
        if let Some(task) = self.flush_rotation_before(AfterRotateFlush::CloseWindow) {
            return task;
        }
        let compress_committing = self.compress.panel.as_ref().is_some_and(|p| p.committing);
        if self.edit.active_save.is_some_and(|active| active.in_place)
            || compress_committing
            || self.annotate.saving
        {
            self.edit.after_save_action = Some(PendingUnsavedAction::CloseWindow);
            return Task::none();
        }
        if self.edit.save_dialog_generation.is_some()
            || self.compress.is_busy()
            || self.delete_page.active
            || self.pdf_sign.is_busy()
            || self.annotate.is_busy()
        {
            return Task::none();
        }
        if let Some(task) = self.intercept_unsaved_annotations(PendingUnsavedAction::CloseWindow) {
            return task;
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
    use super::{
        ActiveEditModeKind, ResolvedReopenAction, SwitchMediaTarget,
        filter_edit_mode_for_file_switch, resolve_reopen_action, sanitize_numeric_input,
    };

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
        assert_eq!(
            filter_edit_mode_for_file_switch(Some(ActiveEditModeKind::PdfSign), false),
            None
        );
        assert_eq!(
            resolve_reopen_action(Some(ActiveEditModeKind::PdfSign), SwitchMediaTarget::Pdf),
            ResolvedReopenAction::PdfSign
        );
    }
}
