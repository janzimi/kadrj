//! Window lifecycle, `Win32Chrome`, `AutoFit`, fullscreen transitions, global/canvas input,
//! and action dispatch for [`KadrjApp`].

#[cfg(not(windows))]
use std::process::Command;
use std::time::{Duration, Instant};

use iced::{Event, Point, Size, Task, keyboard, window};
use kadrj_platform::{
    BackdropMode, BottomBarStyle, FullscreenClickNav, PdfViewMode, PhysicalRect,
    WindowBehaviorMode, always_on_top_supported, capture_window_placement, query_monitors,
};
use kadrj_ui::ToastTone;
use kadrj_viewer::{
    ActionId, Binding, DEFAULT_ZOOM_STEP, EditOp, ImageFitter, InputMode, Modifiers, MouseButton,
    MouseInput, PhysicalKey, ReservedSpace, ToolActionId, ViewportSize, ZoomMode,
};
use rust_i18n::t;

use crate::input::{map_modifiers, map_physical_key};
use crate::top_bar::top_bar_chrome_metrics;
use crate::viewer_canvas::{CanvasEvent, EdgeHoverZone};

use super::pdf::PDF_ZOOM_DEBOUNCE_MS;
use super::types::{FullscreenReturnState, PopoverKind};
use super::{KadrjApp, Message, PDF_RESERVED};

const PDF_WHEEL_LINE_PX: f32 = 120.0;
const PDF_KEY_SCROLL_PX: f32 = 120.0;
const PDF_TOUCHPAD_GAIN: f32 = if cfg!(target_os = "linux") { 3.0 } else { 1.0 };
const WHEEL_PAGE_ACCUM_RESET_MS: u64 = 350;
const WINDOW_PLACEMENT_DEBOUNCE_MS: u64 = 500;

pub(super) fn sync_linux_maximized_task(window_id: Option<window::Id>) -> Task<Message> {
    if cfg!(windows) {
        Task::none()
    } else {
        window_id.map_or_else(Task::none, |id| {
            window::is_maximized(id).map(Message::WindowMaximizedSynced)
        })
    }
}

pub(super) fn sync_window_scale_task(window_id: Option<window::Id>) -> Task<Message> {
    window_id.map_or_else(Task::none, |id| {
        window::scale_factor(id).map(Message::WindowScaleFactorSynced)
    })
}

fn filter_global_event(
    event: Event,
    status: iced::event::Status,
    include_cursor_move: bool,
    include_mouse_press: bool,
) -> Option<Message> {
    match event {
        Event::Window(
            window::Event::Resized(_)
            | window::Event::Moved(_)
            | window::Event::Focused
            | window::Event::Unfocused
            | window::Event::FileHovered(_)
            | window::Event::FilesHoveredLeft
            | window::Event::FileDropped(_)
            | window::Event::CloseRequested,
        )
        | Event::Mouse(
            iced::mouse::Event::CursorLeft
            | iced::mouse::Event::ButtonReleased(iced::mouse::Button::Left),
        )
        | Event::Keyboard(
            keyboard::Event::ModifiersChanged(_) | keyboard::Event::KeyReleased { .. },
        ) => Some(Message::GlobalEvent(event)),
        Event::Mouse(iced::mouse::Event::CursorMoved { .. }) if include_cursor_move => {
            Some(Message::GlobalEvent(event))
        }
        Event::Mouse(iced::mouse::Event::ButtonPressed(_)) if include_mouse_press => {
            Some(Message::GlobalEvent(event))
        }
        Event::Keyboard(keyboard::Event::KeyPressed { .. })
            if status != iced::event::Status::Captured =>
        {
            Some(Message::GlobalEvent(event))
        }
        _ => None,
    }
}

pub(super) fn listen_events_idle(
    event: Event,
    status: iced::event::Status,
    _id: window::Id,
) -> Option<Message> {
    filter_global_event(event, status, false, false)
}

pub(super) fn listen_events_menu_open(
    event: Event,
    status: iced::event::Status,
    _id: window::Id,
) -> Option<Message> {
    filter_global_event(event, status, false, true)
}

pub(super) fn listen_events_dragging(
    event: Event,
    status: iced::event::Status,
    _id: window::Id,
) -> Option<Message> {
    filter_global_event(event, status, true, false)
}

impl KadrjApp {
    fn chrome_reserved_space(&self) -> ReservedSpace {
        let ui = self.ui_theme();
        let top = f64::from(ui.tokens.scaled(36.0) + 1.0);
        let bottom = if self.config.ui_layout.bottom_bar_style == BottomBarStyle::Docked
            || self.edit_ui_mode
        {
            f64::from(ui.tokens.scaled(46.0) + 1.0)
        } else {
            0.0
        };
        let left = if self.filmstrip_visible {
            f64::from(
                ui.tokens
                    .scaled(f32::from(self.config.ui_layout.sidebar_width_px))
                    + 1.0,
            )
        } else {
            0.0
        };
        let right =
            if self.config.ui_layout.show_properties_panel && self.window_size.width >= 900.0 {
                f64::from(ui.tokens.scaled(274.0) + 1.0)
            } else {
                0.0
            };
        if self.is_pdf_active() {
            ReservedSpace::new(
                top + PDF_RESERVED.top,
                bottom + PDF_RESERVED.bottom,
                left + PDF_RESERVED.left,
                right + PDF_RESERVED.right,
            )
        } else {
            ReservedSpace::new(top, bottom, left, right)
        }
    }

    fn autofit_work_area_logical(&self) -> (u32, u32) {
        let monitors = query_monitors();
        let chosen = monitors
            .iter()
            .find(|mon| {
                let rect = mon.work_rect;
                let pos_horiz = i64::from(self.window_pos.0);
                let pos_vert = i64::from(self.window_pos.1);
                pos_horiz >= i64::from(rect.left)
                    && pos_horiz < rect.right()
                    && pos_vert >= i64::from(rect.top)
                    && pos_vert < rect.bottom()
            })
            .or_else(|| monitors.iter().find(|mon| mon.is_primary))
            .or_else(|| monitors.first());
        let Some(mon) = chosen else {
            return (1600, 960);
        };
        let scale = if mon.scale_factor.is_finite() && mon.scale_factor > 0.25 {
            mon.scale_factor
        } else {
            1.0
        };
        let max_w = ((f64::from(mon.work_rect.width) / scale) * 0.94).round() as u32;
        let max_h = ((f64::from(mon.work_rect.height) / scale) * 0.94).round() as u32;
        (max_w.max(320), max_h.max(240))
    }

    pub(super) fn refresh_display_scale_factor(&mut self) {
        let monitors = query_monitors();
        let chosen = monitors
            .iter()
            .find(|mon| {
                let rect = mon.work_rect;
                let pos_horiz = i64::from(self.window_pos.0);
                let pos_vert = i64::from(self.window_pos.1);
                pos_horiz >= i64::from(rect.left)
                    && pos_horiz < rect.right()
                    && pos_vert >= i64::from(rect.top)
                    && pos_vert < rect.bottom()
            })
            .or_else(|| monitors.iter().find(|mon| mon.is_primary))
            .or_else(|| monitors.first());
        if let Some(mon) = chosen
            && mon.scale_factor.is_finite()
            && mon.scale_factor > 0.25
        {
            self.display_scale_factor = (mon.scale_factor as f32).clamp(1.0, 3.0);
        }
    }

    pub(super) fn handle_window_scale_synced(&mut self, scale: f32) -> Task<Message> {
        if !scale.is_finite() || scale <= 0.25 {
            return Task::none();
        }
        let clamped = scale.clamp(1.0, 3.0);
        if (clamped - self.display_scale_factor).abs() > 0.01 {
            self.display_scale_factor = clamped;
            if self.is_pdf_active() {
                return self.sync_pdf_visible_pages(true);
            }
            if self.tiff.active_is_tiff {
                return self.maybe_downscale_tiff();
            }
        }
        Task::none()
    }

    pub(super) fn maybe_autofit_window(&mut self, content_dims: (u32, u32)) -> Task<Message> {
        if self.config.viewer.window_behavior != WindowBehaviorMode::AutoFitImage
            || self.fullscreen
            || self.window_maximized
        {
            return Task::none();
        }
        let Some(id) = self.window_id else {
            self.pending_autofit_dims = Some(content_dims);
            return Task::none();
        };
        let reserved = self.chrome_reserved_space();
        let work_area = self.autofit_work_area_logical();
        let (target_w, target_h) = ImageFitter::new(content_dims.0, content_dims.1)
            .autofit_window_size(reserved, work_area, (320, 240));
        let width_diff = (target_w as f32 - self.window_size.width).abs();
        let height_diff = (target_h as f32 - self.window_size.height).abs();
        if width_diff <= 2.0 && height_diff <= 2.0 {
            return Task::none();
        }
        window::resize(id, Size::new(target_w as f32, target_h as f32))
    }

    pub(super) fn sync_win32_chrome(&mut self) {
        let ui = self.ui_theme();
        let metrics = top_bar_chrome_metrics(self, &ui);
        self.win_chrome.attach_or_update(metrics);
        self.win_max_hovered = self.win_chrome.is_max_hovered();
        if let Some(maximized) = self.win_chrome.is_maximized() {
            self.window_maximized = maximized;
        }
    }

    fn handle_nav_and_zoom_action(&mut self, action: ActionId) -> Option<Task<Message>> {
        let task = match action {
            ActionId::NextItem => self.step_navigation(1, false),
            ActionId::PrevItem => self.step_navigation(-1, false),
            ActionId::NextFile => self.step_navigation(1, true),
            ActionId::PrevFile => self.step_navigation(-1, true),
            ActionId::FirstItem => self.select_page(0),
            ActionId::LastItem => self.select_page(self.total_pages().saturating_sub(1)),
            ActionId::ZoomIn => self.apply_zoom_factor(DEFAULT_ZOOM_STEP, None),
            ActionId::ZoomOut => self.apply_zoom_factor(1.0 / DEFAULT_ZOOM_STEP, None),
            ActionId::ZoomResetFit => {
                if self.is_pdf_active() {
                    return Some(self.apply_pdf_zoom(None, true, |fitter, _, _| {
                        fitter.set_allow_upscale_on_fit(true);
                        fitter.set_fit_window();
                    }));
                }
                self.fitter
                    .set_allow_upscale_on_fit(self.image_fit_allows_upscale());
                self.fitter.set_fit_window();
                self.schedule_tiff_downscale();
                self.maybe_rerender_svg()
            }
            ActionId::ZoomActual100 => {
                if self.is_pdf_active() {
                    return Some(self.apply_pdf_zoom(None, true, ImageFitter::set_actual_size));
                }
                self.fitter
                    .set_actual_size(self.viewport_size, self.active_image_reserved_space());
                self.schedule_tiff_downscale();
                self.maybe_rerender_svg()
            }
            ActionId::ZoomFitWidth => {
                if self.is_pdf_active() {
                    return Some(
                        self.apply_pdf_zoom(None, true, |fitter, _, _| fitter.set_fit_width()),
                    );
                }
                self.fitter.set_fit_width();
                self.schedule_tiff_downscale();
                self.maybe_rerender_svg()
            }
            ActionId::ScrollUp => self.scroll_pdf_by(0.0, -PDF_KEY_SCROLL_PX),
            ActionId::ScrollDown => self.scroll_pdf_by(0.0, PDF_KEY_SCROLL_PX),
            ActionId::ScrollLeft => self.scroll_pdf_by(-PDF_KEY_SCROLL_PX, 0.0),
            ActionId::ScrollRight => self.scroll_pdf_by(PDF_KEY_SCROLL_PX, 0.0),
            _ => return None,
        };
        Some(task)
    }

    fn handle_tool_shortcut_action(&mut self, action: ActionId) -> Option<Task<Message>> {
        let tool = match action {
            ActionId::RotateLeft => ToolActionId::RotateLeft,
            ActionId::RotateRight => ToolActionId::RotateRight,
            ActionId::FlipHorizontal => ToolActionId::FlipHorizontal,
            ActionId::FlipVertical => ToolActionId::FlipVertical,
            ActionId::OpenCropHorizon => ToolActionId::CropAndHorizon,
            ActionId::OpenCompressResize => ToolActionId::CompressResize,
            ActionId::Print => ToolActionId::ContactSheet,
            ActionId::ToggleBatchMode => ToolActionId::BatchMode,
            _ => return None,
        };
        Some(self.run_tool_action(tool))
    }

    fn handle_escape_action(&mut self) -> Task<Message> {
        if self.is_progress_overlay_visible() {
            self.cancel_active_progress();
        } else if self.pdf_auth.prompt.is_some() {
            self.cancel_pdf_password_prompt();
        } else if self.pdf_sign.inspect.active_modal.take().is_some() {
            return Task::none();
        } else if self.pending_delete_confirm.is_some() {
            self.pending_delete_confirm = None;
        } else if self.edit.pending_unsaved.is_some() {
            self.cancel_unsaved_prompt();
        } else if self.pending_boundary_nav.is_some() {
            self.pending_boundary_nav = None;
        } else if self.settings_reset_confirm {
            self.settings_reset_confirm = false;
        } else if self.settings_open {
            return self.close_settings();
        } else if self.active_popover.is_some() || self.inline_menu_open {
            self.close_all_menus_and_popovers();
        } else if self.edit_ui_mode {
            self.edit_ui_mode = false;
        } else if self.is_editing_tool_active() || self.is_compress_panel_open() {
            return self.request_exit_edit_mode();
        } else if self.is_pdf_sign_open() {
            self.handle_pdf_sign_escape();
        } else if self.pdf_tools.search.open {
            self.close_pdf_search();
        } else if self.pdf_tools.selection.is_some() || self.pdf_tools.text_tool_active {
            self.pdf_tools.clear_selection();
            if self.pdf_tools.text_tool_active {
                self.pdf_tools.text_tool_active = false;
                self.show_osd(t!("pdf.text_select_off"));
            }
        } else if self.fullscreen {
            return self.toggle_fullscreen();
        }
        Task::none()
    }

    pub(super) fn handle_action(&mut self, action: ActionId) -> Task<Message> {
        if let Some(task) = self
            .handle_nav_and_zoom_action(action)
            .or_else(|| self.handle_tool_shortcut_action(action))
        {
            return task;
        }
        match action {
            ActionId::ContextMenu => {
                self.context_menu_pos = self.last_canvas_window_cursor;
                self.active_popover = Some(PopoverKind::Context);
                Task::none()
            }
            ActionId::CycleBackdrop => {
                self.config.viewer.backdrop = self.config.viewer.backdrop.cycle();
                self.persist();
                let key = match self.config.viewer.backdrop {
                    BackdropMode::Auto => "backdrop.auto",
                    BackdropMode::Checker => "backdrop.checker",
                    BackdropMode::DarkGray => "backdrop.dark_gray",
                    BackdropMode::LightGray => "backdrop.light_gray",
                    BackdropMode::Black => "backdrop.black",
                    BackdropMode::White => "backdrop.white",
                    BackdropMode::WindowBg => "backdrop.window_bg",
                };
                self.show_osd(t!(key));
                Task::none()
            }
            ActionId::ToggleFilmstrip => {
                self.filmstrip_visible = !self.filmstrip_visible;
                self.filmstrip_auto_opened_by_edit = false;
                if !self.sidebar_has_doc_tabs() && self.active_edit_mode_kind().is_none() {
                    self.config.ui_layout.show_left_filmstrip = self.filmstrip_visible;
                    self.persist();
                }
                let mut tasks = Vec::new();
                if self.filmstrip_visible {
                    self.filmstrip_scroll_state = None;
                    self.filmstrip_last_revealed = None;
                    self.filmstrip_scroll_pending = true;
                    self.maybe_enqueue_pending_folder_thumbs();
                    tasks.push(self.ensure_filmstrip_item_visible(true));
                    if self.is_pdf_active() {
                        tasks.push(self.sync_pdf_visible_pages(true));
                    }
                } else {
                    self.filmstrip_scroll_state = None;
                    self.filmstrip_last_revealed = None;
                    self.filmstrip_scroll_pending = false;
                }
                self.sync_tiff_page_thumbs();
                Task::batch(tasks)
            }
            ActionId::ToggleProperties => {
                self.config.ui_layout.show_properties_panel =
                    !self.config.ui_layout.show_properties_panel;
                self.persist();
                Task::none()
            }
            ActionId::ToggleFullscreen => self.toggle_fullscreen(),
            ActionId::ToggleAlwaysOnTop => self.toggle_always_on_top(),
            ActionId::ToggleSlideshow => {
                self.slideshow_playing = !self.slideshow_playing;
                self.slideshow_elapsed = 0.0;
                Task::none()
            }
            ActionId::ToggleAnimationPause => {
                self.anim.paused = !self.anim.paused;
                Task::none()
            }
            ActionId::OpenFile => self.open_file_dialog(),
            ActionId::CopyImage => {
                if self.is_pdf_active() {
                    self.copy_selected_pdf_text();
                } else {
                    self.copy_active_image();
                }
                Task::none()
            }
            ActionId::PasteImage => self.paste_clipboard_image(),
            ActionId::Undo => self.handle_undo(),
            ActionId::Redo => self.handle_redo(),
            ActionId::Save => self.handle_save_overwrite(),
            ActionId::SaveAs => self.handle_save_as_dialog(),
            ActionId::DeleteToTrash => self.request_delete_active_to_trash(),
            ActionId::PdfSearch => self.open_pdf_search(),
            ActionId::OpenSettings => {
                self.open_settings(None);
                Task::none()
            }
            ActionId::EscapeOrExit => self.handle_escape_action(),
            _ => Task::none(),
        }
    }

    pub(super) fn run_tool_action(&mut self, tool: ToolActionId) -> Task<Message> {
        self.close_all_menus_and_popovers();
        match tool {
            ToolActionId::Properties => self.handle_action(ActionId::ToggleProperties),
            ToolActionId::DeleteToTrash => self.handle_action(ActionId::DeleteToTrash),
            ToolActionId::RotateLeft => self.apply_edit_op(EditOp::RotateCcw),
            ToolActionId::RotateRight => self.apply_edit_op(EditOp::RotateCw),
            ToolActionId::FlipHorizontal => self.apply_edit_op(EditOp::FlipHorizontal),
            ToolActionId::FlipVertical => self.apply_edit_op(EditOp::FlipVertical),
            ToolActionId::CropAndHorizon => {
                if self.is_editing_tool_active() {
                    self.request_exit_edit_mode()
                } else {
                    self.open_crop_horizon_tool()
                }
            }
            ToolActionId::CompressResize => {
                if self.is_compress_panel_open() {
                    self.request_exit_edit_mode()
                } else {
                    self.open_compress_panel(false)
                }
            }
            ToolActionId::PdfTextOcr => {
                self.toggle_pdf_text_select_tool();
                Task::none()
            }
            ToolActionId::PdfSearch => self.toggle_pdf_search(),
            ToolActionId::PdfReadingMode => self.cycle_pdf_reading_mode(),
            ToolActionId::PdfStampSign => self.toggle_pdf_sign_panel(),
            _ => {
                self.show_toast(ToastTone::Info, t!("msg.future_feature"), None);
                Task::none()
            }
        }
    }

    pub(super) fn toggle_fullscreen(&mut self) -> Task<Message> {
        let entering = !self.fullscreen;
        self.fullscreen = entering;
        self.fullscreen_bar_visible = true;
        self.last_pointer_move = Instant::now();
        self.floating_drag = None;
        self.edge_nav_hover = EdgeHoverZone::None;
        self.edge_nav_btn_hover = EdgeHoverZone::None;
        self.sync_win32_chrome();

        let mut tasks = Vec::new();
        if entering {
            self.fullscreen_return = Some(FullscreenReturnState {
                path: self.active_path.clone(),
                fitter: self.fitter,
                pdf_scroll: (self.pdf_scroll_x, self.pdf_scroll_y),
            });
            self.pending_pdf_scroll_restore = None;
            self.fitter.set_allow_upscale_on_fit(true);
            self.fitter.set_fit_window();
            if self.is_pdf_active() {
                self.rebuild_pdf_layout_only();
                if let Some(top) = self
                    .pdf_layout
                    .as_ref()
                    .and_then(|layout| layout.scroll_top_for_page(self.current_page))
                {
                    self.pdf_scroll_x = 0.0;
                    self.pdf_scroll_y = top;
                }
                self.clamp_pdf_scroll();
                self.pdf_zoom_debounce =
                    Some(Instant::now() + Duration::from_millis(PDF_ZOOM_DEBOUNCE_MS));
            } else {
                if !self.is_horizon_preview_downscaled() {
                    self.fitter
                        .set_allow_upscale_on_fit(self.image_fit_allows_upscale());
                }
                self.fitter
                    .clamp_pan(self.viewport_size, self.active_image_reserved_space());
                self.schedule_svg_rerender();
                self.schedule_tiff_downscale();
            }
        } else {
            self.slideshow_playing = false;
            self.slideshow_elapsed = 0.0;
            self.restore_after_fullscreen(&mut tasks);
            self.maybe_enqueue_pending_folder_thumbs();
        }

        if let Some(id) = self.window_id {
            let mode = if self.fullscreen {
                window::Mode::Fullscreen
            } else {
                window::Mode::Windowed
            };
            tasks.push(window::set_mode(id, mode));
        }
        Task::batch(tasks)
    }

    fn restore_after_fullscreen(&mut self, tasks: &mut Vec<Task<Message>>) {
        let same_file_saved = self
            .fullscreen_return
            .take()
            .filter(|saved| saved.path == self.active_path);
        if let Some(saved) = same_file_saved {
            self.skip_next_shrink_reset = true;
            self.fitter.restore_view_raw(&saved.fitter);
            if self.is_pdf_active() {
                self.pending_pdf_scroll_restore = Some(saved.pdf_scroll);
                self.pdf_scroll_x = saved.pdf_scroll.0;
                self.pdf_scroll_y = saved.pdf_scroll.1;
                self.rebuild_pdf_layout_only();
                self.pdf_zoom_debounce =
                    Some(Instant::now() + Duration::from_millis(PDF_ZOOM_DEBOUNCE_MS));
            } else {
                self.schedule_svg_rerender();
                self.schedule_tiff_downscale();
            }
        } else {
            self.pending_pdf_scroll_restore = None;
            if self.is_pdf_active() {
                self.apply_default_zoom_for_pdf();
                tasks.push(self.rebuild_pdf_layout_and_request());
            } else {
                self.apply_default_zoom_for_image();
                self.schedule_svg_rerender();
                self.schedule_tiff_downscale();
            }
        }
    }

    pub(super) fn toggle_always_on_top(&mut self) -> Task<Message> {
        if !always_on_top_supported(self.backend) {
            return Task::none();
        }
        self.config.viewer.always_on_top = !self.config.viewer.always_on_top;
        self.persist();
        let Some(id) = self.window_id else {
            return Task::none();
        };
        let level = if self.config.viewer.always_on_top {
            window::Level::AlwaysOnTop
        } else {
            window::Level::Normal
        };
        window::set_level(id, level)
    }

    fn reset_zoom_on_window_shrink(&mut self) {
        if self.fitter.mode() == ZoomMode::FitWindow {
            return;
        }
        if self.is_pdf_active() {
            self.pending_pdf_scroll_restore = None;
            self.fitter.set_allow_upscale_on_fit(true);
            self.fitter.set_fit_window();
            self.rebuild_pdf_layout_only();
            if let Some(top) = self
                .pdf_layout
                .as_ref()
                .and_then(|layout| layout.scroll_top_for_page(self.current_page))
            {
                self.pdf_scroll_x = 0.0;
                self.pdf_scroll_y = top;
            }
            self.clamp_pdf_scroll();
            self.pdf_zoom_debounce =
                Some(Instant::now() + Duration::from_millis(PDF_ZOOM_DEBOUNCE_MS));
        } else if self.active_handle.is_some() {
            self.fitter
                .set_allow_upscale_on_fit(self.image_fit_allows_upscale());
            self.fitter.set_fit_window();
            self.schedule_svg_rerender();
            self.schedule_tiff_downscale();
        }
    }

    fn handle_boundary_dialog_key(
        &mut self,
        physical_key: keyboard::key::Physical,
    ) -> Task<Message> {
        match physical_key {
            keyboard::key::Physical::Code(keyboard::key::Code::Escape) => {
                self.pending_boundary_nav = None;
                Task::none()
            }
            keyboard::key::Physical::Code(
                keyboard::key::Code::Enter | keyboard::key::Code::NumpadEnter,
            ) if self.held_modifiers == Modifiers::NONE => self.confirm_boundary_nav(),
            _ => Task::none(),
        }
    }

    fn handle_delete_dialog_key(&mut self, physical_key: keyboard::key::Physical) -> Task<Message> {
        match physical_key {
            keyboard::key::Physical::Code(keyboard::key::Code::Escape) => {
                self.pending_delete_confirm = None;
                Task::none()
            }
            keyboard::key::Physical::Code(
                keyboard::key::Code::Enter | keyboard::key::Code::NumpadEnter,
            ) if self.held_modifiers == Modifiers::NONE => self.handle_delete_dialog_enter(),
            _ => Task::none(),
        }
    }

    fn handle_unsaved_dialog_key(
        &mut self,
        physical_key: keyboard::key::Physical,
    ) -> Task<Message> {
        match physical_key {
            keyboard::key::Physical::Code(keyboard::key::Code::Escape) => {
                self.cancel_unsaved_prompt();
                Task::none()
            }
            keyboard::key::Physical::Code(
                keyboard::key::Code::Enter | keyboard::key::Code::NumpadEnter,
            ) if self.held_modifiers == Modifiers::NONE => self.confirm_unsaved_save(),
            _ => Task::none(),
        }
    }

    fn handle_pdf_password_dialog_key(
        &mut self,
        physical_key: keyboard::key::Physical,
    ) -> Task<Message> {
        match physical_key {
            keyboard::key::Physical::Code(keyboard::key::Code::Escape) => {
                self.cancel_pdf_password_prompt();
                Task::none()
            }
            keyboard::key::Physical::Code(
                keyboard::key::Code::Enter | keyboard::key::Code::NumpadEnter,
            ) if self.held_modifiers == Modifiers::NONE => self.submit_pdf_password(),
            _ => Task::none(),
        }
    }

    fn handle_cursor_left(&mut self) {
        self.win_chrome.clear_max_hover();
        self.win_max_hovered = false;
        self.edge_nav_hover = EdgeHoverZone::None;
        self.edge_nav_btn_hover = EdgeHoverZone::None;
        self.pdf_sign.inspect.hovered_index = None;
        if self.floating_bar_hovered {
            self.floating_bar_hovered = false;
            self.schedule_floating_bar_hide();
        }
        if let Some(toast) = self.feedback.toast.as_mut()
            && toast.hovered
        {
            toast.hovered = false;
            toast.last_updated = Instant::now();
        }
        self.hover_menus.top_menu_hovered = false;
        self.hover_menus.top_popover_hovered = false;
        self.hover_menus.top_menu_open_due = None;
        self.hover_menus.suppress_top_hover_reopen = false;
        self.hover_menus.pdf_switcher_hovered = false;
        self.hover_menus.pdf_popover_hovered = false;
        if self.inline_menu_open && !self.hover_menus.inline_menu_pinned {
            self.close_top_menu();
        }
        if self.active_popover == Some(PopoverKind::PdfModes)
            && !self.hover_menus.pdf_switcher_pinned
        {
            self.close_pdf_modes_popover();
        }
    }

    fn handle_key_pressed(
        &mut self,
        physical_key: keyboard::key::Physical,
        modifiers: keyboard::Modifiers,
    ) -> Task<Message> {
        self.held_modifiers = map_modifiers(modifiers);
        if self.is_progress_overlay_visible() {
            if physical_key == keyboard::key::Physical::Code(keyboard::key::Code::Escape) {
                self.cancel_active_progress();
            }
            return Task::none();
        }
        if self.pdf_auth.prompt.is_some() {
            return self.handle_pdf_password_dialog_key(physical_key);
        }
        if self.pdf_sign.creator.is_some() {
            if physical_key == keyboard::key::Physical::Code(keyboard::key::Code::Escape) {
                self.handle_pdf_sign_creator_escape();
            }
            return Task::none();
        }
        if self.pdf_sign.pfx_prompt.is_some() {
            return match physical_key {
                keyboard::key::Physical::Code(keyboard::key::Code::Escape) => {
                    self.pdf_sign.pfx_prompt = None;
                    Task::none()
                }
                keyboard::key::Physical::Code(
                    keyboard::key::Code::Enter | keyboard::key::Code::NumpadEnter,
                ) if self.held_modifiers == Modifiers::NONE => self.submit_pfx_password_prompt(),
                _ => Task::none(),
            };
        }
        if self.pdf_sign.batch.open {
            if physical_key == keyboard::key::Physical::Code(keyboard::key::Code::Escape) {
                self.pdf_sign.batch.open = false;
            }
            return Task::none();
        }
        if self.pdf_sign.export_dialog.is_some() || self.pdf_sign.import_dialog.is_some() {
            if physical_key == keyboard::key::Physical::Code(keyboard::key::Code::Escape) {
                self.pdf_sign.export_dialog = None;
                self.pdf_sign.import_dialog = None;
            }
            return Task::none();
        }
        if self.pdf_sign.inspect.active_modal.is_some() {
            if physical_key == keyboard::key::Physical::Code(keyboard::key::Code::Escape) {
                self.pdf_sign.inspect.active_modal = None;
            }
            return Task::none();
        }
        if self.pending_delete_confirm.is_some() {
            return self.handle_delete_dialog_key(physical_key);
        }
        if self.edit.pending_unsaved.is_some() {
            return self.handle_unsaved_dialog_key(physical_key);
        }
        if self.pending_boundary_nav.is_some() {
            return self.handle_boundary_dialog_key(physical_key);
        }
        if self.is_compress_panel_open()
            && !self.settings_open
            && self.active_popover.is_none()
            && self.held_modifiers == Modifiers::NONE
            && physical_key == keyboard::key::Physical::Code(keyboard::key::Code::Backslash)
        {
            if let Some(panel) = self.compress.panel.as_mut() {
                panel.compare_original = !panel.compare_original;
            } else if let Some(pdf_panel) = self.compress.pdf_panel.as_mut() {
                pdf_panel.compare_original = !pdf_panel.compare_original;
            }
            return Task::none();
        }
        if let Some(key) = map_physical_key(physical_key) {
            if key == PhysicalKey::Space {
                self.space_held = true;
            }
            if self.settings_open {
                return if key == PhysicalKey::Escape {
                    self.handle_action(ActionId::EscapeOrExit)
                } else {
                    Task::none()
                };
            }
            if self.is_editing_tool_active()
                && self.active_popover.is_none()
                && self.held_modifiers == Modifiers::NONE
                && key == PhysicalKey::Enter
            {
                return self.apply_active_edit_tool();
            }
            if self.is_pdf_sign_open()
                && self.active_popover.is_none()
                && self.held_modifiers == Modifiers::NONE
                && key == PhysicalKey::Enter
                && self.pdf_sign.placed.is_some()
            {
                return self.commit_pdf_sign_default();
            }
            let binding = Binding::key_with(self.held_modifiers, key);
            if let Some(action) = self.keymap.resolve(self.active_input_mode(), binding) {
                return self.handle_action(action);
            }
        }
        Task::none()
    }

    pub(super) fn handle_global_event(&mut self, event: Event) -> Task<Message> {
        match event {
            Event::Window(window::Event::Resized(size)) => {
                let prev_size = self.window_size;
                self.window_size = size;
                let shrunk =
                    size.width < prev_size.width - 2.0 || size.height < prev_size.height - 2.0;
                if !self.fullscreen {
                    let skip = std::mem::take(&mut self.skip_next_shrink_reset);
                    if !skip && shrunk && self.config.viewer.reset_zoom_on_window_shrink {
                        self.reset_zoom_on_window_shrink();
                    }
                }
                self.sync_win32_chrome();
                self.schedule_window_placement_save();
                sync_window_scale_task(self.window_id)
            }
            Event::Window(window::Event::Moved(point)) => {
                self.window_pos = (point.x.round() as i32, point.y.round() as i32);
                self.refresh_display_scale_factor();
                self.schedule_window_placement_save();
                sync_window_scale_task(self.window_id)
            }
            Event::Window(window::Event::FileHovered(_)) => {
                if !self.is_non_rotate_save_busy() {
                    self.drop_hovered = true;
                }
                Task::none()
            }
            Event::Window(window::Event::FilesHoveredLeft) => {
                self.drop_hovered = false;
                Task::none()
            }
            Event::Window(window::Event::FileDropped(path)) => {
                self.drop_hovered = false;
                self.open_target_path(path, true)
            }
            Event::Window(window::Event::CloseRequested) => self.request_close_window(),
            Event::Mouse(iced::mouse::Event::CursorLeft) => {
                self.handle_cursor_left();
                Task::none()
            }
            Event::Mouse(iced::mouse::Event::ButtonPressed(_)) => {
                self.close_menus_on_outside_click();
                Task::none()
            }
            Event::Mouse(iced::mouse::Event::CursorMoved { position }) => {
                self.update_floating_bar_drag(position);
                Task::none()
            }
            Event::Window(window::Event::Focused) => {
                self.window_focused = true;
                Task::none()
            }
            Event::Window(window::Event::Unfocused) => {
                self.window_focused = false;
                self.win_chrome.clear_max_hover();
                self.win_max_hovered = false;
                self.space_held = false;
                self.pdf_sign.inspect.hovered_index = None;
                self.held_modifiers = Modifiers::NONE;
                self.close_all_menus_and_popovers();
                if self.floating_bar_hovered {
                    self.floating_bar_hovered = false;
                    self.schedule_floating_bar_hide();
                }
                if let Some(toast) = self.feedback.toast.as_mut()
                    && toast.hovered
                {
                    toast.hovered = false;
                    toast.last_updated = Instant::now();
                }
                self.matrix_drag_action = None;
                self.finish_floating_bar_drag();
                Task::none()
            }
            Event::Mouse(iced::mouse::Event::ButtonReleased(iced::mouse::Button::Left)) => {
                self.matrix_drag_action = None;
                self.finish_floating_bar_drag();
                Task::none()
            }
            Event::Keyboard(keyboard::Event::ModifiersChanged(mods)) => {
                self.held_modifiers = map_modifiers(mods);
                Task::none()
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                physical_key,
                modifiers,
                ..
            }) => self.handle_key_pressed(physical_key, modifiers),
            Event::Keyboard(keyboard::Event::KeyReleased { physical_key, .. }) => {
                if map_physical_key(physical_key) == Some(PhysicalKey::Space) {
                    self.space_held = false;
                }
                Task::none()
            }
            _ => Task::none(),
        }
    }

    fn handle_multipage_tiff_wheel(
        &mut self,
        delta_y: f32,
        is_pixel: bool,
        cursor: Point,
    ) -> Task<Message> {
        let wheel_step = if is_pixel { 1.08 } else { 1.20 };
        if self.held_modifiers.ctrl {
            let factor = if delta_y > 0.0 {
                wheel_step
            } else {
                1.0 / wheel_step
            };
            return self.apply_zoom_factor(factor, Some(cursor));
        }
        let reserved = self.active_image_reserved_space();
        let (_, prev_pan_y) = self.fitter.pan();
        let scroll_px = if is_pixel {
            delta_y * PDF_TOUCHPAD_GAIN
        } else {
            delta_y * PDF_WHEEL_LINE_PX
        };
        self.fitter
            .pan_by(0.0, f64::from(scroll_px), self.viewport_size, reserved);
        let (_, next_pan_y) = self.fitter.pan();
        if (next_pan_y - prev_pan_y).abs() > 0.5 {
            return Task::none();
        }
        if is_pixel {
            let now = Instant::now();
            if now.duration_since(self.pdf_wheel_accum.1)
                > Duration::from_millis(WHEEL_PAGE_ACCUM_RESET_MS)
                || self.pdf_wheel_accum.0.signum() != delta_y.signum()
            {
                self.pdf_wheel_accum.0 = 0.0;
            }
            self.pdf_wheel_accum.0 += delta_y / 40.0;
            self.pdf_wheel_accum.1 = now;
            if self.pdf_wheel_accum.0.abs() < 1.0 {
                return Task::none();
            }
            self.pdf_wheel_accum.0 = 0.0;
        }
        let step = if delta_y > 0.0 { -1 } else { 1 };
        self.step_navigation(step, false)
    }

    fn handle_canvas_wheel(
        &mut self,
        delta_y: f32,
        is_pixel: bool,
        cursor: Point,
        chord_button: Option<MouseButton>,
    ) -> Task<Message> {
        if self.is_pdf_active()
            && !self.held_modifiers.ctrl
            && chord_button.is_none()
            && matches!(
                self.config.viewer.pdf_view_mode,
                PdfViewMode::Continuous | PdfViewMode::ContinuousSpread
            )
        {
            let dy = if is_pixel {
                -delta_y * PDF_TOUCHPAD_GAIN
            } else {
                -delta_y * PDF_WHEEL_LINE_PX
            };
            return self.scroll_pdf_by(0.0, dy);
        }
        if !self.is_pdf_active()
            && self.is_multipage_active()
            && !self.is_editing_tool_active()
            && chord_button.is_none()
            && !self.held_modifiers.alt
            && !self.held_modifiers.shift
        {
            return self.handle_multipage_tiff_wheel(delta_y, is_pixel, cursor);
        }

        let input = match (chord_button, delta_y > 0.0) {
            (Some(btn), true) => MouseInput::ChordWheelUp(btn),
            (Some(btn), false) => MouseInput::ChordWheelDown(btn),
            (None, true) => MouseInput::WheelUp,
            (None, false) => MouseInput::WheelDown,
        };
        let effective_mods = if self.is_editing_tool_active()
            && chord_button.is_none()
            && self.held_modifiers == Modifiers::CTRL
        {
            Modifiers::NONE
        } else {
            self.held_modifiers
        };
        let binding = Binding::mouse_with(effective_mods, input);
        let Some(action) = self.keymap.resolve(self.active_input_mode(), binding) else {
            return Task::none();
        };
        if is_pixel && matches!(action, ActionId::NextItem | ActionId::PrevItem) {
            let now = Instant::now();
            if now.duration_since(self.pdf_wheel_accum.1)
                > Duration::from_millis(WHEEL_PAGE_ACCUM_RESET_MS)
                || self.pdf_wheel_accum.0.signum() != delta_y.signum()
            {
                self.pdf_wheel_accum.0 = 0.0;
            }
            self.pdf_wheel_accum.0 += delta_y / 40.0;
            self.pdf_wheel_accum.1 = now;
            if self.pdf_wheel_accum.0.abs() < 1.0 {
                return Task::none();
            }
            self.pdf_wheel_accum.0 = 0.0;
        }
        let wheel_step = if is_pixel { 1.08 } else { 1.20 };
        match action {
            ActionId::ZoomIn => self.apply_zoom_factor(wheel_step, Some(cursor)),
            ActionId::ZoomOut => self.apply_zoom_factor(1.0 / wheel_step, Some(cursor)),
            other => self.handle_action(other),
        }
    }

    fn fullscreen_click_delta(&self, input: MouseInput, cursor: Point) -> Option<isize> {
        let mode = self.config.viewer.fullscreen_click_nav;
        if mode == FullscreenClickNav::Off {
            return None;
        }
        let is_left_click = match input {
            MouseInput::Click(MouseButton::Left) => true,
            MouseInput::DoubleClick(MouseButton::Left) => self
                .keymap
                .resolve(
                    InputMode::Fullscreen,
                    Binding::mouse(MouseInput::DoubleClick(MouseButton::Left)),
                )
                .is_none(),
            _ => false,
        };
        match mode {
            FullscreenClickNav::Off => None,
            FullscreenClickNav::ScreenHalves => {
                if !is_left_click {
                    return None;
                }
                let mid_x = (self.viewport_size.width as f32) * 0.5;
                Some(if cursor.x < mid_x { -1 } else { 1 })
            }
            FullscreenClickNav::LeftNextRightPrev => {
                if is_left_click {
                    Some(1)
                } else if input == MouseInput::Click(MouseButton::Right) {
                    Some(-1)
                } else {
                    None
                }
            }
            FullscreenClickNav::LeftNextOnly => is_left_click.then_some(1),
        }
    }

    fn handle_canvas_tool_event(&mut self, event: CanvasEvent) -> Task<Message> {
        match event {
            CanvasEvent::CropDragStart(handle) => {
                self.handle_crop_drag_start(handle);
                Task::none()
            }
            CanvasEvent::CropDragUpdate { dx, dy } => {
                self.handle_crop_drag_update(dx, dy);
                Task::none()
            }
            CanvasEvent::CropDragEnd => {
                self.handle_crop_drag_end();
                Task::none()
            }
            CanvasEvent::HorizonLineUpdate { start, end } => {
                self.handle_horizon_line_update(start, end);
                Task::none()
            }
            CanvasEvent::HorizonLineCommit { start, end } => {
                self.handle_horizon_line_commit(start, end)
            }
            CanvasEvent::PdfTextSelectStart {
                page_index,
                char_index,
                clicks,
            } => {
                self.handle_pdf_text_select_start(page_index, char_index, clicks);
                Task::none()
            }
            CanvasEvent::PdfTextSelectUpdate {
                page_index,
                char_index,
            } => {
                self.handle_pdf_text_select_update(page_index, char_index);
                Task::none()
            }
            CanvasEvent::PdfTextSelectEnd => {
                self.handle_pdf_text_select_end();
                Task::none()
            }
            CanvasEvent::PdfStampPlaceAt {
                page_index,
                center_u,
                center_v,
            } => {
                self.handle_pdf_stamp_place_at(page_index, center_u, center_v);
                Task::none()
            }
            CanvasEvent::PdfStampDragUpdate {
                page_index,
                handle,
                start_u,
                start_v,
                current_u,
                current_v,
                orig_rect,
            } => {
                self.handle_pdf_stamp_drag_update(
                    page_index,
                    handle,
                    (start_u, start_v),
                    (current_u, current_v),
                    orig_rect,
                );
                Task::none()
            }
            CanvasEvent::PdfStampDragEnd => {
                self.handle_pdf_stamp_drag_end();
                Task::none()
            }
            CanvasEvent::PdfSigHover(idx) => {
                self.pdf_sign.inspect.hovered_index = idx;
                Task::none()
            }
            CanvasEvent::PdfSigClicked(idx) => {
                if idx < self.pdf_sign.inspect.records.len() {
                    self.pdf_sign.inspect.hovered_index = None;
                    self.pdf_sign.inspect.active_modal = Some(idx);
                }
                Task::none()
            }
            _ => Task::none(),
        }
    }

    pub(super) fn handle_canvas_event(&mut self, event: CanvasEvent) -> Task<Message> {
        match event {
            CanvasEvent::ViewportResized(size) => {
                self.viewport_size =
                    ViewportSize::new(f64::from(size.width), f64::from(size.height));
                if self.is_pdf_active() {
                    self.rebuild_pdf_layout_only();
                    if let Some((scroll_horiz, scroll_vert)) =
                        self.pending_pdf_scroll_restore.take()
                    {
                        self.pdf_scroll_x = scroll_horiz;
                        self.pdf_scroll_y = scroll_vert;
                    } else if self.fullscreen
                        && matches!(
                            self.config.viewer.pdf_view_mode,
                            PdfViewMode::Continuous | PdfViewMode::ContinuousSpread
                        )
                        && let Some(top) = self
                            .pdf_layout
                            .as_ref()
                            .and_then(|layout| layout.scroll_top_for_page(self.current_page))
                    {
                        self.pdf_scroll_x = 0.0;
                        self.pdf_scroll_y = top;
                    }
                    self.clamp_pdf_scroll();
                    self.pdf_zoom_debounce =
                        Some(Instant::now() + Duration::from_millis(PDF_ZOOM_DEBOUNCE_MS));
                } else {
                    self.fitter
                        .clamp_pan(self.viewport_size, self.active_image_reserved_space());
                    self.schedule_svg_rerender();
                    self.schedule_tiff_downscale();
                }
                Task::none()
            }
            CanvasEvent::PointerActivity => {
                self.last_pointer_move = Instant::now();
                if self.fullscreen {
                    self.fullscreen_bar_visible = true;
                }
                Task::none()
            }
            CanvasEvent::EdgeHover(zone) => {
                self.edge_nav_hover = zone;
                Task::none()
            }
            CanvasEvent::PanDelta { dx, dy, .. } => {
                if self.is_pdf_active() {
                    return self.scroll_pdf_by(-dx, -dy);
                }
                self.fitter.pan_by(
                    f64::from(dx),
                    f64::from(dy),
                    self.viewport_size,
                    self.active_image_reserved_space(),
                );
                self.schedule_svg_rerender();
                Task::none()
            }
            CanvasEvent::Wheel {
                delta_y,
                is_pixel,
                cursor,
                chord_button,
                ..
            } => self.handle_canvas_wheel(delta_y, is_pixel, cursor, chord_button),
            CanvasEvent::MouseAction { input, cursor } => {
                self.last_canvas_window_cursor = Some(cursor);
                if self.is_pdf_active()
                    && input == MouseInput::Click(MouseButton::Left)
                    && self.pdf_tools.selection.is_some()
                {
                    self.pdf_tools.clear_selection();
                }
                if self.fullscreen
                    && !self.is_editing_tool_active()
                    && !self.is_compress_panel_open()
                    && !self.is_pdf_sign_open()
                    && self.held_modifiers == Modifiers::NONE
                    && let Some(delta) = self.fullscreen_click_delta(input, cursor)
                {
                    return self.step_navigation(delta, false);
                }
                let binding = Binding::mouse_with(self.held_modifiers, input);
                if let Some(action) = self.keymap.resolve(self.active_input_mode(), binding) {
                    return self.handle_action(action);
                }
                Task::none()
            }
            other => self.handle_canvas_tool_event(other),
        }
    }

    fn schedule_window_placement_save(&mut self) {
        if !self.fullscreen {
            self.rt.timers.window_placement_save =
                Some(Instant::now() + Duration::from_millis(WINDOW_PLACEMENT_DEBOUNCE_MS));
        }
    }

    pub(super) fn record_window_placement(&mut self) {
        if self.fullscreen {
            return;
        }
        let rect = PhysicalRect::new(
            self.window_pos.0,
            self.window_pos.1,
            (self.window_size.width.round() as u32).max(1),
            (self.window_size.height.round() as u32).max(1),
        );
        let placed = capture_window_placement(
            rect,
            1.0,
            self.window_maximized,
            self.config.window_placement.as_ref(),
        );
        self.config.window_placement = Some(placed);
        self.persist();
    }

    fn flush_before_exit(&mut self) {
        self.rt.timers.file_states_save = None;
        self.rt.timers.window_placement_save = None;
        self.pdf_auth.passwords.clear();
        self.pdf_auth.prompt = None;
        self.pdf_sign.pfx_passwords.clear();
        self.pdf_sign.pfx_prompt = None;
        self.rotate.reset();
        self.compress.clear_all_disk_undos();
        self.record_active_file_state();
        let _ = self.file_states.flush_and_save();
        self.record_window_placement();
        if let Some(store) = &self.store {
            let _ = store.flush();
        }
    }

    pub(crate) fn shutdown_and_exit(&mut self) -> Task<Message> {
        self.flush_before_exit();
        iced::exit()
    }

    #[cfg(not(windows))]
    pub(super) fn restart_with_active_file(&mut self) -> Task<Message> {
        self.flush_before_exit();
        let Ok(exe) = std::env::current_exe() else {
            self.show_toast(ToastTone::Warning, t!("settings.restart_failed"), None);
            return Task::none();
        };
        let mut cmd = Command::new(exe);
        if let Some(path) = &self.active_path {
            cmd.arg(path);
        }
        match cmd.spawn() {
            Ok(_) => iced::exit(),
            Err(err) => {
                self.show_toast(
                    ToastTone::Warning,
                    t!("settings.restart_failed"),
                    Some(err.to_string()),
                );
                Task::none()
            }
        }
    }
}
