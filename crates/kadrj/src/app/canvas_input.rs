//! Canvas wheel, fullscreen click navigation, and interactive tool event handling for
//! [`KadrjApp`].

use std::time::{Duration, Instant};

use iced::{Point, Task};
use kadrj_platform::{FullscreenClickNav, PdfViewMode};
use kadrj_viewer::{
    ActionId, Binding, InputMode, Modifiers, MouseButton, MouseInput, ViewportSize,
};

use crate::viewer_canvas::CanvasEvent;

use super::pdf::PDF_ZOOM_DEBOUNCE_MS;
use super::{KadrjApp, Message};

const PDF_WHEEL_LINE_PX: f32 = 120.0;
const PDF_TOUCHPAD_GAIN: f32 = if cfg!(target_os = "linux") { 3.0 } else { 1.0 };
const WHEEL_PAGE_ACCUM_RESET_MS: u64 = 350;

impl KadrjApp {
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
            && !self.is_annotate_active()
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
            CanvasEvent::AnnotateStart { page_index, u, v } => {
                self.handle_annotate_start(page_index, u, v);
                Task::none()
            }
            CanvasEvent::AnnotateMove { page_index, u, v } => {
                self.handle_annotate_move(page_index, u, v);
                Task::none()
            }
            CanvasEvent::AnnotateEnd => {
                self.handle_annotate_end();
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
                    && !self.is_annotate_active()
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
}
