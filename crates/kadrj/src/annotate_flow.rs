//! Interactive drawing & highlighting controller for `KadrjApp` (photos and PDF pages).

pub(crate) mod overlay;
pub(crate) mod popover;
pub(crate) mod save;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use iced::Task;
use kadrj_platform::{AnnotateThicknessPref, AnnotateToolPref, AnnotateUnsavedBehavior};
use kadrj_ui::IconName;
use kadrj_viewer::{
    AnnotateThickness, AnnotateTool, AnnotationSession, StrokeStyle, normalize_annotate_color,
};
use rust_i18n::t;

use crate::app::{KadrjApp, Message};
use crate::edit_flow::PendingUnsavedAction;
use crate::overlays::{ActiveMediaClass, active_media_class};
use crate::progress::ActiveProgress;

pub(crate) use self::overlay::{ImageAnnotateOverlayCanvas, draw_annotation_strokes_for_page};
pub(crate) use self::popover::{view_floating_annotate_popover, view_global_annotate_popover};
pub use self::save::PdfAnnotateSaveResult;

const POPOVER_CLOSE_GRACE_MS: u64 = 180;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnnotatePopoverAnchor {
    Floating,
    BottomBar,
    Fullscreen,
}

#[derive(Debug, Clone)]
pub enum AnnotateMessage {
    HoverButton(AnnotatePopoverAnchor, bool),
    HoverPopover(bool),
    SelectTool(AnnotateToolPref),
    SelectColor(String),
    SelectThickness(AnnotateThicknessPref),
    Undo,
    Clear,
    ToggleRememberChoice,
    UnsavedChoose(AnnotateUnsavedBehavior),
    UnsavedCancel,
    PdfSaveAsPicked(u64, Option<PathBuf>),
    PdfSaveCompleted(PdfAnnotateSaveResult),
}

#[derive(Debug, Default)]
pub(crate) struct AnnotateState {
    pub(crate) active: bool,
    pub(crate) session: AnnotationSession,
    pub(crate) popover_anchor: Option<AnnotatePopoverAnchor>,
    btn_hovered: bool,
    popover_hovered: bool,
    popover_close_due: Option<Instant>,
    pub(crate) saving: bool,
    pub(crate) save_progress: Option<ActiveProgress>,
    pub(crate) dialog_generation: Option<u64>,
    pub(crate) pending_unsaved: Option<PendingUnsavedAction>,
    pub(crate) remember_choice: bool,
}

impl AnnotateState {
    pub(crate) const fn is_busy(&self) -> bool {
        self.saving || self.dialog_generation.is_some()
    }

    pub(crate) const fn popover_open(&self) -> bool {
        self.popover_anchor.is_some()
    }

    pub(crate) const fn has_pending_timer(&self) -> bool {
        self.popover_close_due.is_some()
    }

    pub(crate) fn close_popover(&mut self) {
        self.popover_anchor = None;
        self.btn_hovered = false;
        self.popover_hovered = false;
        self.popover_close_due = None;
    }
}

const fn tool_from_pref(pref: AnnotateToolPref) -> AnnotateTool {
    match pref {
        AnnotateToolPref::Pen => AnnotateTool::Pen,
        AnnotateToolPref::Highlighter => AnnotateTool::Highlighter,
        AnnotateToolPref::Eraser => AnnotateTool::Eraser,
    }
}

const fn thickness_from_pref(pref: AnnotateThicknessPref) -> AnnotateThickness {
    match pref {
        AnnotateThicknessPref::Thin => AnnotateThickness::Thin,
        AnnotateThicknessPref::Medium => AnnotateThickness::Medium,
        AnnotateThicknessPref::Thick => AnnotateThickness::Thick,
    }
}

impl KadrjApp {
    pub(crate) fn active_annotate_tool(&self) -> Option<AnnotateTool> {
        self.annotate
            .active
            .then(|| tool_from_pref(self.config.viewer.annotate_tool))
    }

    pub(crate) fn annotate_button_icon(&self) -> IconName {
        if !self.annotate.active {
            return IconName::Pen;
        }
        match self.config.viewer.annotate_tool {
            AnnotateToolPref::Pen => IconName::Pen,
            AnnotateToolPref::Highlighter => IconName::Highlighter,
            AnnotateToolPref::Eraser => IconName::Eraser,
        }
    }

    pub(crate) const fn is_annotate_active(&self) -> bool {
        self.annotate.active
    }

    pub(crate) fn has_unsaved_annotations(&self) -> bool {
        self.annotate.session.is_dirty()
    }

    pub(crate) fn deactivate_annotate_mode(&mut self) {
        self.annotate.active = false;
        self.annotate.close_popover();
    }

    pub(crate) fn reset_annotations(&mut self) {
        self.annotate.active = false;
        self.annotate.close_popover();
        self.annotate.session.reset();
        self.annotate.pending_unsaved = None;
        self.annotate.remember_choice = false;
    }

    fn activate_annotate_mode(&mut self) {
        if self.annotate.active
            || self.is_non_rotate_save_busy()
            || active_media_class(self) == ActiveMediaClass::Empty
        {
            return;
        }
        if self.is_editing_tool_active() || self.is_compress_panel_open() {
            if self.has_pending_tool_changes() || self.has_pending_compress_changes() {
                return;
            }
            self.edit.active_tool = None;
            self.compress.close_panel();
            self.maybe_restore_sidebar_after_edit();
        }
        self.pdf_sign.close_panel();
        self.pdf_sign.inspect.hovered_index = None;
        self.pdf_tools.clear_selection();
        self.pdf_tools.text_tool_active = false;
        self.annotate.active = true;
    }

    pub(crate) fn toggle_annotate_mode(&mut self) -> Task<Message> {
        if self.is_non_rotate_save_busy() || active_media_class(self) == ActiveMediaClass::Empty {
            return Task::none();
        }
        if self.annotate.active {
            self.deactivate_annotate_mode();
            return Task::none();
        }
        if (self.is_editing_tool_active() || self.is_compress_panel_open())
            && (self.has_pending_tool_changes() || self.has_pending_compress_changes())
        {
            return self.request_exit_edit_mode();
        }
        self.activate_annotate_mode();
        Task::none()
    }

    fn schedule_annotate_popover_close(&mut self) {
        if self.annotate.popover_anchor.is_some()
            && !self.annotate.btn_hovered
            && !self.annotate.popover_hovered
        {
            self.annotate.popover_close_due =
                Some(Instant::now() + Duration::from_millis(POPOVER_CLOSE_GRACE_MS));
        }
    }

    pub(crate) fn advance_annotate_popover_timer(&mut self, now: Instant) {
        if let Some(due) = self.annotate.popover_close_due
            && now >= due
        {
            self.annotate.popover_close_due = None;
            if !self.annotate.btn_hovered && !self.annotate.popover_hovered {
                self.annotate.close_popover();
            }
        }
    }

    pub(crate) fn intercept_unsaved_annotations(
        &mut self,
        action: PendingUnsavedAction,
    ) -> Option<Task<Message>> {
        if !self.has_unsaved_annotations() {
            return None;
        }
        match self.config.viewer.annotate_unsaved_behavior {
            AnnotateUnsavedBehavior::Ask => {
                self.annotate.close_popover();
                self.annotate.pending_unsaved = Some(action);
                self.annotate.remember_choice = false;
                Some(Task::none())
            }
            AnnotateUnsavedBehavior::Discard => {
                self.reset_annotations();
                None
            }
            choice @ (AnnotateUnsavedBehavior::Save | AnnotateUnsavedBehavior::SaveAs) => {
                Some(self.execute_annotate_unsaved_choice(action, choice))
            }
        }
    }

    fn execute_annotate_unsaved_choice(
        &mut self,
        action: PendingUnsavedAction,
        choice: AnnotateUnsavedBehavior,
    ) -> Task<Message> {
        match choice {
            AnnotateUnsavedBehavior::Discard => {
                self.reset_annotations();
                self.execute_pending_unsaved(action)
            }
            AnnotateUnsavedBehavior::Save => {
                self.edit.after_save_action = Some(action);
                self.handle_save_overwrite()
            }
            AnnotateUnsavedBehavior::SaveAs => {
                self.edit.after_save_action = Some(action);
                self.handle_save_as_dialog()
            }
            AnnotateUnsavedBehavior::Ask => Task::none(),
        }
    }

    pub(crate) fn confirm_annotate_unsaved(
        &mut self,
        choice: AnnotateUnsavedBehavior,
    ) -> Task<Message> {
        let Some(action) = self.annotate.pending_unsaved.take() else {
            return Task::none();
        };
        let remember = std::mem::take(&mut self.annotate.remember_choice);
        if remember && choice != AnnotateUnsavedBehavior::Ask {
            self.config.viewer.annotate_unsaved_behavior = choice;
            self.persist();
        }
        self.execute_annotate_unsaved_choice(action, choice)
    }

    pub(crate) fn cancel_annotate_unsaved_prompt(&mut self) {
        self.annotate.pending_unsaved = None;
        self.annotate.remember_choice = false;
        self.edit.after_save_action = None;
        self.sync_page_input();
    }

    pub(crate) fn handle_annotate_message(&mut self, msg: AnnotateMessage) -> Task<Message> {
        match msg {
            AnnotateMessage::HoverButton(anchor, hovered) => {
                self.annotate.btn_hovered = hovered;
                if hovered {
                    self.annotate.popover_close_due = None;
                    if anchor == AnnotatePopoverAnchor::Fullscreen {
                        self.last_pointer_move = Instant::now();
                    }
                    if self.floating_drag.is_none()
                        && !self.settings_open
                        && active_media_class(self) != ActiveMediaClass::Empty
                    {
                        self.annotate.popover_anchor = Some(anchor);
                    }
                } else {
                    self.schedule_annotate_popover_close();
                }
            }
            AnnotateMessage::HoverPopover(hovered) => {
                self.annotate.popover_hovered = hovered;
                if hovered {
                    self.annotate.popover_close_due = None;
                    if self.fullscreen {
                        self.last_pointer_move = Instant::now();
                    }
                } else {
                    self.schedule_annotate_popover_close();
                }
            }
            AnnotateMessage::SelectTool(tool) => {
                self.config.viewer.annotate_tool = tool;
                self.persist();
                self.activate_annotate_mode();
            }
            AnnotateMessage::SelectColor(hex) => {
                let (norm, _) = normalize_annotate_color(&hex);
                self.config.viewer.annotate_color_hex = norm;
                if self.config.viewer.annotate_tool == AnnotateToolPref::Eraser {
                    self.config.viewer.annotate_tool = AnnotateToolPref::Pen;
                }
                self.persist();
                self.activate_annotate_mode();
            }
            AnnotateMessage::SelectThickness(thickness) => {
                self.config.viewer.annotate_thickness = thickness;
                self.persist();
                self.activate_annotate_mode();
            }
            AnnotateMessage::Undo => {
                let _ = self.try_annotate_undo();
            }
            AnnotateMessage::Clear => {
                let _ = self.annotate.session.clear_all();
            }
            AnnotateMessage::ToggleRememberChoice => {
                self.annotate.remember_choice = !self.annotate.remember_choice;
            }
            AnnotateMessage::UnsavedChoose(choice) => {
                return self.confirm_annotate_unsaved(choice);
            }
            AnnotateMessage::UnsavedCancel => {
                self.cancel_annotate_unsaved_prompt();
            }
            AnnotateMessage::PdfSaveAsPicked(gen_id, picked) => {
                return self.handle_pdf_annotate_save_as_picked(gen_id, picked);
            }
            AnnotateMessage::PdfSaveCompleted(res) => {
                return self.handle_pdf_annotate_save_completed(res);
            }
        }
        Task::none()
    }

    fn annotate_surface_aspect(&self, page_index: usize) -> f32 {
        if let Some(info) = &self.pdf_info
            && let Some(metric) = info.pages.get(page_index)
        {
            return metric.width_pt / metric.height_pt.max(1.0);
        }
        self.active_rgba
            .as_ref()
            .map_or(1.0, |frame| frame.width as f32 / frame.height.max(1) as f32)
    }

    pub(crate) fn handle_annotate_start(&mut self, page_index: usize, norm_x: f32, norm_y: f32) {
        self.annotate.close_popover();
        let Some(tool) = self.active_annotate_tool() else {
            return;
        };
        let thickness = thickness_from_pref(self.config.viewer.annotate_thickness);
        match tool {
            AnnotateTool::Pen => {
                let (_, rgb) = normalize_annotate_color(&self.config.viewer.annotate_color_hex);
                self.annotate.session.begin_stroke(
                    page_index,
                    StrokeStyle::Pen,
                    rgb,
                    thickness,
                    (norm_x, norm_y),
                );
            }
            AnnotateTool::Highlighter => {
                let (_, rgb) = normalize_annotate_color(&self.config.viewer.annotate_color_hex);
                self.annotate.session.begin_stroke(
                    page_index,
                    StrokeStyle::Highlighter,
                    rgb,
                    thickness,
                    (norm_x, norm_y),
                );
            }
            AnnotateTool::Eraser => {
                let _ = self.annotate.session.erase_at(
                    page_index,
                    (norm_x, norm_y),
                    thickness.eraser_radius_ratio(),
                );
            }
        }
    }

    pub(crate) fn handle_annotate_move(&mut self, page_index: usize, norm_x: f32, norm_y: f32) {
        let Some(tool) = self.active_annotate_tool() else {
            return;
        };
        let thickness = thickness_from_pref(self.config.viewer.annotate_thickness);
        if tool == AnnotateTool::Eraser {
            let _ = self.annotate.session.erase_at(
                page_index,
                (norm_x, norm_y),
                thickness.eraser_radius_ratio(),
            );
            return;
        }
        let aspect = self.annotate_surface_aspect(page_index);
        let _ = self.annotate.session.update_stroke(
            (norm_x, norm_y),
            self.held_modifiers.shift,
            aspect,
        );
    }

    pub(crate) fn handle_annotate_end(&mut self) {
        let _ = self.annotate.session.finish_stroke();
        let _ = self.annotate.session.finish_erase();
    }

    pub(crate) fn try_annotate_undo(&mut self) -> bool {
        if self.has_pending_tool_changes()
            || self.has_pending_compress_changes()
            || !self.annotate.session.can_undo()
        {
            return false;
        }
        if self.annotate.session.undo() {
            self.show_osd(t!("edit.undone"));
            true
        } else {
            false
        }
    }

    pub(crate) fn try_annotate_redo(&mut self) -> bool {
        if self.has_pending_tool_changes()
            || self.has_pending_compress_changes()
            || !self.annotate.session.can_redo()
        {
            return false;
        }
        if self.annotate.session.redo() {
            self.show_osd(t!("edit.redone"));
            true
        } else {
            false
        }
    }
}
