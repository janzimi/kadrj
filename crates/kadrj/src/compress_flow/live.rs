//! Live compression commit execution, atomic Save As / replace-original handling,
//! and background `Ctrl+Z` disk-undo restoration for `KadrjApp`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

use iced::Task;
use kadrj_platform::{NotificationCategory, normalize_file_state_key};
use kadrj_resizer::fs_ops::{remove_file_force, to_fs_path};
use kadrj_resizer::{
    DynamicImage, LiveCommitOutcome, LiveEncoded, MessageLocale, OutputFormat, commit_live_encoded,
    commit_live_encoded_with_backup, commit_live_to_path, decode_live_preview_rgba,
    encode_live_image, prepare_resized_exact,
};
use kadrj_ui::ToastTone;
use kadrj_viewer::{
    CompressSession, CompressSourceInfo, DecodedMedia, FolderWatcher, RgbaFrame, SaveError,
    TargetPage, WatchPauseGuard, format_bytes_compact, read_properties, rgba_frame_to_dynamic,
    with_file_save_lock,
};

use crate::app::{KadrjApp, Message, PendingImageZoom};
use crate::edit_flow::{ActiveEditModeKind, PendingUnsavedAction};
use crate::notifications::{ToastNotice, toast_delta_from_bytes};
use crate::progress::{ActiveProgress, ProgressKind};
use crate::undo_snapshot::{
    DiskReplaceUndo, UndoSnapshot, restore_snapshot_to_path_with_progress,
    snapshot_original_for_undo,
};

use super::{
    CompressPanelState, CompressReopenSpec, DiskUndoResult, LiveCompressResult,
    backup_path_to_trash, format_compress_dim, format_filter_spec, resizer_locale,
};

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
        format!("{name} · {before_str} → {after_str}")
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

impl KadrjApp {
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
        let (category, tone) = if outcome.warning.is_some() {
            (NotificationCategory::Alerts, ToastTone::Warning)
        } else {
            (NotificationCategory::Compression, ToastTone::Success)
        };
        let body = format_compressed_toast_body(
            &outcome.output_path,
            outcome.original_bytes,
            outcome.output_bytes,
            toast_note,
            outcome.warning.as_deref(),
            locale,
        );
        let delta = toast_delta_from_bytes(outcome.original_bytes, outcome.output_bytes);
        self.notify_toast(
            ToastNotice::new(
                category,
                tone,
                locale.pick("Сжатие завершено", "Compression complete"),
            )
            .with_body(body)
            .with_delta(delta)
            .background(),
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
                let err_title = locale.pick("Ошибка сжатия", "Compression failed");
                self.notify_toast(
                    ToastNotice::new(NotificationCategory::Alerts, ToastTone::Danger, err_title)
                        .with_body(err)
                        .background(),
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
                self.notify_toast(
                    ToastNotice::new(
                        NotificationCategory::Editing,
                        ToastTone::Info,
                        locale.pick("Оригинал восстановлен", "Original restored"),
                    )
                    .background(),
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
                self.notify_toast(
                    ToastNotice::new(
                        NotificationCategory::Alerts,
                        ToastTone::Danger,
                        locale.pick("Не удалось вернуть оригинал", "Failed to restore original"),
                    )
                    .with_body(err.to_string())
                    .background(),
                );
                Task::none()
            }
        }
    }
}
