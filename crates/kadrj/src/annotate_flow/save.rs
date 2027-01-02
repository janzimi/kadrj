//! Saving annotations onto images (`RgbaFrame` compositing) and PDFs (`lopdf` vector paths
//! with `UndoSnapshot` disk undo and silent reload).

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::Instant;

use iced::Task;
use kadrj_platform::{NotificationCategory, normalize_file_state_key};
use kadrj_resizer::fs_ops::{commit_temp_file, next_temp_path, save_bytes_atomic, to_fs_path};
use kadrj_resizer::{PdfAnnotationStroke, PdfEditError, annotate_pdf_file_with_progress};
use kadrj_ui::ToastTone;
use kadrj_viewer::{
    FolderWatcher, RgbaFrame, WatchPauseGuard, composite_annotations_on_rgba, read_properties,
    with_file_save_lock,
};
use rust_i18n::t;

use crate::app::{KadrjApp, Message};
use crate::compress_flow::backup_path_to_trash;
use crate::edit_flow::PendingUnsavedAction;
use crate::notifications::ToastNotice;
use crate::progress::{ActiveProgress, ProgressKind};
use crate::undo_snapshot::{DiskReplaceUndo, UndoSnapshot, snapshot_original_for_undo_cancellable};

use super::AnnotateMessage;

#[derive(Debug, Clone)]
pub struct PdfAnnotateSaveResult {
    pub generation: u64,
    pub annotated_pages: Vec<usize>,
    pub target_path: PathBuf,
    pub in_place: bool,
    pub outcome: Result<u64, PdfEditError>,
    pub undo_snapshot: Option<UndoSnapshot>,
}

struct PdfAnnotateBgJob {
    generation: u64,
    source_path: PathBuf,
    target_path: PathBuf,
    in_place: bool,
    strokes: Vec<PdfAnnotationStroke>,
    annotated_pages: Vec<usize>,
    backup_original_to_trash: bool,
    pause_guard: Option<WatchPauseGuard>,
    percent: Arc<AtomicU8>,
    cancel: Arc<AtomicBool>,
}

fn suggest_annotated_pdf_copy_name(source: &Path) -> String {
    let stem = source.file_stem().map_or_else(
        || "document".to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    format!("{stem}_annotated.pdf")
}

fn write_pdf_annotated_bytes(
    target: &Path,
    bytes: &[u8],
    backup_original_to_trash: bool,
    cancel: &AtomicBool,
) -> Result<u64, PdfEditError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(PdfEditError::Cancelled);
    }
    if backup_original_to_trash {
        let parent = target.parent().unwrap_or_else(|| Path::new(""));
        let tmp_path = next_temp_path(parent);
        let fs_tmp = to_fs_path(&tmp_path);
        if let Err(err) = fs::write(&fs_tmp, bytes) {
            let _ = fs::remove_file(&fs_tmp);
            return Err(PdfEditError::Io(err.to_string()));
        }
        if cancel.load(Ordering::Relaxed) {
            let _ = fs::remove_file(&fs_tmp);
            return Err(PdfEditError::Cancelled);
        }
        if let Err(err) = backup_path_to_trash(target) {
            let _ = fs::remove_file(&fs_tmp);
            return Err(PdfEditError::Io(err));
        }
        commit_temp_file(&tmp_path, target).map_err(|err| PdfEditError::Io(err.to_string()))?;
    } else {
        save_bytes_atomic(bytes, target).map_err(|err| PdfEditError::Io(err.to_string()))?;
    }
    Ok(bytes.len() as u64)
}

fn execute_pdf_annotate_save_bg(bg: PdfAnnotateBgJob) -> PdfAnnotateSaveResult {
    let run = || {
        let undo = if bg.in_place {
            snapshot_original_for_undo_cancellable(&bg.source_path, &bg.cancel)
        } else {
            None
        };
        if bg.cancel.load(Ordering::Relaxed) {
            return (None, Err(PdfEditError::Cancelled));
        }
        let annotated =
            annotate_pdf_file_with_progress(&bg.source_path, &bg.strokes, &bg.cancel, |pct| {
                let scaled = (u16::from(pct) * 80 / 100) as u8;
                bg.percent.store(scaled.min(80), Ordering::Relaxed);
            });
        match annotated {
            Ok(out) => {
                let write_res = write_pdf_annotated_bytes(
                    &bg.target_path,
                    &out.bytes,
                    bg.in_place && bg.backup_original_to_trash,
                    &bg.cancel,
                );
                if write_res.is_ok() {
                    bg.percent.store(100, Ordering::Relaxed);
                }
                (undo, write_res)
            }
            Err(err) => (None, Err(err)),
        }
    };
    let (undo_snapshot, outcome) = if bg.in_place {
        with_file_save_lock(&bg.target_path, run)
    } else {
        run()
    };
    drop(bg.pause_guard);
    PdfAnnotateSaveResult {
        generation: bg.generation,
        annotated_pages: bg.annotated_pages,
        target_path: bg.target_path,
        in_place: bg.in_place,
        outcome,
        undo_snapshot,
    }
}

impl KadrjApp {
    pub(crate) fn current_annotated_rgba(&self) -> Option<RgbaFrame> {
        let base = self.current_committed_rgba()?;
        if self.annotate.session.has_strokes() {
            Some(composite_annotations_on_rgba(
                &base,
                self.annotate.session.strokes(),
            ))
        } else {
            Some(base)
        }
    }

    pub(crate) fn is_active_pdf_encrypted(&self) -> bool {
        self.is_pdf_active()
            && self
                .active_path
                .as_deref()
                .is_some_and(|path| self.session_pdf_password(path).is_some())
    }

    pub(crate) fn start_pdf_annotate_save_as_dialog(&mut self) -> Task<Message> {
        if self.annotate.is_busy() || !self.is_pdf_active() || !self.annotate.session.has_strokes()
        {
            return Task::none();
        }
        let Some(source) = self.active_path.as_deref() else {
            return Task::none();
        };
        if self.is_active_pdf_encrypted() {
            self.edit.after_save_action = None;
            self.notify_toast(ToastNotice::new(
                NotificationCategory::Editing,
                ToastTone::Info,
                t!("annotate.blocked_pdf_encrypted"),
            ));
            return Task::none();
        }
        let generation = self.media_generation;
        self.annotate.dialog_generation = Some(generation);
        let start_dir = source.parent().map(Path::to_path_buf);
        let suggested = suggest_annotated_pdf_copy_name(source);
        Task::perform(
            async move {
                let mut dialog = rfd::AsyncFileDialog::new()
                    .add_filter("PDF", &["pdf"])
                    .set_file_name(suggested);
                if let Some(dir) = start_dir {
                    dialog = dialog.set_directory(dir);
                }
                dialog
                    .save_file()
                    .await
                    .map(|handle| handle.path().to_path_buf())
            },
            move |picked| Message::Annotate(AnnotateMessage::PdfSaveAsPicked(generation, picked)),
        )
    }

    pub(super) fn handle_pdf_annotate_save_as_picked(
        &mut self,
        gen_id: u64,
        picked: Option<PathBuf>,
    ) -> Task<Message> {
        if self.annotate.dialog_generation == Some(gen_id) {
            self.annotate.dialog_generation = None;
        }
        let Some(mut target) = picked else {
            self.edit.after_save_action = None;
            return Task::none();
        };
        if gen_id != self.media_generation || self.annotate.saving {
            self.edit.after_save_action = None;
            return Task::none();
        }
        if target.extension().is_none() {
            target.set_extension("pdf");
        }
        let in_place = self
            .active_path
            .as_deref()
            .is_some_and(|cur| normalize_file_state_key(cur) == normalize_file_state_key(&target));
        self.spawn_pdf_annotate_save((!in_place).then_some(target))
    }

    pub(crate) fn spawn_pdf_annotate_save(
        &mut self,
        copy_target: Option<PathBuf>,
    ) -> Task<Message> {
        if self.annotate.is_busy() || !self.is_pdf_active() || !self.annotate.session.has_strokes()
        {
            return Task::none();
        }
        let Some(source_path) = self.active_path.clone() else {
            return Task::none();
        };
        if self.is_active_pdf_encrypted() {
            self.edit.after_save_action = None;
            self.notify_toast(ToastNotice::new(
                NotificationCategory::Editing,
                ToastTone::Info,
                t!("annotate.blocked_pdf_encrypted"),
            ));
            return Task::none();
        }
        let mut page_set = BTreeSet::new();
        let strokes: Vec<PdfAnnotationStroke> = self
            .annotate
            .session
            .strokes()
            .iter()
            .filter(|stroke| !stroke.points.is_empty())
            .map(|stroke| {
                page_set.insert(stroke.page_index);
                PdfAnnotationStroke {
                    page_index: stroke.page_index,
                    color_rgb: stroke.color_rgb,
                    alpha: stroke.alpha(),
                    width_ratio: stroke.width_ratio,
                    points: stroke.points.clone(),
                }
            })
            .collect();
        if strokes.is_empty() {
            return Task::none();
        }
        let annotated_pages: Vec<usize> = page_set.into_iter().collect();
        let in_place = copy_target.is_none();
        let target_path = copy_target.unwrap_or_else(|| source_path.clone());
        let generation = self.media_generation;
        let pause_guard = in_place
            .then(|| self.watcher.as_ref().map(FolderWatcher::pause))
            .flatten();
        if in_place {
            self.edit.last_self_saved = Some((target_path.clone(), Instant::now()));
            self.pdf_cache.close_document();
        }
        let progress = ActiveProgress::start(ProgressKind::Saving);
        let percent = Arc::clone(&progress.percent);
        let cancel = Arc::clone(&progress.cancel_flag);
        self.annotate.saving = true;
        self.annotate.save_progress = Some(progress);

        let bg = PdfAnnotateBgJob {
            generation,
            source_path,
            target_path,
            in_place,
            strokes,
            annotated_pages,
            backup_original_to_trash: self.config.viewer.backup_original_to_trash,
            pause_guard,
            percent,
            cancel,
        };
        Task::perform(async move { execute_pdf_annotate_save_bg(bg) }, |res| {
            Message::Annotate(AnnotateMessage::PdfSaveCompleted(res))
        })
    }

    fn invalidate_annotated_pdf_pages(&mut self, pages: &[usize], path: &Path) {
        for &page_index in pages {
            self.pdf_rendered_widths.remove(&page_index);
            self.pdf_rendered_sizes.remove(&page_index);
            self.pdf_allocating
                .retain(|key| key.page_index != page_index);
            self.pdf_regions.remove(&page_index);
            self.pdf_region_allocs.remove(&page_index);
            self.pdf_thumbs.remove(&page_index);
            self.pdf_tools.invalidate_page(page_index);
            if page_index == 0 {
                self.file_thumbs.remove(path);
            }
        }
        self.pdf_last_request.clear();
        self.pdf_last_region_request.clear();
    }

    pub(super) fn handle_pdf_annotate_save_completed(
        &mut self,
        result: PdfAnnotateSaveResult,
    ) -> Task<Message> {
        self.annotate.saving = false;
        self.annotate.save_progress = None;
        if result.generation != self.media_generation {
            if result.in_place && result.outcome.is_ok() {
                self.edit.last_self_saved = Some((result.target_path.clone(), Instant::now()));
                if let Some(snapshot) = result.undo_snapshot {
                    self.compress.push_disk_undo(DiskReplaceUndo {
                        active_path: result.target_path.clone(),
                        original_path: result.target_path.clone(),
                        snapshot,
                        replaced_in_place: true,
                    });
                }
            }
            return Task::none();
        }
        match result.outcome {
            Ok(_) => {
                let pending = self.edit.after_save_action.take();
                let leaves_file = pending.as_ref().is_some_and(|act| {
                    matches!(
                        act,
                        PendingUnsavedAction::OpenTarget { .. }
                            | PendingUnsavedAction::SelectCatalog { .. }
                            | PendingUnsavedAction::PasteClipboard
                            | PendingUnsavedAction::CloseWindow
                    )
                });
                if !result.in_place {
                    if pending.is_some() {
                        self.reset_annotations();
                    }
                    let file_name = result
                        .target_path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned());
                    self.notify_toast(
                        ToastNotice::new(
                            NotificationCategory::Editing,
                            ToastTone::Success,
                            t!("edit.saved"),
                        )
                        .with_body_opt(file_name),
                    );
                    return pending
                        .map_or_else(Task::none, |act| self.execute_pending_unsaved(act));
                }
                self.edit.last_self_saved = Some((result.target_path.clone(), Instant::now()));
                if let Some(snapshot) = result.undo_snapshot {
                    self.compress.push_disk_undo(DiskReplaceUndo {
                        active_path: result.target_path.clone(),
                        original_path: result.target_path.clone(),
                        snapshot,
                        replaced_in_place: true,
                    });
                }
                self.annotate.session.reset();
                self.annotate.close_popover();
                if leaves_file && let Some(act) = pending {
                    return self.execute_pending_unsaved(act);
                }
                self.invalidate_annotated_pdf_pages(&result.annotated_pages, &result.target_path);
                self.reopen_pdf_handle_silently();
                self.notify_toast(
                    ToastNotice::new(
                        NotificationCategory::Editing,
                        ToastTone::Success,
                        t!("edit.saved"),
                    )
                    .with_body(t!("sign.undo_hint")),
                );
                let props_path = result.target_path;
                let generation = result.generation;
                let props_task = Task::perform(
                    async move { read_properties(&props_path).ok() },
                    move |props| Message::PropertiesLoaded { generation, props },
                );
                if let Some(act) = pending {
                    Task::batch([props_task, self.execute_pending_unsaved(act)])
                } else {
                    props_task
                }
            }
            Err(err) => {
                self.edit.after_save_action = None;
                if result.in_place {
                    self.reopen_pdf_handle_silently();
                }
                if err == PdfEditError::Encrypted {
                    self.notify_toast(ToastNotice::new(
                        NotificationCategory::Editing,
                        ToastTone::Info,
                        t!("annotate.blocked_pdf_encrypted"),
                    ));
                } else if err != PdfEditError::Cancelled {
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
