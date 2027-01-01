//! Non-blocking debounced `±90°`/`180°` single-page PDF rotation controller for `KadrjApp`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::Instant;

use iced::Task;
use iced::widget::image::{Handle as ImageHandle, allocate as allocate_image};
use kadrj_pdf::{DEFAULT_THUMB_WIDTH, PdfPageMetric, PdfRenderKey};
use kadrj_platform::NotificationCategory;
use kadrj_resizer::fs_ops::{commit_temp_file, next_temp_path, save_bytes_atomic, to_fs_path};
use kadrj_resizer::{PdfEditError, rotate_pdf_page_file_with_progress};
use kadrj_ui::ToastTone;
use kadrj_viewer::{
    EditOp, FolderWatcher, RgbaFrame, RotateCompleteOutcome, RotateSaveJob, SaveError,
    WatchPauseGuard, apply_edit_ops_rgba, edit_op_from_quarter_turns, quarter_turns_from_op,
    read_properties, with_file_save_lock,
};
use rust_i18n::t;

use crate::app::{GPU_SYNC_UPLOAD_LIMIT, KadrjApp, Message};
use crate::compress_flow::backup_path_to_trash;
use crate::edit_flow::edit_op_osd;
use crate::notifications::ToastNotice;
use crate::progress::{ActiveProgress, ProgressKind};
use crate::undo_snapshot::{
    DiskReplaceUndo, UndoSnapshot, restore_snapshot_to_path_with_progress,
    snapshot_original_for_undo_cancellable,
};

use super::AfterRotateFlush;

#[derive(Debug, Clone)]
pub(crate) struct PdfRotatePreview {
    pub(crate) page_index: usize,
    pub(crate) orig_metric: PdfPageMetric,
    pub(crate) base_page: Option<RgbaFrame>,
    pub(crate) base_thumb: Option<RgbaFrame>,
}

#[derive(Debug, Clone)]
pub struct PdfRotateSaveResult {
    pub save_id: u64,
    pub generation: u64,
    pub page_index: usize,
    pub path: PathBuf,
    pub outcome: Result<u64, PdfEditError>,
    pub undo_snapshot: Option<UndoSnapshot>,
}

struct PdfRotateBgJob {
    save_id: u64,
    generation: u64,
    target: PathBuf,
    page_index: usize,
    delta_turns: u8,
    restore_snapshot: Option<UndoSnapshot>,
    record_undo: bool,
    backup_original_to_trash: bool,
    pause_guard: Option<WatchPauseGuard>,
    percent: Arc<AtomicU8>,
    cancel: Arc<AtomicBool>,
}

fn map_save_error_to_pdf(err: SaveError) -> PdfEditError {
    match err {
        SaveError::Cancelled => PdfEditError::Cancelled,
        other => PdfEditError::Io(other.to_string()),
    }
}

fn write_pdf_rotated_bytes(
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

fn execute_pdf_rotate_save_bg(bg: PdfRotateBgJob) -> PdfRotateSaveResult {
    let (undo_snapshot, outcome) = if bg.cancel.load(Ordering::Relaxed) {
        (None, Err(PdfEditError::Cancelled))
    } else if let Some(snapshot) = bg.restore_snapshot {
        let res =
            restore_snapshot_to_path_with_progress(&snapshot, &bg.target, &bg.cancel, |pct| {
                bg.percent.store(pct, Ordering::Relaxed);
            })
            .map_err(map_save_error_to_pdf);
        (None, res)
    } else {
        with_file_save_lock(&bg.target, || {
            let undo = if bg.record_undo {
                snapshot_original_for_undo_cancellable(&bg.target, &bg.cancel)
            } else {
                None
            };
            if bg.cancel.load(Ordering::Relaxed) {
                return (None, Err(PdfEditError::Cancelled));
            }
            let rot = rotate_pdf_page_file_with_progress(
                &bg.target,
                bg.page_index,
                bg.delta_turns,
                &bg.cancel,
                |pct| {
                    let scaled = (u16::from(pct) * 80 / 100) as u8;
                    bg.percent.store(scaled.min(80), Ordering::Relaxed);
                },
            );
            match rot {
                Ok(out) => {
                    let write_res = write_pdf_rotated_bytes(
                        &bg.target,
                        &out.bytes,
                        bg.backup_original_to_trash,
                        &bg.cancel,
                    );
                    if write_res.is_ok() {
                        bg.percent.store(100, Ordering::Relaxed);
                    }
                    (undo, write_res)
                }
                Err(err) => (None, Err(err)),
            }
        })
    };
    drop(bg.pause_guard);
    PdfRotateSaveResult {
        save_id: bg.save_id,
        generation: bg.generation,
        page_index: bg.page_index,
        path: bg.target,
        outcome,
        undo_snapshot,
    }
}

impl KadrjApp {
    fn capture_pdf_rotate_preview(&self, page_index: usize) -> Option<PdfRotatePreview> {
        let orig_metric = self.pdf_info.as_ref()?.pages.get(page_index).copied()?;
        let base_page = self
            .pdf_rendered_sizes
            .get(&page_index)
            .copied()
            .and_then(|(w, h)| {
                self.pdf_cache
                    .get_cached(PdfRenderKey::page_exact(page_index, w, h))
            })
            .or_else(|| {
                self.pdf_rendered_widths
                    .get(&page_index)
                    .copied()
                    .and_then(|width| {
                        self.pdf_cache
                            .get_cached(PdfRenderKey::page(page_index, width))
                    })
            })
            .and_then(|page| RgbaFrame::new(page.width, page.height, page.pixels.to_vec()).ok());
        let base_thumb = self
            .pdf_cache
            .get_cached(PdfRenderKey::thumb(page_index, DEFAULT_THUMB_WIDTH))
            .and_then(|page| RgbaFrame::new(page.width, page.height, page.pixels.to_vec()).ok());
        Some(PdfRotatePreview {
            page_index,
            orig_metric,
            base_page,
            base_thumb,
        })
    }

    pub(super) fn apply_pdf_rotate_preview(&mut self, turns: u8) -> Task<Message> {
        let Some(preview) = self.rotate.pdf_preview.clone() else {
            return Task::none();
        };
        let page_index = preview.page_index;
        let rotated_metric = if turns % 2 == 1 {
            PdfPageMetric::sanitized(
                preview.orig_metric.index,
                preview.orig_metric.height_pt,
                preview.orig_metric.width_pt,
            )
        } else {
            preview.orig_metric
        };
        if let Some(info) = self.pdf_info.as_mut()
            && let Some(slot) = info.pages.get_mut(page_index)
        {
            *slot = rotated_metric;
        }
        self.pdf_regions.remove(&page_index);
        self.pdf_region_allocs.remove(&page_index);
        self.pdf_last_region_request.clear();
        self.pdf_region_allocating
            .retain(|key| key.page_index != page_index);
        self.pdf_tools.invalidate_page(page_index);
        self.sync_pdf_fitter_for_mode();
        self.rebuild_pdf_layout_only();
        self.clamp_pdf_scroll();

        let ops: Vec<EditOp> = edit_op_from_quarter_turns(turns).into_iter().collect();
        if let Some(thumb) = &preview.base_thumb {
            let rot_thumb = if ops.is_empty() {
                thumb.clone()
            } else {
                apply_edit_ops_rgba(thumb, &ops)
            };
            let thumb_handle = ImageHandle::from_rgba(
                rot_thumb.width,
                rot_thumb.height,
                rot_thumb.into_pixels_vec(),
            );
            if page_index == 0
                && let Some(active) = &self.active_path
            {
                self.file_thumbs
                    .insert(active.clone(), thumb_handle.clone());
            }
            self.pdf_thumbs.insert(page_index, thumb_handle);
        } else {
            self.pdf_thumbs.remove(&page_index);
        }

        if let Some(page) = &preview.base_page {
            let rot_page = if ops.is_empty() {
                page.clone()
            } else {
                apply_edit_ops_rgba(page, &ops)
            };
            let rot_width = rot_page.width;
            let needs_alloc = rot_page.pixels.len() > GPU_SYNC_UPLOAD_LIMIT;
            let handle =
                ImageHandle::from_rgba(rot_width, rot_page.height, rot_page.into_pixels_vec());
            if needs_alloc {
                let alloc_handle = handle.clone();
                let generation = self.pdf_generation;
                let reading_mode = self.config.viewer.pdf_reading_mode;
                let width_bucket = self
                    .pdf_rendered_widths
                    .get(&page_index)
                    .copied()
                    .unwrap_or(rot_width);
                let key = PdfRenderKey::page(page_index, width_bucket);
                return allocate_image(alloc_handle).map(move |res| Message::PdfPageAllocated {
                    generation,
                    reading_mode,
                    key,
                    handle: handle.clone(),
                    allocation: res.ok(),
                });
            }
            self.pdf_rendered.insert(page_index, handle);
            self.pdf_rendered_allocs.remove(&page_index);
        }
        Task::none()
    }

    pub(crate) fn handle_pdf_quarter_rotation(&mut self, op: EditOp) -> Task<Message> {
        if self.is_non_rotate_save_busy() || self.pdf_info.is_none() {
            return Task::none();
        }
        let Some(path) = self.active_path.as_deref() else {
            return Task::none();
        };
        if self.session_pdf_password(path).is_some() {
            self.notify_toast(ToastNotice::new(
                NotificationCategory::Editing,
                ToastTone::Info,
                t!("edit.rotate_blocked_pdf_encrypted"),
            ));
            return Task::none();
        }
        if let Some(prev_page) = self.rotate.pdf_preview.as_ref().map(|p| p.page_index)
            && prev_page != self.current_page
            && let Some(task) = self.flush_rotation_before(AfterRotateFlush::ApplyEditOp(op))
        {
            return task;
        }
        let Some(delta) = quarter_turns_from_op(op) else {
            return Task::none();
        };
        if self.compress.pdf_panel.is_some() || self.compress.pdf_export.is_some() {
            self.compress.close_panel();
            self.maybe_restore_sidebar_after_edit();
        }
        self.pdf_sign.placed = None;
        if self.rotate.pdf_preview.is_none() {
            self.rotate.pdf_preview = self.capture_pdf_rotate_preview(self.current_page);
        }
        let displayed_turns = self.rotate.queue.enqueue(delta, Instant::now());
        self.show_osd(edit_op_osd(op));
        let task = self.apply_pdf_rotate_preview(displayed_turns);
        if self.rotate.is_idle() {
            self.rotate.pdf_preview = None;
        }
        task
    }

    pub(super) fn spawn_pdf_rotate_save(&mut self, job: RotateSaveJob) -> Task<Message> {
        let (Some(target), Some(page_index)) = (
            self.active_path.clone(),
            self.rotate.pdf_preview.as_ref().map(|p| p.page_index),
        ) else {
            self.rotate.reset();
            return Task::none();
        };
        let restore_snapshot = if job.target_turns == 0 {
            self.rotate
                .batch_disk_undo
                .as_ref()
                .map(|undo| undo.snapshot.clone())
        } else {
            None
        };
        let generation = self.media_generation;
        let pause_guard = self.watcher.as_ref().map(FolderWatcher::pause);
        self.edit.last_self_saved = Some((target.clone(), Instant::now()));
        self.pdf_cache.close_document();
        let progress_kind = if restore_snapshot.is_some() {
            ProgressKind::Restoring
        } else {
            ProgressKind::Rotating
        };
        let progress = ActiveProgress::start(progress_kind);
        let percent = Arc::clone(&progress.percent);
        let cancel = Arc::clone(&progress.cancel_flag);
        self.rotate.save_progress = Some(progress);

        let bg = PdfRotateBgJob {
            save_id: job.save_id,
            generation,
            target,
            page_index,
            delta_turns: job.delta_turns,
            restore_snapshot,
            record_undo: job.backup_and_undo,
            backup_original_to_trash: job.backup_and_undo
                && self.config.viewer.backup_original_to_trash,
            pause_guard,
            percent,
            cancel,
        };
        Task::perform(
            async move { execute_pdf_rotate_save_bg(bg) },
            Message::PdfRotateSaveCompleted,
        )
    }

    fn finish_settled_pdf_rotation(
        &mut self,
        saved_path: &Path,
        generation: u64,
        page_index: usize,
        net_turns: u8,
    ) -> Task<Message> {
        self.rotate.save_progress = None;
        self.rotate.pdf_preview = None;
        if net_turns != 0 {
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
        let mut tasks = Vec::new();
        if !leaves_file {
            self.pdf_rendered_widths.remove(&page_index);
            self.pdf_rendered_sizes.remove(&page_index);
            self.pdf_allocating
                .retain(|key| key.page_index != page_index);
            self.pdf_regions.remove(&page_index);
            self.pdf_region_allocs.remove(&page_index);
            self.pdf_last_request.clear();
            self.pdf_last_region_request.clear();
            self.pdf_tools.invalidate_page(page_index);
            self.reopen_pdf_handle_silently();
            let props_path = saved_path.to_path_buf();
            tasks.push(Task::perform(
                async move { read_properties(&props_path).ok() },
                move |props| Message::PropertiesLoaded { generation, props },
            ));
        }
        if let Some(action) = after {
            tasks.push(self.execute_after_rotate_flush(action, saved_path));
        }
        Task::batch(tasks)
    }

    pub(crate) fn handle_pdf_rotate_save_completed(
        &mut self,
        result: PdfRotateSaveResult,
    ) -> Task<Message> {
        if result.generation != self.media_generation {
            if result.outcome.is_ok() {
                self.edit.last_self_saved = Some((result.path.clone(), Instant::now()));
                if let Some(snapshot) = result.undo_snapshot {
                    self.compress.push_disk_undo(DiskReplaceUndo {
                        active_path: result.path.clone(),
                        original_path: result.path.clone(),
                        snapshot,
                        replaced_in_place: true,
                    });
                }
                if result.page_index == 0 {
                    self.file_thumbs.remove(&result.path);
                }
            }
            return Task::none();
        }
        match result.outcome {
            Ok(_) => {
                self.edit.last_self_saved = Some((result.path.clone(), Instant::now()));
                if let Some(snapshot) = result.undo_snapshot
                    && self.rotate.batch_disk_undo.is_none()
                {
                    self.rotate.batch_disk_undo = Some(DiskReplaceUndo {
                        active_path: result.path.clone(),
                        original_path: result.path.clone(),
                        snapshot,
                        replaced_in_place: true,
                    });
                }
                match self.rotate.queue.on_save_succeeded(result.save_id) {
                    RotateCompleteOutcome::Ignored => Task::none(),
                    RotateCompleteOutcome::StartNext(next_job) => {
                        self.spawn_pdf_rotate_save(next_job)
                    }
                    RotateCompleteOutcome::Settled { net_turns, .. } => self
                        .finish_settled_pdf_rotation(
                            &result.path,
                            result.generation,
                            result.page_index,
                            net_turns,
                        ),
                }
            }
            Err(err) => {
                let Some(fail) = self.rotate.queue.on_save_failed(result.save_id) else {
                    return Task::none();
                };
                self.rotate.save_progress = None;
                self.rotate.after_flush = None;
                let restore_task = self.apply_pdf_rotate_preview(fail.persisted_turns);
                self.rotate.pdf_preview = None;
                if fail.persisted_turns != 0
                    && let Some(undo) = self.rotate.batch_disk_undo.take()
                {
                    self.compress.push_disk_undo(undo);
                } else {
                    self.rotate.batch_disk_undo = None;
                }
                self.reopen_pdf_handle_silently();
                if err == PdfEditError::Encrypted {
                    self.notify_toast(ToastNotice::new(
                        NotificationCategory::Editing,
                        ToastTone::Info,
                        t!("edit.rotate_blocked_pdf_encrypted"),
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
                restore_task
            }
        }
    }
}
