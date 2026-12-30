//! Non-blocking debounced `±90°`/`180°` rotation controller for `KadrjApp`.

mod pdf;

use self::pdf::PdfRotatePreview;
pub use self::pdf::PdfRotateSaveResult;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::Instant;

use iced::Task;
use iced::widget::image::Handle as ImageHandle;
use kadrj_platform::NotificationCategory;
use kadrj_ui::ToastTone;
use kadrj_viewer::{
    DecodedMedia, EditOp, FolderWatcher, LazyTiffDocument, OverwriteOp, RgbaFrame,
    RotateCompleteOutcome, RotateFailOutcome, RotateQueue, RotateSaveJob, SaveAsReason, SaveError,
    SaveFormat, SaveImageOptions, SaveOutcome, SavePolicy, TargetPage, TiffPageSaveOutcome,
    WatchPauseGuard, apply_edit_ops_rgba, edit_op_from_quarter_turns, quarter_turns_from_op,
    read_properties, rotate_heif_with_progress, rotate_tiff_page_with_progress,
    save_rgba_frame_with_progress,
};
use rust_i18n::t;

use crate::app::{KadrjApp, Message, PendingImageZoom, TiffEditUpdate, reindex_tiff_after_edit_bg};
use crate::compress_flow::CompressReopenSpec;
use crate::edit_flow::{PendingUnsavedAction, edit_op_osd};
use crate::notifications::ToastNotice;
use crate::progress::{ActiveProgress, ProgressKind};
use crate::thumb_worker::{MAX_FILE_THUMB_SIDE, downscale_rgba};
use crate::undo_snapshot::{
    DiskReplaceUndo, UndoSnapshot, restore_snapshot_to_path_with_progress,
    snapshot_original_for_undo_cancellable,
};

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
    DeleteTiffPage {
        page_index: usize,
    },
    PasteClipboard,
    CloseWindow,
}

#[derive(Debug, Default)]
pub(crate) struct RotateState {
    queue: RotateQueue,
    pub(crate) save_progress: Option<ActiveProgress>,
    batch_disk_undo: Option<DiskReplaceUndo>,
    after_flush: Option<AfterRotateFlush>,
    pub(crate) pdf_preview: Option<PdfRotatePreview>,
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
        self.pdf_preview = None;
    }
}

#[derive(Debug, Clone)]
pub struct RotateSaveResult {
    pub save_id: u64,
    pub generation: u64,
    pub outcome: Result<SaveOutcome, SaveError>,
    pub thumb: Option<RgbaFrame>,
    pub undo_snapshot: Option<UndoSnapshot>,
    pub tiff_update: Option<TiffEditUpdate>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RotateWriteKind {
    Standard,
    Tiff,
    IsoBmff,
}

struct RotateBgJob {
    save_id: u64,
    generation: u64,
    target: PathBuf,
    page_index: usize,
    delta_turns: u8,
    write_kind: RotateWriteKind,
    tiff_doc: Option<LazyTiffDocument>,
    frame: RgbaFrame,
    restore_snapshot: Option<UndoSnapshot>,
    options: SaveImageOptions,
    record_undo: bool,
    pause_guard: Option<WatchPauseGuard>,
    percent: Arc<AtomicU8>,
    cancel: Arc<AtomicBool>,
}

fn execute_rotate_save_bg(bg: RotateBgJob) -> RotateSaveResult {
    let (undo_snapshot, outcome) = if bg.cancel.load(Ordering::Relaxed) {
        (None, Err(SaveError::Cancelled))
    } else if let Some(snapshot) = bg.restore_snapshot {
        let res = write_restored_snapshot_with_progress(&snapshot, &bg.target, &bg.cancel, |pct| {
            bg.percent.store(pct, Ordering::Relaxed);
        });
        (None, res)
    } else {
        let undo = if bg.record_undo {
            snapshot_original_for_undo_cancellable(&bg.target, &bg.cancel)
        } else {
            None
        };
        if bg.cancel.load(Ordering::Relaxed) {
            (None, Err(SaveError::Cancelled))
        } else {
            match bg.write_kind {
                RotateWriteKind::Tiff => {
                    let res = rotate_tiff_page_with_progress(
                        &bg.target,
                        bg.page_index,
                        bg.delta_turns,
                        bg.options.backup_original_to_trash,
                        &bg.cancel,
                        |pct| bg.percent.store(pct, Ordering::Relaxed),
                    )
                    .map(TiffPageSaveOutcome::into_save_outcome);
                    (undo, res)
                }
                RotateWriteKind::IsoBmff => {
                    let res = rotate_heif_with_progress(
                        &bg.target,
                        bg.delta_turns,
                        bg.options.backup_original_to_trash,
                        &bg.cancel,
                        |pct| bg.percent.store(pct, Ordering::Relaxed),
                    );
                    (undo, res)
                }
                RotateWriteKind::Standard => {
                    let res = save_rgba_frame_with_progress(
                        &bg.frame,
                        &bg.target,
                        bg.options,
                        &bg.cancel,
                        |pct| bg.percent.store(pct, Ordering::Relaxed),
                    );
                    (undo, res)
                }
            }
        }
    };
    let tiff_update = if outcome.is_ok() {
        reindex_tiff_after_edit_bg(bg.tiff_doc, bg.page_index, &bg.frame)
    } else {
        None
    };
    let thumb = (outcome.is_ok() && bg.page_index == 0)
        .then(|| downscale_rgba(&bg.frame, MAX_FILE_THUMB_SIDE));
    drop(bg.pause_guard);
    RotateSaveResult {
        save_id: bg.save_id,
        generation: bg.generation,
        outcome,
        thumb,
        undo_snapshot,
        tiff_update,
    }
}

const fn rotate_blocked_reason_key(reason: SaveAsReason) -> &'static str {
    match reason {
        SaveAsReason::VectorSvg => "edit.rotate_blocked_svg",
        SaveAsReason::CameraRaw => "edit.rotate_blocked_raw",
        SaveAsReason::Animated => "edit.rotate_blocked_animated",
        SaveAsReason::MultiPageContainer => "edit.protect_multipage",
        SaveAsReason::ExtensionMismatch => "edit.protect_mismatch",
        SaveAsReason::HeifLivePhoto => "edit.protect_heif_live",
        SaveAsReason::HeifCleanAperture => "edit.protect_heif_clap",
        SaveAsReason::HeifExternalRef => "edit.protect_heif_dref",
        SaveAsReason::HeifEncoderUnavailable => "edit.protect_heif_no_encoder",
        SaveAsReason::Document | SaveAsReason::UnsupportedFormat => "edit.protect_format",
    }
}

pub(crate) fn write_restored_snapshot_with_progress(
    snapshot: &UndoSnapshot,
    target: &Path,
    cancel: &AtomicBool,
    on_progress: impl FnMut(u8),
) -> Result<SaveOutcome, SaveError> {
    let format = SaveFormat::from_path(target).ok_or_else(|| {
        SaveError::UnsupportedFormat(target.extension().map_or_else(
            || "(none)".to_string(),
            |ext| ext.to_string_lossy().into_owned(),
        ))
    })?;
    let bytes_written =
        restore_snapshot_to_path_with_progress(snapshot, target, cancel, on_progress)?;
    Ok(SaveOutcome {
        path: target.to_path_buf(),
        format,
        bytes_written,
        backed_up_original: false,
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
            self.notify_toast(ToastNotice::new(
                NotificationCategory::Editing,
                ToastTone::Info,
                t!(rotate_blocked_reason_key(reason)),
            ));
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

        let was_dirty = self.edit.history.is_dirty();
        let can_auto_persist = !was_dirty
            && self.active_path.is_some()
            && matches!(policy, Some(SavePolicy::Overwrite(_)));
        if !can_auto_persist {
            self.edit.history.push(op, false);
            let Some((_, commit_task)) = self.render_history_and_commit() else {
                return Task::none();
            };
            self.show_osd(edit_op_osd(op));
            if !was_dirty && let Some(SavePolicy::RequireSaveAs(reason)) = policy {
                self.notify_toast(ToastNotice::new(
                    NotificationCategory::Editing,
                    ToastTone::Info,
                    t!(rotate_blocked_reason_key(reason)),
                ));
            }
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
        if self.rotate.pdf_preview.is_some() {
            let task = self.apply_pdf_rotate_preview(0);
            self.rotate.pdf_preview = None;
            return Some(task);
        }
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
                self.notify_toast(
                    ToastNotice::new(
                        NotificationCategory::Editing,
                        ToastTone::Success,
                        t!("edit.saved"),
                    )
                    .with_body_opt(name)
                    .background(),
                );
                Task::none()
            }
            AfterRotateFlush::SaveAsDialog => self.handle_save_as_dialog(),
            AfterRotateFlush::DeleteToTrash => self.delete_active_to_trash(),
            AfterRotateFlush::DeleteTiffPage { page_index } => {
                self.start_delete_tiff_page(page_index)
            }
            AfterRotateFlush::PasteClipboard => self.paste_clipboard_image(),
            AfterRotateFlush::CloseWindow => self.shutdown_and_exit(),
        }
    }

    pub(crate) fn poll_rotate_debounce(&mut self, now: Instant) -> Option<Task<Message>> {
        let job = self.rotate.queue.poll_due(now)?;
        Some(self.spawn_rotate_save(job))
    }

    pub(crate) fn spawn_rotate_save(&mut self, job: RotateSaveJob) -> Task<Message> {
        if self.is_pdf_active() {
            return self.spawn_pdf_rotate_save(job);
        }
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
        let restore_snapshot = if job.target_turns == 0 {
            self.rotate
                .batch_disk_undo
                .as_ref()
                .map(|undo| undo.snapshot.clone())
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
        let progress_kind = if restore_snapshot.is_some() {
            ProgressKind::Restoring
        } else {
            ProgressKind::Rotating
        };
        let progress = ActiveProgress::start(progress_kind);
        let percent = Arc::clone(&progress.percent);
        let cancel = Arc::clone(&progress.cancel_flag);
        let write_kind = match self.active_overwrite_policy_for(OverwriteOp::RotationOnly) {
            Some(SavePolicy::Overwrite(SaveFormat::Tiff)) => RotateWriteKind::Tiff,
            Some(SavePolicy::Overwrite(SaveFormat::Heif | SaveFormat::Avif)) => {
                RotateWriteKind::IsoBmff
            }
            _ => RotateWriteKind::Standard,
        };
        let tiff_doc = (write_kind == RotateWriteKind::Tiff)
            .then(|| self.active_tiff_doc())
            .flatten();
        let page_index = if tiff_doc.is_some() {
            self.current_page
        } else {
            0
        };
        self.rotate.save_progress = Some(progress);
        let bg = RotateBgJob {
            save_id: job.save_id,
            generation,
            target,
            page_index,
            delta_turns: job.delta_turns,
            write_kind,
            tiff_doc,
            frame,
            restore_snapshot,
            options,
            record_undo: job.backup_and_undo,
            pause_guard,
            percent,
            cancel,
        };

        Task::perform(
            async move { execute_rotate_save_bg(bg) },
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
            if let Some(snapshot) = result.undo_snapshot {
                self.compress.push_disk_undo(DiskReplaceUndo {
                    active_path: outcome.path.clone(),
                    original_path: outcome.path.clone(),
                    snapshot,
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

    fn finish_settled_rotation(
        &mut self,
        saved_path: PathBuf,
        generation: u64,
        net_turns: u8,
        tiff_reindex_failed: bool,
    ) -> Task<Message> {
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
        let leaves_file = matches!(
            after,
            Some(
                AfterRotateFlush::OpenTarget { .. }
                    | AfterRotateFlush::SelectCatalog { .. }
                    | AfterRotateFlush::DeleteToTrash
                    | AfterRotateFlush::PasteClipboard
                    | AfterRotateFlush::CloseWindow
            )
        );
        if tiff_reindex_failed && !leaves_file {
            let fallback_page = match after {
                Some(AfterRotateFlush::SelectPage(page)) => page,
                _ => self.current_page,
            };
            return self.begin_load_file(saved_path, TargetPage::Exact(fallback_page));
        }
        let mut tasks = Vec::new();
        if !leaves_file {
            let props_path = saved_path.clone();
            tasks.push(Task::perform(
                async move { read_properties(&props_path).ok() },
                move |props| Message::PropertiesLoaded { generation, props },
            ));
        }
        if let Some(action) = after {
            tasks.push(self.execute_after_rotate_flush(action, &saved_path));
        }
        Task::batch(tasks)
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
                if let Some(snapshot) = result.undo_snapshot
                    && self.rotate.batch_disk_undo.is_none()
                {
                    self.rotate.batch_disk_undo = Some(DiskReplaceUndo {
                        active_path: outcome.path.clone(),
                        original_path: outcome.path.clone(),
                        snapshot,
                        replaced_in_place: true,
                    });
                }
                let tiff_reindex_failed = result
                    .tiff_update
                    .is_some_and(|update| !self.apply_tiff_page_edit_update(update));
                match self.rotate.queue.on_save_succeeded(result.save_id) {
                    RotateCompleteOutcome::Ignored => Task::none(),
                    RotateCompleteOutcome::StartNext(next_job) => self.spawn_rotate_save(next_job),
                    RotateCompleteOutcome::Settled { net_turns, .. } => self
                        .finish_settled_rotation(
                            outcome.path,
                            result.generation,
                            net_turns,
                            tiff_reindex_failed,
                        ),
                }
            }
            Err(err) => {
                let Some(fail) = self.rotate.queue.on_save_failed(result.save_id) else {
                    return Task::none();
                };
                self.rotate.save_progress = None;
                self.rotate.after_flush = None;
                self.record_failed_rotation_in_history(fail);
                if let SaveError::RequiresSaveAs(reason) = err {
                    self.notify_toast(ToastNotice::new(
                        NotificationCategory::Editing,
                        ToastTone::Info,
                        t!(rotate_blocked_reason_key(reason)),
                    ));
                } else if !matches!(err, SaveError::Cancelled) {
                    self.notify_toast(
                        ToastNotice::new(
                            NotificationCategory::Alerts,
                            ToastTone::Danger,
                            t!("edit.save_failed"),
                        )
                        .with_body(err.to_string())
                        .background(),
                    );
                }
                Task::none()
            }
        }
    }
}
