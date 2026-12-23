//! Hardware-accelerated image & virtual PDF viewport canvas with transparency backdrops,
//! session rotation/flip transforms, cursor-anchored zoom, mouse panning, and chord tracking.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use iced::widget::canvas::{
    self, Action, Frame, Geometry, Image as CanvasImage, Path as CanvasPath,
};
use iced::widget::image::Handle as ImageHandle;
use iced::{Color, Event, Point, Rectangle, Renderer, Size, Theme, mouse};
use kadrj_pdf::PdfDocumentLayout;
use kadrj_platform::BackdropMode;
use kadrj_ui::UiTheme;
use kadrj_viewer::{FitResult, MouseButton, MouseInput, RgbaFrame};

use crate::input::map_mouse_button;

const DOUBLE_CLICK_MS: u64 = 360;
const CHECKER_TILE_PX: f32 = 16.0;
const POINTER_ACTIVITY_THROTTLE_MS: u64 = 150;
const DRAG_THRESHOLD_PX: f32 = 4.0;
const EDGE_HOVER_ZONE_PX: f32 = 96.0;
pub const PDF_VIEWPORT_PADDING: f32 = 20.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ViewTransform {
    /// Clockwise 90-degree turns (`0..4`) applied before `flip_x`.
    pub quarter_turns_cw: u8,
    pub flip_x: bool,
}

impl ViewTransform {
    pub const IDENTITY: Self = Self {
        quarter_turns_cw: 0,
        flip_x: false,
    };

    pub const fn rotate_cw(&mut self) {
        self.quarter_turns_cw = if self.flip_x {
            (self.quarter_turns_cw + 3) % 4
        } else {
            (self.quarter_turns_cw + 1) % 4
        };
    }

    pub const fn rotate_ccw(&mut self) {
        self.quarter_turns_cw = if self.flip_x {
            (self.quarter_turns_cw + 1) % 4
        } else {
            (self.quarter_turns_cw + 3) % 4
        };
    }

    pub const fn flip_horizontal(&mut self) {
        self.flip_x = !self.flip_x;
    }

    #[must_use]
    pub const fn is_identity(self) -> bool {
        self.quarter_turns_cw.is_multiple_of(4) && !self.flip_x
    }

    #[must_use]
    pub const fn degrees_cw(self) -> u16 {
        match self.quarter_turns_cw % 4 {
            1 => 90,
            2 => 180,
            3 => 270,
            _ => 0,
        }
    }
}

#[must_use]
pub fn transform_rgba_frame(src: &RgbaFrame, transform: ViewTransform) -> RgbaFrame {
    if transform.is_identity() {
        return src.clone();
    }

    let w = src.width as usize;
    let h = src.height as usize;
    let turns = transform.quarter_turns_cw % 4;
    let (out_w, out_h) = if turns % 2 == 1 { (h, w) } else { (w, h) };
    let mut out = vec![0u8; out_w * out_h * 4];

    for sy in 0..h {
        let src_row = sy * w;
        for sx in 0..w {
            let (rx, ry) = match turns {
                1 => (h - 1 - sy, sx),
                2 => (w - 1 - sx, h - 1 - sy),
                3 => (sy, w - 1 - sx),
                _ => (sx, sy),
            };
            let dx = if transform.flip_x { out_w - 1 - rx } else { rx };
            let src_idx = (src_row + sx) * 4;
            let dst_idx = (ry * out_w + dx) * 4;
            out[dst_idx..dst_idx + 4].copy_from_slice(&src.pixels[src_idx..src_idx + 4]);
        }
    }

    RgbaFrame {
        width: out_w as u32,
        height: out_h as u32,
        pixels: out,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EdgeHoverZone {
    #[default]
    None,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy)]
pub enum CanvasEvent {
    Wheel {
        delta_y: f32,
        is_pixel: bool,
        cursor: Point,
        chord_button: Option<MouseButton>,
    },
    PanDelta {
        dx: f32,
        dy: f32,
    },
    MouseAction {
        input: MouseInput,
        cursor: Point,
    },
    ViewportResized(Size),
    PointerActivity,
    EdgeHover(EdgeHoverZone),
}

#[derive(Debug, Default)]
pub struct CanvasInteraction {
    dragging_button: Option<MouseButton>,
    last_cursor: Option<Point>,
    left_press_origin: Option<Point>,
    left_dragged: bool,
    right_pressed: bool,
    right_used_as_chord: bool,
    last_click: Option<(MouseButton, Instant, Point)>,
    last_bounds: Option<Size>,
    last_pointer_activity: Option<Instant>,
    last_edge_hover: EdgeHoverZone,
}

pub struct PdfDrawData<'a> {
    pub layout: &'a PdfDocumentLayout,
    pub scroll_x: f32,
    pub scroll_y: f32,
    pub current_page: usize,
    pub rendered_pages: &'a HashMap<usize, ImageHandle>,
    pub thumb_pages: &'a HashMap<usize, ImageHandle>,
    pub region_overlays: &'a HashMap<usize, (ImageHandle, [f32; 4])>,
}

pub enum CanvasContent<'a> {
    Empty,
    Image {
        handle: &'a ImageHandle,
        overlay: Option<(&'a ImageHandle, [f32; 4])>,
        fit: FitResult,
    },
    Pdf(PdfDrawData<'a>),
}

pub struct ViewerCanvas<'a, Message> {
    pub ui: UiTheme,
    pub backdrop: BackdropMode,
    pub content: CanvasContent<'a>,
    pub can_pan: bool,
    pub space_held: bool,
    pub track_pointer_activity: bool,
    pub track_edge_hover: bool,
    pub on_event: fn(CanvasEvent) -> Message,
}

#[must_use]
pub fn backdrop_colors(ui: &UiTheme, mode: BackdropMode) -> (Color, Option<Color>) {
    let is_light = ui.palette.variant.is_light();
    match mode {
        BackdropMode::Auto => {
            if is_light {
                (Color::from_rgb8(0xE8, 0xEA, 0xEE), None)
            } else {
                (Color::from_rgb8(0x14, 0x15, 0x17), None)
            }
        }
        BackdropMode::Checker => {
            if is_light {
                (
                    Color::from_rgb8(0xE5, 0xE7, 0xEB),
                    Some(Color::from_rgb8(0xCB, 0xD5, 0xE1)),
                )
            } else {
                (
                    Color::from_rgb8(0x25, 0x27, 0x2B),
                    Some(Color::from_rgb8(0x34, 0x37, 0x3D)),
                )
            }
        }
        BackdropMode::DarkGray => (Color::from_rgb8(0x22, 0x24, 0x28), None),
        BackdropMode::LightGray => (Color::from_rgb8(0xC8, 0xCD, 0xD6), None),
        BackdropMode::Black => (Color::BLACK, None),
        BackdropMode::White => (Color::WHITE, None),
        BackdropMode::WindowBg => (ui.palette.canvas.to_iced(), None),
    }
}

fn fill_checkerboard(frame: &mut Frame, rect: Rectangle, first: Color, second: Color) {
    frame.fill_rectangle(rect.position(), rect.size(), first);
    let cols = (rect.width / CHECKER_TILE_PX).ceil() as u32;
    let rows = (rect.height / CHECKER_TILE_PX).ceil() as u32;
    for row in 0..rows {
        for col in 0..cols {
            if (row + col) % 2 == 0 {
                continue;
            }
            let tile_x = rect.x + (col as f32) * CHECKER_TILE_PX;
            let tile_y = rect.y + (row as f32) * CHECKER_TILE_PX;
            let tile_w = (rect.x + rect.width - tile_x).min(CHECKER_TILE_PX);
            let tile_h = (rect.y + rect.height - tile_y).min(CHECKER_TILE_PX);
            if tile_w > 0.0 && tile_h > 0.0 {
                frame.fill_rectangle(
                    Point::new(tile_x, tile_y),
                    Size::new(tile_w, tile_h),
                    second,
                );
            }
        }
    }
}

fn fill_viewport_backdrop(frame: &mut Frame, bounds: Size, ui: &UiTheme, mode: BackdropMode) {
    let (primary, secondary) = backdrop_colors(ui, mode);
    let full = Rectangle::new(Point::ORIGIN, bounds);
    if let Some(alt) = secondary {
        fill_checkerboard(frame, full, primary, alt);
    } else {
        frame.fill_rectangle(Point::ORIGIN, bounds, primary);
    }
}

fn draw_image_content(
    frame: &mut Frame,
    bounds: Size,
    handle: &ImageHandle,
    overlay: Option<(&ImageHandle, [f32; 4])>,
    fit: FitResult,
) {
    let dest_w = (fit.display_width as f32).max(1.0);
    let dest_h = (fit.display_height as f32).max(1.0);
    let dest_x = (bounds.width - dest_w) * 0.5 + fit.pan_x as f32;
    let dest_y = (bounds.height - dest_h) * 0.5 + fit.pan_y as f32;
    let dest = Rectangle::new(Point::new(dest_x, dest_y), Size::new(dest_w, dest_h));

    if let Some((ov_handle, [u0, v0, u1, v1])) = overlay {
        let ox = dest_x + u0 * dest_w;
        let oy = dest_y + v0 * dest_h;
        let ow = ((u1 - u0) * dest_w).max(1.0);
        let oh = ((v1 - v0) * dest_h).max(1.0);
        let left = dest_x.max(0.0);
        let top = dest_y.max(0.0);
        let right = (dest_x + dest_w).min(bounds.width);
        let bottom = (dest_y + dest_h).min(bounds.height);
        let covers_visible = ox <= left + 1.0
            && oy <= top + 1.0
            && ox + ow >= right - 1.0
            && oy + oh >= bottom - 1.0;
        let ov_rect = Rectangle::new(Point::new(ox, oy), Size::new(ow, oh));
        if covers_visible {
            frame.draw_image(ov_rect, CanvasImage::new(ov_handle.clone()));
            return;
        }
    }
    frame.draw_image(dest, CanvasImage::new(handle.clone()));
}

#[must_use]
pub fn pdf_layout_origin(
    layout: &PdfDocumentLayout,
    bounds: Size,
    scroll: (f32, f32),
) -> (f32, f32) {
    let pad2 = PDF_VIEWPORT_PADDING * 2.0;
    let origin_x = if layout.total_width + pad2 <= bounds.width {
        (bounds.width - layout.total_width) * 0.5
    } else {
        PDF_VIEWPORT_PADDING - scroll.0
    };
    let origin_y = if layout.total_height + pad2 <= bounds.height {
        (bounds.height - layout.total_height) * 0.5
    } else {
        PDF_VIEWPORT_PADDING - scroll.1
    };
    (origin_x, origin_y)
}

fn draw_pdf_content(
    frame: &mut Frame,
    bounds: Size,
    ui: &UiTheme,
    pdf: &PdfDrawData<'_>,
) {
    let (origin_x, origin_y) = pdf_layout_origin(pdf.layout, bounds, (pdf.scroll_x, pdf.scroll_y));

    let shadow_color = Color::from_rgba(0.0, 0.0, 0.0, 0.28);
    let accent = ui.palette.accent.to_iced();
    let placeholder_bg = ui.palette.surface_sunken.to_iced();
    let total_layout_pages: usize = pdf.layout.rows.iter().map(|r| r.pages.len()).sum();

    for row in &pdf.layout.rows {
        let row_y = origin_y + row.top;
        if row_y + row.height < -40.0 || row_y > bounds.height + 40.0 {
            continue;
        }
        for page in &row.pages {
            let px = (origin_x + page.left).round();
            let py = (origin_y + page.top).round();
            let pw = page.width.round().max(1.0);
            let ph = page.height.round().max(1.0);
            let rect = Rectangle::new(Point::new(px, py), Size::new(pw, ph));

            frame.fill_rectangle(
                Point::new(px + 2.0, py + 4.0),
                Size::new(pw, ph),
                shadow_color,
            );

            if let Some(handle) = pdf
                .rendered_pages
                .get(&page.page_index)
                .or_else(|| pdf.thumb_pages.get(&page.page_index))
            {
                frame.draw_image(rect, CanvasImage::new(handle.clone()));
            } else {
                frame.fill_rectangle(rect.position(), rect.size(), placeholder_bg);
            }

            if let Some((ov_handle, [uv_left, uv_top, uv_right, uv_bottom])) =
                pdf.region_overlays.get(&page.page_index)
            {
                let ov_x = px + uv_left * pw;
                let ov_y = py + uv_top * ph;
                let ov_w = ((uv_right - uv_left) * pw).max(1.0);
                let ov_h = ((uv_bottom - uv_top) * ph).max(1.0);
                let ov_rect = Rectangle::new(Point::new(ov_x, ov_y), Size::new(ov_w, ov_h));
                frame.draw_image(ov_rect, CanvasImage::new(ov_handle.clone()));
            }

            if page.page_index == pdf.current_page && total_layout_pages > 1 {
                let outline = CanvasPath::rectangle(
                    Point::new(px - 2.0, py - 2.0),
                    Size::new(pw + 4.0, ph + 4.0),
                );
                frame.stroke(
                    &outline,
                    canvas::Stroke::default().with_color(accent).with_width(2.0),
                );
            }
        }
    }
}

impl<Message: Clone> ViewerCanvas<'_, Message> {
    fn handle_button_press(
        &self,
        state: &mut CanvasInteraction,
        button: MouseButton,
        local: Point,
        window_cursor: Point,
    ) -> Action<Message> {
        state.last_cursor = Some(local);
        if button == MouseButton::Right {
            state.right_pressed = true;
            state.right_used_as_chord = false;
            return Action::capture();
        }
        if button == MouseButton::Left {
            let now = Instant::now();
            let is_double = state.last_click.is_some_and(|(prev_btn, at, prev_pt)| {
                prev_btn == MouseButton::Left
                    && now.duration_since(at) <= Duration::from_millis(DOUBLE_CLICK_MS)
                    && (prev_pt.x - local.x).abs() <= 6.0
                    && (prev_pt.y - local.y).abs() <= 6.0
            });
            state.last_click = Some((MouseButton::Left, now, local));
            if is_double {
                state.dragging_button = None;
                state.left_press_origin = None;
                state.left_dragged = false;
                return Action::publish((self.on_event)(CanvasEvent::MouseAction {
                    input: MouseInput::DoubleClick(MouseButton::Left),
                    cursor: window_cursor,
                }))
                .and_capture();
            }
            if self.can_pan || self.space_held {
                state.dragging_button = Some(MouseButton::Left);
                state.left_press_origin = Some(local);
                state.left_dragged = false;
                return Action::capture();
            }
        }
        Action::publish((self.on_event)(CanvasEvent::MouseAction {
            input: MouseInput::Click(button),
            cursor: window_cursor,
        }))
        .and_capture()
    }

    fn handle_cursor_moved(
        &self,
        state: &mut CanvasInteraction,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<Message>> {
        let Some(local) = cursor.position_in(bounds) else {
            if self.track_edge_hover && state.last_edge_hover != EdgeHoverZone::None {
                state.last_edge_hover = EdgeHoverZone::None;
                return Some(Action::publish((self.on_event)(CanvasEvent::EdgeHover(
                    EdgeHoverZone::None,
                ))));
            }
            return None;
        };
        if state.dragging_button.is_some() {
            if let Some(orig) = state.left_press_origin
                && ((local.x - orig.x).abs() > DRAG_THRESHOLD_PX
                    || (local.y - orig.y).abs() > DRAG_THRESHOLD_PX)
            {
                state.left_dragged = true;
            }
            let prev = state.last_cursor.replace(local);
            if state.left_dragged
                && let Some(prev_pt) = prev
            {
                let dx = local.x - prev_pt.x;
                let dy = local.y - prev_pt.y;
                if dx.abs() > 0.01 || dy.abs() > 0.01 {
                    return Some(
                        Action::publish((self.on_event)(CanvasEvent::PanDelta { dx, dy }))
                            .and_capture(),
                    );
                }
            }
            return Some(Action::capture());
        }
        state.last_cursor = Some(local);
        if self.track_edge_hover {
            let zone_w = EDGE_HOVER_ZONE_PX.min(bounds.width * 0.25);
            let next_zone = if local.x <= zone_w {
                EdgeHoverZone::Left
            } else if local.x >= bounds.width - zone_w {
                EdgeHoverZone::Right
            } else {
                EdgeHoverZone::None
            };
            if next_zone != state.last_edge_hover {
                state.last_edge_hover = next_zone;
                return Some(Action::publish((self.on_event)(CanvasEvent::EdgeHover(
                    next_zone,
                ))));
            }
        }
        if self.track_pointer_activity {
            let now = Instant::now();
            let should_emit = state.last_pointer_activity.is_none_or(|prev| {
                now.duration_since(prev) >= Duration::from_millis(POINTER_ACTIVITY_THROTTLE_MS)
            });
            if should_emit {
                state.last_pointer_activity = Some(now);
                return Some(Action::publish((self.on_event)(
                    CanvasEvent::PointerActivity,
                )));
            }
        }
        None
    }

    fn handle_button_released(
        &self,
        state: &mut CanvasInteraction,
        button: MouseButton,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<Message>> {
        if state.dragging_button == Some(button) {
            state.dragging_button = None;
            let was_dragged = state.left_dragged;
            state.left_press_origin = None;
            state.left_dragged = false;
            if button == MouseButton::Left
                && !was_dragged
                && let Some(local) = cursor.position_in(bounds)
            {
                let win_pos = Point::new(bounds.x + local.x, bounds.y + local.y);
                return Some(
                    Action::publish((self.on_event)(CanvasEvent::MouseAction {
                        input: MouseInput::Click(MouseButton::Left),
                        cursor: win_pos,
                    }))
                    .and_capture(),
                );
            }
        }
        if button == MouseButton::Right && state.right_pressed {
            state.right_pressed = false;
            if let Some(local) = cursor.position_in(bounds)
                && !state.right_used_as_chord
            {
                let win_pos = Point::new(bounds.x + local.x, bounds.y + local.y);
                return Some(
                    Action::publish((self.on_event)(CanvasEvent::MouseAction {
                        input: MouseInput::Click(MouseButton::Right),
                        cursor: win_pos,
                    }))
                    .and_capture(),
                );
            }
        }
        None
    }
}

impl<Message: Clone> canvas::Program<Message> for ViewerCanvas<'_, Message> {
    type State = CanvasInteraction;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<Message>> {
        let size = bounds.size();
        if state.last_bounds.is_none_or(|prev| {
            (prev.width - size.width).abs() > 0.5 || (prev.height - size.height).abs() > 0.5
        }) {
            state.last_bounds = Some(size);
            return Some(Action::publish((self.on_event)(
                CanvasEvent::ViewportResized(size),
            )));
        }

        let Event::Mouse(mouse_event) = event else {
            return None;
        };

        match mouse_event {
            mouse::Event::CursorMoved { .. } => self.handle_cursor_moved(state, bounds, cursor),
            mouse::Event::ButtonPressed(raw_btn) => {
                let local = cursor.position_in(bounds)?;
                let button = map_mouse_button(*raw_btn)?;
                let win_pos = Point::new(bounds.x + local.x, bounds.y + local.y);
                Some(self.handle_button_press(state, button, local, win_pos))
            }
            mouse::Event::ButtonReleased(raw_btn) => {
                let button = map_mouse_button(*raw_btn)?;
                self.handle_button_released(state, button, bounds, cursor)
            }
            mouse::Event::WheelScrolled { delta } => {
                let local = cursor.position_in(bounds)?;
                let (delta_y, is_pixel) = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => (*y, false),
                    mouse::ScrollDelta::Pixels { y, .. } => (*y, true),
                };
                if delta_y.abs() < 1e-4 {
                    return None;
                }
                let chord = if state.right_pressed {
                    state.right_used_as_chord = true;
                    Some(MouseButton::Right)
                } else {
                    None
                };
                Some(
                    Action::publish((self.on_event)(CanvasEvent::Wheel {
                        delta_y,
                        is_pixel,
                        cursor: local,
                        chord_button: chord,
                    }))
                    .and_capture(),
                )
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let canvas_mode = match &self.content {
            CanvasContent::Pdf { .. } | CanvasContent::Empty => BackdropMode::Auto,
            CanvasContent::Image { .. } => self.backdrop,
        };
        fill_viewport_backdrop(&mut frame, bounds.size(), &self.ui, canvas_mode);

        match &self.content {
            CanvasContent::Empty => {}
            CanvasContent::Image {
                handle,
                overlay,
                fit,
            } => {
                draw_image_content(&mut frame, bounds.size(), handle, *overlay, *fit);
            }
            CanvasContent::Pdf(pdf) => {
                draw_pdf_content(&mut frame, bounds.size(), &self.ui, pdf);
            }
        }

        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if !cursor.is_over(bounds) {
            return mouse::Interaction::default();
        }
        if state.dragging_button.is_some() {
            mouse::Interaction::Grabbing
        } else if self.can_pan || self.space_held {
            mouse::Interaction::Grab
        } else {
            mouse::Interaction::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use kadrj_viewer::RgbaFrame;

    use super::{ViewTransform, transform_rgba_frame};

    #[test]
    fn view_transform_composes_rotations_and_flip_losslessly() {
        // Non-square 2x1 dimension swap check.
        let rect = RgbaFrame::new(2, 1, vec![1, 0, 0, 255, 2, 0, 0, 255]).unwrap();
        let mut rect_tf = ViewTransform::IDENTITY;
        rect_tf.rotate_cw();
        let rect_rot = transform_rgba_frame(&rect, rect_tf);
        assert_eq!((rect_rot.width, rect_rot.height), (1, 2));
        assert_eq!([rect_rot.pixels[0], rect_rot.pixels[4]], [1, 2]);

        // Asymmetric 2x2: [[1, 2], [3, 4]]
        let src = RgbaFrame::new(
            2,
            2,
            vec![
                1, 0, 0, 255, 2, 0, 0, 255, // top row
                3, 0, 0, 255, 4, 0, 0, 255, // bottom row
            ],
        )
        .unwrap();

        let mut tf = ViewTransform::IDENTITY;
        tf.rotate_cw();
        let r90 = transform_rgba_frame(&src, tf);
        assert_eq!(
            [r90.pixels[0], r90.pixels[4], r90.pixels[8], r90.pixels[12]],
            [3, 1, 4, 2]
        );

        // rotate_cw -> flip_horizontal -> rotate_ccw equals a vertical flip.
        tf.flip_horizontal();
        tf.rotate_ccw();
        let vflip = transform_rgba_frame(&src, tf);
        assert_eq!(
            [
                vflip.pixels[0],
                vflip.pixels[4],
                vflip.pixels[8],
                vflip.pixels[12],
            ],
            [3, 4, 1, 2]
        );

        // Applying the same vertical-flip sequence again restores identity.
        tf.rotate_cw();
        tf.flip_horizontal();
        tf.rotate_ccw();
        assert!(tf.is_identity());
    }
}
