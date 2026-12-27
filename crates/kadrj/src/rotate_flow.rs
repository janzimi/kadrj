//! Non-blocking debounced `±90°`/`180°` rotation controller for `KadrjApp`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use iced::Task;
use iced::widget::image::Handle as ImageHandle;
use kadrj_resizer::fs_ops::save_bytes_atomic;
use kadrj_ui::ToastTone;
use kadrj_viewer::{
    DecodedMedia, EditOp, FolderWatcher, OverwriteOp, RgbaFrame, RotateCompleteOutcome,
    RotateFailOutcome, RotateQueue, RotateSaveJob, SaveAsReason, SaveError, SaveFormat,
    SaveImageOptions, SaveOutcome, SavePolicy, TargetPage, apply_edit_ops_rgba,
    edit_op_from_quarter_turns, quarter_turns_from_op, read_properties,
    save_rgba_frame_with_progress, with_file_save_lock,
};
use rust_i18n::t;

use crate::app::{KadrjApp, Message, PendingImageZoom};
use crate::compress_flow::{CompressReopenSpec, DiskReplaceUndo, snapshot_original_for_undo};
use crate::edit_flow::{PendingUnsavedAction, edit_op_osd};
use crate::progress::{ActiveProgress, ProgressKind};
use crate::thumb_worker::{MAX_FILE_THUMB_SIDE, downscale_rgba};

#[derive(Debug, Clone)]
pub(crate) enum AfterRotateFlush {
    OpenTarget {
        path: PathBuf,
        rescan_folder: bool,
    },
    SelectCatalog {
        index: usize,
        target_page: TargetPage,
    },
    SelectPage(usize),
    OpenCropHorizon,
    OpenCompress {
        from_edit_flow: bool,
        reopen: Option<CompressReopenSpec>,
    },
    OpenTiffExport,
    ApplyEditOp(EditOp),
    NotifySaved,
    SaveAsDialog,
    DeleteToTrash,
    PasteClipboard,
    CloseWindow,
}

#[derive(Debug, Default)]
pub(crate) struct RotateState {
    queue: RotateQueue,
    pub(crate) save_progress: Option<ActiveProgress>,
    batch_disk_undo: Option<DiskReplaceUndo>,
    after_flush: Option<AfterRotateFlush>,
}

impl RotateState {
    pub(crate) const fn is_idle(&self) -> bool {
        self.queue.is_idle()
    }

    pub(crate) const fn is_pending(&self) -> bool {
        self.queue.is_pending()
    }

    pub(crate) const fn is_saving(&self) -> bool {
        self.queue.is_saving()
    }

    pub(crate) const fn has_pending_work(&self) -> bool {
        !self.queue.is_idle()
    }

    pub(crate) fn reset(&mut self) {
        if let Some(prog) = self.save_progress.take() {
            prog.cancel();
        }
        self.queue.reset();
        self.batch_disk_undo = None;
        self.after_flush = None;
    }
}

#[derive(Debug, Clone)]
pub struct RotateSaveResult {
    pub save_id: u64,
    pub generation: u64,
    pub outcome: Result<SaveOutcome, SaveError>,
    pub thumb: Option<RgbaFrame>,
    pub undo_original_bytes: Option<Vec<u8>>,
}

const fn rotate_blocked_reason_key(reason: SaveAsReason) -> &'static str {
    match reason {
        SaveAsReason::VectorSvg => "edit.rotate_blocked_svg",
        SaveAsReason::CameraRaw => "edit.rotate_blocked_raw",
        SaveAsReason::Animated => "edit.rotate_blocked_animated",
        SaveAsReason::MultiPageContainer => "edit.protect_multipage",
        SaveAsReason::ExtensionMismatch => "edit.protect_mismatch",
        SaveAsReason::Document | SaveAsReason::UnsupportedFormat => "edit.protect_format",
    }
}

pub(crate) fn write_restored_bytes_with_progress(
    bytes: &[u8],
    target: &Path,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u8),
) -> Result<SaveOutcome, SaveError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(SaveError::Cancelled);
    }
    on_progress(25);
    let format = SaveFormat::from_path(target).ok_or_else(|| {
        SaveError::UnsupportedFormat(target.extension().map_or_else(
            || "(none)".to_string(),
            |ext| ext.to_string_lossy().into_owned(),
        ))
    })?;
    with_file_save_lock(target, || {
        if cancel.load(Ordering::Relaxed) {
            return Err(SaveError::Cancelled);
        }
        save_bytes_atomic(bytes, target).map_err(|err| SaveError::IoFailed(err.to_string()))?;
        on_progress(100);
        Ok(SaveOutcome {
            path: target.to_path_buf(),
            format,
            bytes_written: bytes.len() as u64,
            backed_up_original: false,
        })
    })
}

impl KadrjApp {
    fn render_frame_with_rotate_turns(&mut self, turns: u8) -> Option<Task<Message>> {
        let base = self.current_base_rgba()?;
        let mut ops = self.edit.history.active_ops();
        if let Some(rot_op) = edit_op_from_quarter_turns(turns) {
            ops.push(rot_op);
        }
        let displayed = apply_edit_ops_rgba(&base, &ops);
        self.svg_state.clear();
        let is_svg = self
            .active_media
            .as_deref()
            .is_some_and(|media| matches!(media, DecodedMedia::VectorSvg(_)));
        let rerender_svg = is_svg && ops.is_empty();
        Some(self.schedule_frame_commit(
            base,
            displayed,
            PendingImageZoom::KeepIfSameDims,
            false,
            rerender_svg,
        ))
    }

    pub(crate) fn handle_quarter_rotation(&mut self, op: EditOp) -> Task<Message> {
        if self.is_non_rotate_save_busy() || self.current_base_rgba().is_none() {
            return Task::none();
        }
        let policy = self.active_overwrite_policy_for(OverwriteOp::RotationOnly);
        if let Some(SavePolicy::Blocked(reason)) = policy {
            self.show_toast(ToastTone::Info, t!(rotate_blocked_reason_key(reason)), None);
            return Task::none();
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

        let can_auto_persist = !self.edit.history.is_dirty()
            && self.active_path.is_some()
            && matches!(policy, Some(SavePolicy::Overwrite(_)));
        if !can_auto_persist {
            self.edit.history.push(op, false);
            let Some((_, commit_task)) = self.render_history_and_commit() else {
                return Task::none();
            };
            self.show_osd(edit_op_osd(op));
            return commit_task;
        }
        let Some(delta) = quarter_turns_from_op(op) else {
            return Task::none();
        };
        let displayed_turns = self.rotate.queue.enqueue(delta, Instant::now());
        self.show_osd(edit_op_osd(op));
        self.render_frame_with_rotate_turns(displayed_turns)
            .unwrap_or_else(Task::none)
    }

    pub(crate) fn cancel_pending_rotation(&mut self) -> Option<Task<Message>> {
        if !self.rotate.queue.cancel_pending() {
            return None;
        }
        self.show_osd(t!("edit.undone"));
        Some(
            self.render_history_and_commit()
                .map_or_else(Task::none, |(_, task)| task),
        )
    }

    pub(crate) fn flush_rotation_before(
        &mut self,
        action: AfterRotateFlush,
    ) -> Option<Task<Message>> {
        if self.rotate.is_idle() {
            return None;
        }
        self.rotate.after_flush = Some(action);
        if self.rotate.is_saving() {
            return Some(Task::none());
        }
        if let Some(job) = self.rotate.queue.flush_now() {
            return Some(self.spawn_rotate_save(job));
        }
        self.rotate.after_flush = None;
        None
    }

    fn execute_after_rotate_flush(
        &mut self,
        action: AfterRotateFlush,
        saved_path: &Path,
    ) -> Task<Message> {
        match action {
            AfterRotateFlush::OpenTarget {
                path,
                rescan_folder,
            } => self.open_target_path(path, rescan_folder),
            AfterRotateFlush::SelectCatalog { index, target_page } => {
                self.open_catalog_entry_at(index, target_page)
            }
            AfterRotateFlush::SelectPage(page) => self.select_page(page),
            AfterRotateFlush::OpenCropHorizon => self.open_crop_horizon_tool(),
            AfterRotateFlush::OpenCompress {
                from_edit_flow,
                reopen,
            } => self.open_compress_panel_internal(from_edit_flow, reopen),
            AfterRotateFlush::OpenTiffExport => self.open_tiff_export_panel(),
            AfterRotateFlush::ApplyEditOp(op) => self.apply_edit_op(op),
            AfterRotateFlush::NotifySaved => {
                let name = saved_path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned());
                self.show_toast(ToastTone::Success, t!("edit.saved"), name);
                Task::none()
            }
            AfterRotateFlush::SaveAsDialog => self.handle_save_as_dialog(),
            AfterRotateFlush::DeleteToTrash => self.delete_active_to_trash(),
            AfterRotateFlush::PasteClipboard => self.paste_clipboard_image(),
            AfterRotateFlush::CloseWindow => self.shutdown_and_exit(),
        }
    }

    pub(crate) fn poll_rotate_debounce(&mut self, now: Instant) -> Option<Task<Message>> {
        let job = self.rotate.queue.poll_due(now)?;
        Some(self.spawn_rotate_save(job))
    }

    pub(crate) fn spawn_rotate_save(&mut self, job: RotateSaveJob) -> Task<Message> {
        let (Some(target), Some(base)) = (self.active_path.clone(), self.current_base_rgba())
        else {
            self.rotate.reset();
            return Task::none();
        };
        let mut ops = self.edit.history.active_ops();
        if let Some(rot_op) = edit_op_from_quarter_turns(job.target_turns) {
            ops.push(rot_op);
        }
        let frame = apply_edit_ops_rgba(&base, &ops);
        let restore_bytes = if job.target_turns == 0 {
            self.rotate
                .batch_disk_undo
                .as_ref()
                .map(|undo| undo.original_bytes.clone())
        } else {
            None
        };
        let generation = self.media_generation;
        let options = SaveImageOptions {
            backup_original_to_trash: job.backup_and_undo
                && self.config.viewer.backup_original_to_trash,
            quality_override: None,
        };
        let pause_guard = self.watcher.as_ref().map(FolderWatcher::pause);
        self.edit.last_self_saved = Some((target.clone(), Instant::now()));
        let progress = ActiveProgress::start(ProgressKind::Rotating);
        let percent = Arc::clone(&progress.percent);
        let cancel = Arc::clone(&progress.cancel_flag);
        self.rotate.save_progress = Some(progress);
        let save_id = job.save_id;
        let record_undo = job.backup_and_undo;

        Task::perform(
            async move {
                let (undo_original_bytes, outcome) = if cancel.load(Ordering::Relaxed) {
                    (None, Err(SaveError::Cancelled))
                } else if let Some(bytes) = restore_bytes {
                    let res = write_restored_bytes_with_progress(&bytes, &target, &cancel, |pct| {
                        percent.store(pct, Ordering::Relaxed);
                    });
                    (None, res)
                } else {
                    let undo = if record_undo {
                        snapshot_original_for_undo(&target)
                    } else {
                        None
                    };
                    let res =
                        save_rgba_frame_with_progress(&frame, &target, options, &cancel, |pct| {
                            percent.store(pct, Ordering::Relaxed);
                        });
                    (undo, res)
                };
                let thumb = outcome
                    .is_ok()
                    .then(|| downscale_rgba(&frame, MAX_FILE_THUMB_SIDE));
                drop(pause_guard);
                RotateSaveResult {
                    save_id,
                    generation,
                    outcome,
                    thumb,
                    undo_original_bytes,
                }
            },
            Message::RotateSaveCompleted,
        )
    }

    fn record_failed_rotation_in_history(&mut self, fail: RotateFailOutcome) {
        if let Some(saved_op) = edit_op_from_quarter_turns(fail.persisted_turns) {
            self.edit.history.push(saved_op, true);
            self.edit.history.mark_saved();
            if let Some(undo) = self.rotate.batch_disk_undo.take() {
                self.compress.push_disk_undo(undo);
            }
        } else {
            self.rotate.batch_disk_undo = None;
        }
        if let Some(unsaved_op) = edit_op_from_quarter_turns(fail.unsaved_turns) {
            self.edit.history.push(unsaved_op, false);
        }
    }

    fn handle_stale_rotate_save_completed(&mut self, result: RotateSaveResult) {
        if let Ok(outcome) = result.outcome {
            self.preloader.invalidate_path(&outcome.path);
            self.edit.last_self_saved = Some((outcome.path.clone(), Instant::now()));
            if let Some(original_bytes) = result.undo_original_bytes {
                self.compress.push_disk_undo(DiskReplaceUndo {
                    active_path: outcome.path.clone(),
                    original_path: outcome.path.clone(),
                    original_bytes,
                    replaced_in_place: true,
                });
            }
            if let Some(thumb) = result.thumb {
                self.file_thumbs.insert(
                    outcome.path,
                    ImageHandle::from_rgba(thumb.width, thumb.height, thumb.into_pixels_vec()),
                );
            }
        }
    }

    pub(crate) fn handle_rotate_save_completed(
        &mut self,
        result: RotateSaveResult,
    ) -> Task<Message> {
        if result.generation != self.media_generation {
            self.handle_stale_rotate_save_completed(result);
            return Task::none();
        }
        match result.outcome {
            Ok(outcome) => {
                self.preloader.invalidate_path(&outcome.path);
                self.edit.last_self_saved = Some((outcome.path.clone(), Instant::now()));
                if let Some(thumb) = result.thumb {
                    self.file_thumbs.insert(
                        outcome.path.clone(),
                        ImageHandle::from_rgba(thumb.width, thumb.height, thumb.into_pixels_vec()),
                    );
                }
                if let Some(original_bytes) = result.undo_original_bytes
                    && self.rotate.batch_disk_undo.is_none()
                {
                    self.rotate.batch_disk_undo = Some(DiskReplaceUndo {
                        active_path: outcome.path.clone(),
                        original_path: outcome.path.clone(),
                        original_bytes,
                        replaced_in_place: true,
                    });
                }
                match self.rotate.queue.on_save_succeeded(result.save_id) {
                    RotateCompleteOutcome::Ignored => Task::none(),
                    RotateCompleteOutcome::StartNext(next_job) => self.spawn_rotate_save(next_job),
                    RotateCompleteOutcome::Settled { net_turns, .. } => {
                        self.rotate.save_progress = None;
                        if let Some(rot_op) = edit_op_from_quarter_turns(net_turns) {
                            self.edit.history.push(rot_op, true);
                            self.edit.history.mark_saved();
                            if let Some(undo) = self.rotate.batch_disk_undo.take() {
                                self.compress.push_disk_undo(undo);
                            }
                        } else {
                            self.rotate.batch_disk_undo = None;
                        }
                        let after = self.rotate.after_flush.take();
                        let reload_props = !matches!(
                            after,
                            Some(
                                AfterRotateFlush::OpenTarget { .. }
                                    | AfterRotateFlush::SelectCatalog { .. }
                                    | AfterRotateFlush::DeleteToTrash
                                    | AfterRotateFlush::PasteClipboard
                                    | AfterRotateFlush::CloseWindow
                            )
                        );
                        let mut tasks = Vec::new();
                        if reload_props {
                            let props_path = outcome.path.clone();
                            let generation = result.generation;
                            tasks.push(Task::perform(
                                async move { read_properties(&props_path).ok() },
                                move |props| Message::PropertiesLoaded { generation, props },
                            ));
                        }
                        if let Some(action) = after {
                            tasks.push(self.execute_after_rotate_flush(action, &outcome.path));
                        }
                        Task::batch(tasks)
                    }
                }
            }
            Err(err) => {
                let Some(fail) = self.rotate.queue.on_save_failed(result.save_id) else {
                    return Task::none();
                };
                self.rotate.save_progress = None;
                self.rotate.after_flush = None;
                self.record_failed_rotation_in_history(fail);
                if !matches!(err, SaveError::Cancelled) {
                    self.show_toast(
                        ToastTone::Danger,
                        t!("edit.save_failed"),
                        Some(err.to_string()),
                    );
                }
                Task::none()
            }
        }
    }
}
