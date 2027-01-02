//! Background image save worker, file-dialog filters, and overwrite-policy helpers.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::Instant;

use iced::Task;
use iced::widget::image::Handle as ImageHandle;
use kadrj_platform::{NotificationCategory, normalize_file_state_key};
use kadrj_ui::ToastTone;
use kadrj_viewer::{
    EditHistory, FolderWatcher, LazyTiffDocument, OverwriteOp, RgbaFrame, SaveAsReason, SaveError,
    SaveFormat, SaveImageOptions, SaveOutcome, SavePolicy, TargetPage, TiffPageSaveOutcome,
    WatchPauseGuard, has_hevc_encoder, read_properties, replace_tiff_page_with_progress,
    rotate_heif_with_progress, rotate_tiff_page_with_progress, save_rgba_frame_with_progress,
    suggest_save_as_filename,
};
use rust_i18n::t;

use crate::app::{KadrjApp, Message, PendingImageZoom, TiffEditUpdate, reindex_tiff_after_edit_bg};
use crate::compress_flow::CompressPanelState;
use crate::notifications::ToastNotice;
use crate::progress::{ActiveProgress, ProgressKind};
use crate::rotate_flow::{AfterRotateFlush, write_restored_snapshot_with_progress};
use crate::thumb_worker::{MAX_FILE_THUMB_SIDE, downscale_rgba};
use crate::undo_snapshot::{DiskReplaceUndo, UndoSnapshot, snapshot_original_for_undo_cancellable};

use super::{ActiveSave, PendingUnsavedAction};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoPersistKind {
    None,
    Undo,
    Redo,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct SaveTaskMode {
    pub(super) in_place: bool,
    pub(super) auto_persist: AutoPersistKind,
    pub(super) record_disk_undo: bool,
    pub(super) backup_to_trash: bool,
    pub(super) rotate_turns: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum InPlaceWriteKind {
    Standard,
    Tiff,
    IsoBmffRotate,
}

#[derive(Debug, Clone)]
pub struct EditSaveResult {
    pub save_id: u64,
    pub generation: u64,
    pub saved_revision: u64,
    pub in_place: bool,
    pub baked_annotations: bool,
    pub auto_persist: AutoPersistKind,
    pub outcome: Result<SaveOutcome, SaveError>,
    pub thumb: Option<RgbaFrame>,
    pub undo_snapshot: Option<UndoSnapshot>,
    pub restore_fallback: Option<(PathBuf, UndoSnapshot)>,
    pub tiff_update: Option<TiffEditUpdate>,
    pub saved_frame: Option<RgbaFrame>,
}

pub(super) struct EditSaveBgJob {
    pub(super) save_id: u64,
    pub(super) generation: u64,
    pub(super) saved_revision: u64,
    pub(super) target: PathBuf,
    pub(super) page_index: usize,
    pub(super) in_place_kind: InPlaceWriteKind,
    pub(super) tiff_doc: Option<LazyTiffDocument>,
    pub(super) frame: RgbaFrame,
    pub(super) mode: SaveTaskMode,
    pub(super) baked_annotations: bool,
    pub(super) restore_snapshot: Option<UndoSnapshot>,
    pub(super) options: SaveImageOptions,
    pub(super) pause_guard: Option<WatchPauseGuard>,
    pub(super) percent: Arc<AtomicU8>,
    pub(super) cancel: Arc<AtomicBool>,
}

struct SaveOkFinish {
    outcome: SaveOutcome,
    saved_revision: u64,
    in_place: bool,
    baked_annotations: bool,
    auto_persist: AutoPersistKind,
    generation: u64,
    tiff_update: Option<TiffEditUpdate>,
    saved_frame: Option<RgbaFrame>,
}

pub(super) fn execute_edit_save_bg(job: EditSaveBgJob) -> EditSaveResult {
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
        } else if job.in_place_kind == InPlaceWriteKind::Tiff {
            let res = if let Some(turns) = job.mode.rotate_turns.filter(|&t| !t.is_multiple_of(4)) {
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
        } else if job.in_place_kind == InPlaceWriteKind::IsoBmffRotate
            && let Some(turns) = job.mode.rotate_turns.filter(|&t| !t.is_multiple_of(4))
        {
            let res = rotate_heif_with_progress(
                &job.target,
                turns,
                job.options.backup_original_to_trash,
                &job.cancel,
                |pct| job.percent.store(pct, Ordering::Relaxed),
            );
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
    let saved_frame =
        (outcome.is_ok() && job.mode.in_place && job.baked_annotations).then_some(job.frame);
    EditSaveResult {
        save_id: job.save_id,
        generation: job.generation,
        saved_revision: job.saved_revision,
        in_place: job.mode.in_place,
        baked_annotations: job.baked_annotations,
        auto_persist: job.mode.auto_persist,
        outcome,
        thumb,
        undo_snapshot,
        restore_fallback,
        tiff_update,
        saved_frame,
    }
}

pub(super) const fn save_as_reason_key(reason: SaveAsReason) -> &'static str {
    match reason {
        SaveAsReason::VectorSvg => "edit.protect_svg",
        SaveAsReason::CameraRaw => "edit.protect_raw",
        SaveAsReason::Animated => "edit.protect_animated",
        SaveAsReason::MultiPageContainer => "edit.protect_multipage",
        SaveAsReason::ExtensionMismatch => "edit.protect_mismatch",
        SaveAsReason::HeifLivePhoto => "edit.protect_heif_live",
        SaveAsReason::HeifCleanAperture => "edit.protect_heif_clap",
        SaveAsReason::HeifExternalRef => "edit.protect_heif_dref",
        SaveAsReason::HeifEncoderUnavailable => "edit.protect_heif_no_encoder",
        SaveAsReason::Document | SaveAsReason::UnsupportedFormat => "edit.protect_format",
    }
}

pub(super) const fn should_mark_saved_after_save(
    in_place: bool,
    can_overwrite_in_place: bool,
    has_after_save_action: bool,
) -> bool {
    in_place || !can_overwrite_in_place || has_after_save_action
}

pub(super) fn rollback_auto_persist_history(
    history: &mut EditHistory,
    kind: AutoPersistKind,
    saved_revision: u64,
) -> bool {
    if kind == AutoPersistKind::None || history.revision() != saved_revision {
        return false;
    }
    match kind {
        AutoPersistKind::Undo => history.redo().is_some(),
        AutoPersistKind::Redo => history.undo().is_some(),
        AutoPersistKind::None => false,
    }
}

pub(super) type SaveAsFilter = (&'static str, &'static [&'static str]);

pub(super) fn save_as_filters(suggested_name: &str, include_heic: bool) -> Vec<SaveAsFilter> {
    let mut all: Vec<(SaveFormat, SaveAsFilter)> = vec![
        (SaveFormat::Png, ("PNG", &["png"])),
        (SaveFormat::Jpg, ("JPEG", &["jpg", "jpeg"])),
        (SaveFormat::Webp, ("WebP", &["webp"])),
        (SaveFormat::Avif, ("AVIF", &["avif"])),
    ];
    if include_heic {
        all.push((SaveFormat::Heif, ("HEIC / HEIF", &["heic", "heif", "hif"])));
    }
    all.push((SaveFormat::Bmp, ("BMP", &["bmp"])));
    all.push((SaveFormat::Tiff, ("TIFF", &["tif", "tiff"])));
    all.push((SaveFormat::Qoi, ("QOI", &["qoi"])));
    if let Some(preferred) = SaveFormat::from_path(Path::new(suggested_name))
        && let Some(pos) = all.iter().position(|(fmt, _)| *fmt == preferred)
    {
        let entry = all.remove(pos);
        all.insert(0, entry);
    }
    all.into_iter().map(|(_, filter)| filter).collect()
}

impl KadrjApp {
    pub(super) fn spawn_save_task(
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
        let policy_op = if mode.rotate_turns.is_some() {
            OverwriteOp::RotationOnly
        } else {
            OverwriteOp::PixelEdit
        };
        let in_place_kind = if mode.in_place {
            match self.active_overwrite_policy_for(policy_op) {
                Some(SavePolicy::Overwrite(SaveFormat::Tiff)) => InPlaceWriteKind::Tiff,
                Some(SavePolicy::Overwrite(SaveFormat::Heif | SaveFormat::Avif))
                    if mode.rotate_turns.is_some() =>
                {
                    InPlaceWriteKind::IsoBmffRotate
                }
                _ => InPlaceWriteKind::Standard,
            }
        } else {
            InPlaceWriteKind::Standard
        };
        let tiff_doc = (in_place_kind == InPlaceWriteKind::Tiff)
            .then(|| self.active_tiff_doc())
            .flatten();
        let page_index = if tiff_doc.is_some() {
            self.current_page
        } else {
            0
        };
        let baked_annotations =
            self.has_unsaved_annotations() && mode.auto_persist == AutoPersistKind::None;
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
            in_place_kind,
            tiff_doc,
            frame,
            mode,
            baked_annotations,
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
            if self.has_unsaved_annotations() {
                return self.spawn_pdf_annotate_save(None);
            }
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
        let Some(frame) = self.current_annotated_rgba() else {
            return apply_task;
        };
        let Some(path) = self.active_path.clone() else {
            return Task::batch([apply_task, self.handle_save_as_dialog()]);
        };
        if !self.has_unsaved_edits() && !self.has_unsaved_annotations() {
            return apply_task;
        }
        let save_task = match self.active_overwrite_policy() {
            Some(SavePolicy::Overwrite(_)) => self.spawn_save_task(
                frame,
                path,
                SaveTaskMode {
                    in_place: true,
                    auto_persist: AutoPersistKind::None,
                    record_disk_undo: true,
                    backup_to_trash: true,
                    rotate_turns: None,
                },
                None,
            ),
            Some(SavePolicy::RequireSaveAs(reason) | SavePolicy::Blocked(reason)) => {
                self.notify_toast(ToastNotice::new(
                    NotificationCategory::Editing,
                    ToastTone::Info,
                    t!(save_as_reason_key(reason)),
                ));
                self.handle_save_as_dialog()
            }
            None => self.handle_save_as_dialog(),
        };
        Task::batch([apply_task, save_task])
    }

    pub(crate) fn handle_save_as_dialog(&mut self) -> Task<Message> {
        if self.is_non_rotate_save_busy() {
            return Task::none();
        }
        if self.is_pdf_active() {
            if self.has_unsaved_annotations() {
                return self.start_pdf_annotate_save_as_dialog();
            }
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
        let include_heic = has_hevc_encoder();
        let filters = save_as_filters(&suggested, include_heic);
        let dialog_task = Task::perform(
            async move {
                let mut dialog = rfd::AsyncFileDialog::new().set_file_name(suggested);
                for (label, exts) in filters {
                    dialog = dialog.add_filter(label, exts);
                }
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
        let Some(frame) = self.current_annotated_rgba() else {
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
                auto_persist: AutoPersistKind::None,
                record_disk_undo: in_place,
                backup_to_trash: true,
                rotate_turns: None,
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

    fn revert_failed_auto_persist(
        &mut self,
        kind: AutoPersistKind,
        saved_revision: u64,
    ) -> Task<Message> {
        if !rollback_auto_persist_history(&mut self.edit.history, kind, saved_revision) {
            return Task::none();
        }
        let reopen_spec = self.active_reopen_spec();
        let reopen_compress = self.active_compress_reopen_spec();
        self.edit.active_tool = None;
        self.compress.close_panel();
        let Some((_, commit_task)) = self.render_history_and_commit() else {
            return Task::none();
        };
        let mut tasks = vec![commit_task];
        if let Some(spec) = reopen_spec {
            self.reopen_crop_horizon_tool(spec);
        } else if let Some(spec) = reopen_compress {
            tasks.push(self.reopen_compress_panel(spec));
        }
        Task::batch(tasks)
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
        let leaves_file_after = self.edit.after_save_action.as_ref().is_some_and(|act| {
            matches!(
                act,
                PendingUnsavedAction::OpenTarget { .. }
                    | PendingUnsavedAction::SelectCatalog { .. }
                    | PendingUnsavedAction::SelectPage(_)
                    | PendingUnsavedAction::PasteClipboard
                    | PendingUnsavedAction::CloseWindow
            )
        });
        let marked = if marks_clean {
            self.edit.history.mark_saved_at(done.saved_revision)
        } else {
            false
        };
        let mut baked_task = Task::none();
        if marks_clean && done.baked_annotations {
            if done.in_place {
                self.annotate.session.reset();
                self.annotate.close_popover();
                self.edit.history.clear();
                if !leaves_file_after && let Some(baked) = done.saved_frame {
                    baked_task = self.schedule_frame_commit(
                        baked.clone(),
                        baked,
                        PendingImageZoom::KeepIfSameDims,
                        false,
                        false,
                    );
                }
            } else {
                self.annotate.session.mark_saved();
            }
        }
        if let Some(pending) = self.edit.after_save_action.take() {
            if marked || (!self.has_unsaved_edits() && !self.has_unsaved_annotations()) {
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
                return Task::batch([baked_task, self.execute_pending_unsaved(pending)]);
            }
            self.edit.pending_unsaved = Some(pending);
            if tiff_reindex_failed {
                return self
                    .begin_load_file(done.outcome.path, TargetPage::Exact(self.current_page));
            }
            return Task::none();
        }
        if done.auto_persist == AutoPersistKind::None {
            let name = done
                .outcome
                .path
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
        }
        if tiff_reindex_failed {
            return self.begin_load_file(done.outcome.path, TargetPage::Exact(self.current_page));
        }
        if done.in_place {
            let props_path = done.outcome.path;
            let generation = done.generation;
            let props_task = Task::perform(
                async move { read_properties(&props_path).ok() },
                move |props| Message::PropertiesLoaded { generation, props },
            );
            return Task::batch([baked_task, props_task]);
        }
        baked_task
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
                        baked_annotations: result.baked_annotations,
                        auto_persist: result.auto_persist,
                        generation: result.generation,
                        tiff_update: result.tiff_update,
                        saved_frame: result.saved_frame,
                    });
                }
                Task::none()
            }
            Err(SaveError::Cancelled) => {
                self.restore_failed_disk_undo(result.restore_fallback);
                if result.generation == self.media_generation {
                    self.edit.after_save_action = None;
                    self.edit.pending_reopen_mode = None;
                    return self
                        .revert_failed_auto_persist(result.auto_persist, result.saved_revision);
                }
                Task::none()
            }
            Err(err) => {
                self.restore_failed_disk_undo(result.restore_fallback);
                if let SaveError::RequiresSaveAs(reason) = err {
                    self.notify_toast(ToastNotice::new(
                        NotificationCategory::Editing,
                        ToastTone::Info,
                        t!(save_as_reason_key(reason)),
                    ));
                } else {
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
                if result.generation == self.media_generation {
                    self.edit.after_save_action = None;
                    self.edit.pending_reopen_mode = None;
                    return self
                        .revert_failed_auto_persist(result.auto_persist, result.saved_revision);
                }
                Task::none()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use kadrj_viewer::{EditHistory, EditOp};

    use super::{
        AutoPersistKind, rollback_auto_persist_history, save_as_filters,
        should_mark_saved_after_save,
    };

    #[test]
    fn save_as_copy_of_overwritable_file_keeps_original_dirty() {
        assert!(should_mark_saved_after_save(true, true, false));
        assert!(!should_mark_saved_after_save(false, true, false));
        assert!(should_mark_saved_after_save(false, false, false));
        assert!(should_mark_saved_after_save(false, true, true));
    }

    #[test]
    fn failed_auto_persist_undo_and_redo_rollback_history_cleanly() {
        let mut history = EditHistory::new();
        history.push(EditOp::RotateCw, true);
        history.mark_saved();

        let undone = history.undo().unwrap();
        assert!(history.is_undo_of_auto_persisted(undone));
        let undo_rev = history.revision();
        assert!(!rollback_auto_persist_history(
            &mut history,
            AutoPersistKind::Undo,
            undo_rev + 1
        ));
        assert!(rollback_auto_persist_history(
            &mut history,
            AutoPersistKind::Undo,
            undo_rev
        ));
        assert_eq!(history.cursor(), 1);
        assert!(!history.is_dirty());

        let _ = history.undo().unwrap();
        history.mark_saved();
        let redone = history.redo().unwrap();
        assert!(history.is_redo_of_auto_persisted(redone));
        let redo_rev = history.revision();
        assert!(rollback_auto_persist_history(
            &mut history,
            AutoPersistKind::Redo,
            redo_rev
        ));
        assert_eq!(history.cursor(), 0);
        assert!(!history.is_dirty());
    }

    #[test]
    fn save_as_filters_puts_suggested_format_first() {
        let jpg_filters = save_as_filters("photo.jpg", false);
        assert_eq!(jpg_filters[0].0, "JPEG");
        assert!(jpg_filters.iter().any(|(name, _)| *name == "PNG"));
        assert!(!jpg_filters.iter().any(|(name, _)| *name == "HEIC / HEIF"));

        let png_filters = save_as_filters("vector.png", true);
        assert_eq!(png_filters[0].0, "PNG");
        assert!(png_filters.iter().any(|(name, _)| *name == "HEIC / HEIF"));

        let avif_filters = save_as_filters("frame.avif", false);
        assert_eq!(avif_filters[0].0, "AVIF");
    }
}
