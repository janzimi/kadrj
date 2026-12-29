//! Unified extensible delete flow for single files, multi-page TIFF documents, and PDFs.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::Instant;

use iced::alignment::{Horizontal, Vertical};
use iced::widget::image::Handle as ImageHandle;
use iced::widget::{Column, Space, button, container, row, text};
use iced::{Background, Border, Color, Element, Length, Padding, Task};
use kadrj_platform::{NotificationCategory, move_to_trash};
use kadrj_ui::{ButtonTone, IconName, ToastTone, UiTheme, action_button, icon, modal_dialog};
use kadrj_viewer::{
    DecodedMedia, FolderWatcher, LazyTiffDocument, RgbaFrame, SaveError, TargetPage,
    TiffPageSaveOutcome, WatchPauseGuard, delete_tiff_page_with_progress, read_properties,
};
use rust_i18n::t;

use crate::app::{KadrjApp, Message, PendingImageZoom};
use crate::notifications::ToastNotice;
use crate::progress::{ActiveProgress, ProgressKind};
use crate::rotate_flow::AfterRotateFlush;
use crate::thumb_worker::{MAX_FILE_THUMB_SIDE, downscale_rgba};
use crate::undo_snapshot::{DiskReplaceUndo, UndoSnapshot, snapshot_original_for_undo_cancellable};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DeleteTargetKind {
    SingleFile,
    MultiPageTiff {
        page_index: usize,
        page_count: usize,
    },
    MultiPagePdf {
        page_count: usize,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DeleteEnterAction {
    WholeFile,
    TiffPage,
}

impl DeleteTargetKind {
    #[must_use]
    pub(crate) const fn should_show_dialog(self, confirm_delete_to_trash: bool) -> bool {
        match self {
            Self::MultiPageTiff { .. } => true,
            Self::SingleFile | Self::MultiPagePdf { .. } => confirm_delete_to_trash,
        }
    }

    #[must_use]
    pub(crate) const fn shows_dont_ask_checkbox(self) -> bool {
        match self {
            Self::MultiPageTiff { .. } => false,
            Self::SingleFile | Self::MultiPagePdf { .. } => true,
        }
    }

    #[must_use]
    pub(crate) const fn enter_action(self) -> DeleteEnterAction {
        match self {
            Self::MultiPageTiff { .. } => DeleteEnterAction::TiffPage,
            Self::SingleFile | Self::MultiPagePdf { .. } => DeleteEnterAction::WholeFile,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct PendingDeleteConfirm {
    pub(crate) file_name: String,
    pub(crate) target: DeleteTargetKind,
    pub(crate) dont_ask_again: bool,
}

impl PendingDeleteConfirm {
    #[must_use]
    pub(crate) const fn shows_dont_ask_checkbox(&self) -> bool {
        self.target.shows_dont_ask_checkbox()
    }
}

#[derive(Debug, Default)]
pub(crate) struct DeletePageState {
    pub(crate) active: bool,
    pub(crate) progress: Option<ActiveProgress>,
}

#[derive(Debug, Clone)]
pub(crate) enum TiffPostDelete {
    MultiPage(LazyTiffDocument),
    SinglePage(RgbaFrame),
    FallbackReload,
}

#[derive(Debug, Clone)]
pub struct TiffPageDeleteResult {
    pub generation: u64,
    pub deleted_page: usize,
    pub outcome: Result<TiffPageSaveOutcome, SaveError>,
    pub undo_snapshot: Option<UndoSnapshot>,
    pub file_thumb: Option<RgbaFrame>,
    pub post_delete: TiffPostDelete,
}

struct TiffDeleteBgJob {
    generation: u64,
    target_path: PathBuf,
    doc: LazyTiffDocument,
    page_index: usize,
    replacement_first: Option<RgbaFrame>,
    backup_original_to_trash: bool,
    pause_guard: Option<WatchPauseGuard>,
    percent: Arc<AtomicU8>,
    cancel: Arc<AtomicBool>,
}

fn next_page_after_delete(deleted_page: usize, remaining_count: usize) -> usize {
    deleted_page.min(remaining_count.saturating_sub(1))
}

fn shift_page_map_after_delete<T>(map: &mut HashMap<usize, T>, deleted_page: usize) {
    let prev = std::mem::take(map);
    for (idx, item) in prev {
        if idx < deleted_page {
            map.insert(idx, item);
        } else if idx > deleted_page {
            map.insert(idx - 1, item);
        }
    }
}

fn execute_tiff_page_delete_bg(job: TiffDeleteBgJob) -> TiffPageDeleteResult {
    let (undo_snapshot, outcome) = if job.cancel.load(Ordering::Relaxed) {
        (None, Err(SaveError::Cancelled))
    } else {
        let undo = snapshot_original_for_undo_cancellable(&job.target_path, &job.cancel);
        if job.cancel.load(Ordering::Relaxed) {
            (None, Err(SaveError::Cancelled))
        } else {
            let res = delete_tiff_page_with_progress(
                &job.target_path,
                job.page_index,
                job.backup_original_to_trash,
                &job.cancel,
                |pct| job.percent.store(pct, Ordering::Relaxed),
            );
            (undo, res)
        }
    };

    let (file_thumb, post_delete) = match &outcome {
        Ok(save_out) if save_out.page_count > 1 => {
            match job
                .doc
                .reindex_after_page_delete(job.page_index, job.replacement_first)
            {
                Ok(new_doc) => {
                    let thumb = (job.page_index == 0)
                        .then(|| downscale_rgba(new_doc.first_page(), MAX_FILE_THUMB_SIDE));
                    (thumb, TiffPostDelete::MultiPage(new_doc))
                }
                Err(_) => (None, TiffPostDelete::FallbackReload),
            }
        }
        Ok(save_out) if save_out.page_count == 1 => {
            let remaining = if job.page_index == 1 {
                Ok(job.doc.first_page().clone())
            } else if let Some(ready) = job.replacement_first {
                Ok(ready)
            } else {
                LazyTiffDocument::decode_first_page(&job.target_path)
            };
            match remaining {
                Ok(frame) => {
                    let thumb =
                        (job.page_index == 0).then(|| downscale_rgba(&frame, MAX_FILE_THUMB_SIDE));
                    (thumb, TiffPostDelete::SinglePage(frame))
                }
                Err(_) => (None, TiffPostDelete::FallbackReload),
            }
        }
        _ => (None, TiffPostDelete::FallbackReload),
    };

    drop(job.pause_guard);
    TiffPageDeleteResult {
        generation: job.generation,
        deleted_page: job.page_index,
        outcome,
        undo_snapshot,
        file_thumb,
        post_delete,
    }
}

fn format_page_deleted_body(
    deleted_page: usize,
    remaining_pages: usize,
    has_undo: bool,
    backed_up_original: bool,
    show_hints: bool,
) -> String {
    let mut body = format!(
        "{} {} ({}: {remaining_pages})",
        t!("delete.page_deleted_page"),
        deleted_page + 1,
        t!("delete.page_deleted_left"),
    );
    if has_undo && show_hints {
        body.push_str(" · ");
        body.push_str(&t!("delete.page_deleted_undo_hint"));
    } else if backed_up_original {
        body.push_str(" · ");
        body.push_str(&t!("delete.page_deleted_backup_hint"));
    }
    body
}

impl KadrjApp {
    fn detect_delete_target(&self) -> DeleteTargetKind {
        if self.is_pdf_active() {
            let pages = self.total_pages();
            if pages > 1 {
                return DeleteTargetKind::MultiPagePdf { page_count: pages };
            }
            return DeleteTargetKind::SingleFile;
        }
        if let Some(DecodedMedia::MultiPageTiff(doc)) = self.active_media.as_deref()
            && doc.page_count() > 1
        {
            return DeleteTargetKind::MultiPageTiff {
                page_index: self.current_page.min(doc.page_count().saturating_sub(1)),
                page_count: doc.page_count(),
            };
        }
        DeleteTargetKind::SingleFile
    }

    pub(crate) fn request_delete_active_to_trash(&mut self) -> Task<Message> {
        if self.is_non_rotate_save_busy() || self.pending_delete_confirm.is_some() {
            return Task::none();
        }
        let Some(path) = self.active_path.as_deref() else {
            return Task::none();
        };
        let target = self.detect_delete_target();
        if !target.should_show_dialog(self.config.viewer.confirm_delete_to_trash) {
            return self.delete_active_to_trash();
        }
        let file_name = path
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        self.pending_delete_confirm = Some(PendingDeleteConfirm {
            file_name,
            target,
            dont_ask_again: false,
        });
        Task::none()
    }

    pub(crate) fn handle_delete_dialog_enter(&mut self) -> Task<Message> {
        let Some(target) = self.pending_delete_confirm.as_ref().map(|p| p.target) else {
            return Task::none();
        };
        match target.enter_action() {
            DeleteEnterAction::WholeFile => self.confirm_delete_to_trash(),
            DeleteEnterAction::TiffPage => self.confirm_delete_tiff_page(),
        }
    }

    pub(crate) fn confirm_delete_to_trash(&mut self) -> Task<Message> {
        let Some(pending) = self.pending_delete_confirm.take() else {
            return Task::none();
        };
        if pending.dont_ask_again
            && pending.shows_dont_ask_checkbox()
            && self.config.viewer.confirm_delete_to_trash
        {
            self.config.viewer.confirm_delete_to_trash = false;
            self.persist();
        }
        self.delete_active_to_trash()
    }

    pub(crate) fn confirm_delete_tiff_page(&mut self) -> Task<Message> {
        let Some(pending) = self.pending_delete_confirm.take() else {
            return Task::none();
        };
        let DeleteTargetKind::MultiPageTiff { page_index, .. } = pending.target else {
            return Task::none();
        };
        self.start_delete_tiff_page(page_index)
    }

    pub(crate) fn start_delete_tiff_page(&mut self, page_index: usize) -> Task<Message> {
        if self.is_non_rotate_save_busy() {
            return Task::none();
        }
        let (Some(target_path), Some(doc)) = (self.active_path.clone(), self.active_tiff_doc())
        else {
            return Task::none();
        };
        if doc.page_count() <= 1 || page_index >= doc.page_count() {
            return Task::none();
        }
        if self.rotate.is_saving()
            && let Some(task) =
                self.flush_rotation_before(AfterRotateFlush::DeleteTiffPage { page_index })
        {
            return task;
        }

        let replacement_first = if page_index == 0 {
            self.tiff.cache.get_cached(self.media_generation, 1)
        } else {
            None
        };
        let generation = self.media_generation;
        let pause_guard = self.watcher.as_ref().map(FolderWatcher::pause);
        self.edit.last_self_saved = Some((target_path.clone(), Instant::now()));
        let progress = ActiveProgress::start(ProgressKind::Deleting);
        let percent = Arc::clone(&progress.percent);
        let cancel = Arc::clone(&progress.cancel_flag);
        self.delete_page.active = true;
        self.delete_page.progress = Some(progress);

        let job = TiffDeleteBgJob {
            generation,
            target_path,
            doc,
            page_index,
            replacement_first,
            backup_original_to_trash: self.config.viewer.backup_original_to_trash,
            pause_guard,
            percent,
            cancel,
        };
        Task::perform(
            async move { execute_tiff_page_delete_bg(job) },
            Message::TiffPageDeleteCompleted,
        )
    }

    fn apply_tiff_page_delete_ok(
        &mut self,
        save_out: TiffPageSaveOutcome,
        deleted_page: usize,
        generation: u64,
        post_delete: TiffPostDelete,
    ) -> Task<Message> {
        let props_path = save_out.path.clone();
        let props_task = Task::perform(
            async move { read_properties(&props_path).ok() },
            move |props| Message::PropertiesLoaded { generation, props },
        );
        match post_delete {
            TiffPostDelete::MultiPage(new_doc) => {
                let next_page = next_page_after_delete(deleted_page, new_doc.page_count().max(1));
                self.current_page = next_page;
                self.active_media = Some(Arc::new(DecodedMedia::MultiPageTiff(new_doc.clone())));
                self.tiff.cache.update_document_after_page_delete(
                    self.media_generation,
                    new_doc.clone(),
                    deleted_page,
                    next_page,
                );
                shift_page_map_after_delete(&mut self.tiff_thumbs, deleted_page);
                if deleted_page == 0 {
                    self.insert_tiff_thumb_ready(0, new_doc.first_thumb());
                }
                self.file_thumb_worker.reset_tiff_pages();
                self.sync_page_input();
                self.sync_tiff_page_thumbs();
                let scroll_task = self.ensure_filmstrip_item_visible(true);
                let frame_task = if let Some(cached) =
                    self.tiff.cache.get_cached(self.media_generation, next_page)
                {
                    self.commit_tiff_page_frame(cached)
                } else {
                    self.frame_state.clear_pending_image();
                    self.is_loading = true;
                    Task::none()
                };
                Task::batch([scroll_task, frame_task, props_task])
            }
            TiffPostDelete::SinglePage(remaining_frame) => {
                self.current_page = 0;
                self.tiff.cache.close_document();
                self.tiff.pending_state = None;
                self.tiff_thumbs.clear();
                self.file_thumb_worker.reset_tiff_pages();
                self.active_media = Some(Arc::new(DecodedMedia::Static(remaining_frame.clone())));
                self.apply_filmstrip_auto_visibility(false);
                let scroll_task = self.ensure_filmstrip_item_visible(true);
                let frame_task = self.schedule_frame_commit(
                    remaining_frame.clone(),
                    remaining_frame,
                    PendingImageZoom::KeepIfSameDims,
                    false,
                    false,
                );
                Task::batch([scroll_task, frame_task, props_task])
            }
            TiffPostDelete::FallbackReload => {
                let next_page = next_page_after_delete(deleted_page, save_out.page_count.max(1));
                self.begin_load_file(save_out.path, TargetPage::Exact(next_page))
            }
        }
    }

    pub(crate) fn handle_tiff_page_delete_completed(
        &mut self,
        result: TiffPageDeleteResult,
    ) -> Task<Message> {
        self.delete_page.active = false;
        self.delete_page.progress = None;
        match result.outcome {
            Ok(save_out) => {
                self.preloader.invalidate_path(&save_out.path);
                self.edit.last_self_saved = Some((save_out.path.clone(), Instant::now()));
                let has_undo = result.undo_snapshot.is_some();
                if let Some(snapshot) = result.undo_snapshot {
                    self.compress.push_disk_undo(DiskReplaceUndo {
                        active_path: save_out.path.clone(),
                        original_path: save_out.path.clone(),
                        snapshot,
                        replaced_in_place: true,
                    });
                }
                if let Some(thumb) = result.file_thumb {
                    self.file_thumbs.insert(
                        save_out.path.clone(),
                        ImageHandle::from_rgba(thumb.width, thumb.height, thumb.into_pixels_vec()),
                    );
                } else if result.deleted_page == 0 {
                    self.file_thumb_worker.refresh(&save_out.path);
                }
                let body = format_page_deleted_body(
                    result.deleted_page,
                    save_out.page_count,
                    has_undo,
                    save_out.backed_up_original,
                    self.config.show_hints,
                );
                self.notify_toast(
                    ToastNotice::new(
                        NotificationCategory::Deletion,
                        ToastTone::Danger,
                        t!("delete.page_deleted_title"),
                    )
                    .with_body(body)
                    .background(),
                );
                if result.generation != self.media_generation {
                    return Task::none();
                }
                self.edit.active_tool = None;
                self.compress.close_panel();
                self.edit.pending_reopen_mode = None;
                self.maybe_restore_sidebar_after_edit();
                self.edit.history.clear();
                self.rotate.reset();
                self.apply_tiff_page_delete_ok(
                    save_out,
                    result.deleted_page,
                    result.generation,
                    result.post_delete,
                )
            }
            Err(SaveError::Cancelled) => Task::none(),
            Err(err) => {
                self.notify_toast(
                    ToastNotice::new(
                        NotificationCategory::Alerts,
                        ToastTone::Danger,
                        t!("delete.page_delete_failed"),
                    )
                    .with_body(err.to_string())
                    .background(),
                );
                Task::none()
            }
        }
    }

    pub(crate) fn delete_active_to_trash(&mut self) -> Task<Message> {
        if self.is_non_rotate_save_busy() {
            return Task::none();
        }
        let Some(path) = self.active_path.clone() else {
            return Task::none();
        };
        if self.rotate.is_saving()
            && let Some(task) = self.flush_rotation_before(AfterRotateFlush::DeleteToTrash)
        {
            return task;
        }
        let was_pdf = self.is_pdf_active();
        if was_pdf {
            self.pdf_cache.close_document();
        }
        let _pause = self.watcher.as_ref().map(FolderWatcher::pause);
        if let Err(err) = move_to_trash(&path) {
            if was_pdf {
                self.reopen_pdf_handle_silently();
            }
            self.show_toast(ToastTone::Danger, err.to_string(), None);
            return Task::none();
        }
        self.rotate.reset();
        self.edit.history.clear();
        self.file_states.remove(&path);
        self.file_thumbs.remove(&path);
        self.compress.clear_disk_undo_for_path(&path);
        self.preloader.invalidate_path(&path);
        let _ = self.catalog.remove_current();
        let deleted_name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        self.notify_toast(
            ToastNotice::new(
                NotificationCategory::Deletion,
                ToastTone::Danger,
                t!("msg.moved_to_trash"),
            )
            .with_body_opt(deleted_name),
        );
        if let Some(next_entry) = self.catalog.current() {
            let next_path = next_entry.path.clone();
            return self.begin_load_file(next_path, TargetPage::First);
        }
        self.clear_viewer_after_empty_catalog();
        Task::none()
    }
}

fn delete_dont_ask_checkbox<'a>(ui: &UiTheme, checked: bool) -> Element<'a, Message> {
    let box_side = ui.tokens.scaled(16.0);
    let box_radius = ui.tokens.radius.xs;
    let box_bg = if checked {
        ui.palette.accent.to_iced()
    } else {
        ui.palette.surface_sunken.to_iced()
    };
    let box_border = if checked {
        ui.palette.accent_border.to_iced()
    } else {
        ui.palette.border_strong.to_iced()
    };
    let check_fg = ui.palette.accent_text.to_iced();
    let hover_bg = ui.palette.surface_hover.to_iced();
    let label_fg = ui.palette.text_primary.to_iced();
    let btn_radius = ui.tokens.radius.sm;

    let mark: Element<'a, Message> = if checked {
        icon(IconName::Check, ui.tokens.scaled(11.0), check_fg).into()
    } else {
        Space::new().into()
    };
    let check_box = container(mark)
        .width(Length::Fixed(box_side))
        .height(Length::Fixed(box_side))
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .style(move |_| container::Style {
            background: Some(Background::Color(box_bg)),
            border: Border {
                color: box_border,
                width: 1.0,
                radius: box_radius.into(),
            },
            ..container::Style::default()
        });
    let line = row![
        check_box,
        text(t!("delete.dont_ask_again").into_owned())
            .size(ui.tokens.text.caption)
            .color(label_fg),
    ]
    .spacing(ui.tokens.spacing.sm)
    .align_y(Vertical::Center);

    button(line)
        .padding(Padding::from([4.0, 6.0]))
        .on_press(Message::ToggleDeleteDontAskAgain)
        .style(move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: Some(Background::Color(if hovered {
                    hover_bg
                } else {
                    Color::TRANSPARENT
                })),
                text_color: label_fg,
                border: Border {
                    radius: btn_radius.into(),
                    ..Border::default()
                },
                ..button::Style::default()
            }
        })
        .into()
}

fn view_tiff_delete_dialog<'a>(
    file_name: &str,
    page_index: usize,
    page_count: usize,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let page_num = page_index + 1;
    let body_text = format!(
        "{}: «{file_name}» ({} {page_num} {} {page_count})",
        t!("delete.tiff_body"),
        t!("delete.tiff_page_of"),
        t!("delete.tiff_of"),
    );
    let body = Column::new()
        .spacing(ui.tokens.spacing.sm)
        .push(
            text(body_text)
                .size(ui.tokens.text.body)
                .color(ui.palette.text_secondary.to_iced()),
        )
        .push(
            text(t!("delete.tiff_page_hint").into_owned())
                .size(ui.tokens.text.caption)
                .color(ui.palette.text_muted.to_iced()),
        );
    let page_btn_label = format!("{} {page_num}", t!("delete.tiff_delete_page"));
    let footer = row![
        action_button(
            ui,
            t!("delete.tiff_delete_file"),
            None,
            ButtonTone::Danger,
            Some(Message::ConfirmDeleteToTrash),
        ),
        action_button(
            ui,
            page_btn_label,
            Some(IconName::Trash),
            ButtonTone::Primary,
            Some(Message::ConfirmDeleteTiffPage),
        ),
    ]
    .spacing(ui.tokens.spacing.sm);

    modal_dialog(
        ui,
        t!("delete.tiff_title"),
        body,
        footer,
        Some((
            Message::CancelDeleteToTrash,
            t!("edit.unsaved_cancel").into_owned(),
        )),
    )
}

#[must_use]
pub(crate) fn view_delete_confirm_dialog<'a>(
    pending: &PendingDeleteConfirm,
    ui: &UiTheme,
) -> Element<'a, Message> {
    if let DeleteTargetKind::MultiPageTiff {
        page_index,
        page_count,
    } = pending.target
    {
        return view_tiff_delete_dialog(&pending.file_name, page_index, page_count, ui);
    }

    let body_text = format!("{}: «{}»?", t!("delete.confirm_body"), pending.file_name);
    let mut body = Column::new().spacing(ui.tokens.spacing.sm).push(
        text(body_text)
            .size(ui.tokens.text.body)
            .color(ui.palette.text_secondary.to_iced()),
    );
    if let DeleteTargetKind::MultiPagePdf { page_count } = pending.target {
        let note = format!(
            "{} ({page_count} {}).",
            t!("delete.confirm_multipage_note"),
            t!("delete.confirm_pages_unit"),
        );
        body = body.push(
            text(note)
                .size(ui.tokens.text.caption)
                .color(ui.palette.warning.to_iced()),
        );
    }
    body = body.push(delete_dont_ask_checkbox(ui, pending.dont_ask_again));

    let footer = row![
        action_button(
            ui,
            t!("edit.cancel"),
            None,
            ButtonTone::Secondary,
            Some(Message::CancelDeleteToTrash),
        ),
        action_button(
            ui,
            t!("delete.confirm_yes"),
            Some(IconName::Trash),
            ButtonTone::Danger,
            Some(Message::ConfirmDeleteToTrash),
        ),
    ]
    .spacing(ui.tokens.spacing.sm);

    modal_dialog(
        ui,
        t!("delete.confirm_title"),
        body,
        footer,
        Some((
            Message::CancelDeleteToTrash,
            t!("edit.unsaved_cancel").into_owned(),
        )),
    )
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{
        DeleteEnterAction, DeleteTargetKind, next_page_after_delete, shift_page_map_after_delete,
    };

    #[test]
    fn delete_dialog_policy_matches_single_pdf_and_multipage_tiff() {
        let single = DeleteTargetKind::SingleFile;
        assert!(single.should_show_dialog(true));
        assert!(!single.should_show_dialog(false));
        assert!(single.shows_dont_ask_checkbox());
        assert_eq!(single.enter_action(), DeleteEnterAction::WholeFile);

        let pdf = DeleteTargetKind::MultiPagePdf { page_count: 12 };
        assert!(pdf.should_show_dialog(true));
        assert!(!pdf.should_show_dialog(false));
        assert!(pdf.shows_dont_ask_checkbox());
        assert_eq!(pdf.enter_action(), DeleteEnterAction::WholeFile);

        let tiff = DeleteTargetKind::MultiPageTiff {
            page_index: 2,
            page_count: 5,
        };
        assert!(tiff.should_show_dialog(true));
        assert!(tiff.should_show_dialog(false));
        assert!(!tiff.shows_dont_ask_checkbox());
        assert_eq!(tiff.enter_action(), DeleteEnterAction::TiffPage);
    }

    #[test]
    fn shift_page_map_and_next_page_handle_first_middle_and_last_deletes() {
        let mut thumbs = HashMap::from([(0, "p0"), (1, "p1"), (2, "p2"), (3, "p3")]);
        shift_page_map_after_delete(&mut thumbs, 1);
        assert_eq!(thumbs.len(), 3);
        assert_eq!(thumbs.get(&0), Some(&"p0"));
        assert_eq!(thumbs.get(&1), Some(&"p2"));
        assert_eq!(thumbs.get(&2), Some(&"p3"));

        shift_page_map_after_delete(&mut thumbs, 0);
        assert_eq!(thumbs.len(), 2);
        assert_eq!(thumbs.get(&0), Some(&"p2"));
        assert_eq!(thumbs.get(&1), Some(&"p3"));

        shift_page_map_after_delete(&mut thumbs, 1);
        assert_eq!(thumbs.len(), 1);
        assert_eq!(thumbs.get(&0), Some(&"p2"));

        assert_eq!(next_page_after_delete(0, 3), 0);
        assert_eq!(next_page_after_delete(2, 2), 1);
        assert_eq!(next_page_after_delete(1, 1), 0);
    }
}
