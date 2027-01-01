//! Hardware-accelerated image & virtual PDF viewport canvas with transparency backdrops,
//! session rotation/flip transforms, cursor-anchored zoom, mouse panning, and chord tracking.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use iced::widget::canvas::{
    self, Action, Frame, Geometry, Image as CanvasImage, Path as CanvasPath,
};
use iced::widget::image::{FilterMethod, Handle as ImageHandle};
use iced::{Color, Event, Point, Rectangle, Renderer, Size, Theme, mouse};
use kadrj_pdf::{PdfDocumentLayout, PdfLayoutPage, PdfPageTextLayer, PdfSearchMatch};
use kadrj_platform::viewer_config::PdfHighlightColor;
use kadrj_platform::{BackdropMode, PdfReadingMode};
use kadrj_resizer::PdfSignatureRecord;
use kadrj_ui::UiTheme;
use kadrj_viewer::{
    CropHandle, FitResult, MouseButton, MouseInput, NormalizedStampRect, SignDragHandle,
};

use crate::edit_canvas::{
    EditOverlay, crop_handle_cursor, crop_rect_in_screen, hit_test_crop_handle,
};
use crate::input::map_mouse_button;
use crate::pdf_sign::{
    PdfHoveredSigOverlay, PdfPlacedStampOverlay, PdfStampDrag, StampPressOutcome,
    draw_pdf_hovered_sig, draw_pdf_placed_stamp, hover_stamp_cursor, stamp_drag_move_event,
    stamp_handle_cursor, try_start_stamp_interaction,
};

const DOUBLE_CLICK_MS: u64 = 360;
const CHECKER_TILE_PX: f32 = 16.0;
const POINTER_ACTIVITY_THROTTLE_MS: u64 = 150;
const DRAG_THRESHOLD_PX: f32 = 4.0;
const EDGE_HOVER_ZONE_PX: f32 = 96.0;
pub const PDF_VIEWPORT_PADDING: f32 = 20.0;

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
    CropDragStart(CropHandle),
    CropDragUpdate {
        dx: i32,
        dy: i32,
    },
    CropDragEnd,
    HorizonLineUpdate {
        start: Point,
        end: Point,
    },
    HorizonLineCommit {
        start: Point,
        end: Point,
    },
    PdfTextSelectStart {
        page_index: usize,
        char_index: usize,
        clicks: u8,
    },
    PdfTextSelectUpdate {
        page_index: usize,
        char_index: usize,
    },
    PdfTextSelectEnd,
    PdfStampPlaceAt {
        page_index: usize,
        center_u: f32,
        center_v: f32,
    },
    PdfStampDragUpdate {
        page_index: usize,
        handle: SignDragHandle,
        start_u: f32,
        start_v: f32,
        current_u: f32,
        current_v: f32,
        orig_rect: NormalizedStampRect,
    },
    PdfStampDragEnd,
    PdfSigHover(Option<usize>),
    PdfSigClicked(usize),
}

#[derive(Debug, Default)]
pub struct CanvasInteraction {
    dragging_button: Option<MouseButton>,
    last_cursor: Option<Point>,
    left_press_origin: Option<Point>,
    left_dragged: bool,
    right_pressed: bool,
    right_used_as_chord: bool,
    last_click: Option<(MouseButton, Instant, Point, u8)>,
    last_bounds: Option<Size>,
    last_pointer_activity: Option<Instant>,
    last_edge_hover: EdgeHoverZone,
    crop_drag_start: Option<Point>,
    horizon_line_start: Option<Point>,
    pdf_text_drag_page: Option<usize>,
    pdf_text_drag_origin: Option<Point>,
    pdf_stamp_drag: Option<PdfStampDrag>,
    last_sig_hover: Option<usize>,
}

pub struct PdfDrawData<'a> {
    pub layout: &'a PdfDocumentLayout,
    pub scroll_x: f32,
    pub scroll_y: f32,
    pub scale_factor: f32,
    pub rendered_pages: &'a HashMap<usize, ImageHandle>,
    pub thumb_pages: &'a HashMap<usize, ImageHandle>,
    pub region_overlays: &'a HashMap<usize, (ImageHandle, [f32; 4])>,
    pub rendered_sizes: &'a HashMap<usize, (u32, u32)>,
    pub preview_page: Option<(usize, &'a ImageHandle)>,
    pub text_layers: &'a HashMap<usize, Arc<PdfPageTextLayer>>,
    pub text_select_enabled: bool,
    pub text_select_strict_only: bool,
    pub sign_place_enabled: bool,
    pub placed_stamp: Option<(usize, NormalizedStampRect)>,
    pub inspected_sigs: &'a [PdfSignatureRecord],
    pub sig_inspect_enabled: bool,
}

pub struct PdfOverlayData<'a> {
    pub layout: &'a PdfDocumentLayout,
    pub scroll_x: f32,
    pub scroll_y: f32,
    pub scale_factor: f32,
    pub current_page: usize,
    pub highlight_current_page: bool,
    pub current_page_color: PdfHighlightColor,
    pub selection_color: PdfHighlightColor,
    pub reading_mode: PdfReadingMode,
    pub selection: Option<(usize, usize, usize)>,
    pub text_layers: &'a HashMap<usize, Arc<PdfPageTextLayer>>,
    pub search_matches: &'a [PdfSearchMatch],
    pub active_search_match: Option<usize>,
    pub placed_stamp: Option<PdfPlacedStampOverlay<'a>>,
    pub hovered_sig: Option<PdfHoveredSigOverlay<'a>>,
}

impl PdfOverlayData<'_> {
    #[must_use]
    pub fn has_visible_content(&self) -> bool {
        let total_pages: usize = self.layout.rows.iter().map(|r| r.pages.len()).sum();
        (self.highlight_current_page && total_pages > 1)
            || self.selection.is_some()
            || !self.search_matches.is_empty()
            || self.placed_stamp.is_some()
            || self.hovered_sig.is_some()
    }
}

pub struct PdfOverlayCanvas<'a> {
    pub ui: UiTheme,
    pub data: PdfOverlayData<'a>,
}

pub enum CanvasContent<'a> {
    Empty,
    Image {
        handle: &'a ImageHandle,
        overlay: Option<(&'a ImageHandle, [f32; 4])>,
        fit: FitResult,
        nearest_filter: bool,
    },
    Pdf(PdfDrawData<'a>),
}

pub struct ViewerCanvas<'a, Message> {
    pub ui: UiTheme,
    pub backdrop: BackdropMode,
    pub content: CanvasContent<'a>,
    pub edit_overlay: Option<EditOverlay>,
    pub can_pan: bool,
    pub space_held: bool,
    pub track_pointer_activity: bool,
    pub track_edge_hover: bool,
    pub on_event: fn(CanvasEvent) -> Message,
}

fn local_cursor_from_window(cursor: mouse::Cursor, bounds: Rectangle) -> Option<Point> {
    cursor.position_in(bounds).or_else(|| {
        cursor
            .position()
            .map(|pos| Point::new(pos.x - bounds.x, pos.y - bounds.y))
    })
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
    nearest_filter: bool,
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
    let filter = if nearest_filter {
        FilterMethod::Nearest
    } else {
        FilterMethod::Linear
    };
    frame.draw_image(dest, CanvasImage::new(handle.clone()).filter_method(filter));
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

#[must_use]
pub(crate) fn snap_pdf_page_rect(
    bounds_pos: Point,
    origin: (f32, f32),
    page: &PdfLayoutPage,
    scale: f32,
) -> (Rectangle, u32, u32) {
    let s = if scale.is_finite() && scale > 0.25 {
        scale
    } else {
        1.0
    };
    let phys_left = ((bounds_pos.x + origin.0 + page.left) * s).round();
    let phys_top = ((bounds_pos.y + origin.1 + page.top) * s).round();
    let phys_w = (page.width * s).round().max(1.0);
    let phys_h = (page.height * s).round().max(1.0);
    let rect = Rectangle::new(
        Point::new(phys_left / s - bounds_pos.x, phys_top / s - bounds_pos.y),
        Size::new(phys_w / s, phys_h / s),
    );
    (rect, phys_w as u32, phys_h as u32)
}

fn pdf_selection_fill(ui: &UiTheme, mode: PdfReadingMode, preset: PdfHighlightColor) -> Color {
    let alpha = if mode == PdfReadingMode::Night {
        0.38
    } else {
        0.30
    };
    match preset {
        PdfHighlightColor::Auto => match mode {
            PdfReadingMode::Paper => ui.palette.accent.to_iced_alpha(0.32),
            PdfReadingMode::Sepia => Color::from_rgba(0.18, 0.45, 0.72, 0.30),
            PdfReadingMode::Night => ui.palette.accent.to_iced_alpha(0.38),
        },
        PdfHighlightColor::Subtle => {
            let subtle_alpha = if mode == PdfReadingMode::Night {
                0.30
            } else {
                0.22
            };
            Color::from_rgba(0.52, 0.56, 0.62, subtle_alpha)
        }
        PdfHighlightColor::Sky => Color::from_rgba(0.38, 0.64, 0.90, alpha),
        PdfHighlightColor::Mint => Color::from_rgba(0.36, 0.72, 0.58, alpha),
        PdfHighlightColor::Sand => Color::from_rgba(0.84, 0.70, 0.36, alpha),
        PdfHighlightColor::Peach => Color::from_rgba(0.88, 0.54, 0.44, alpha),
        PdfHighlightColor::Lavender => Color::from_rgba(0.64, 0.54, 0.86, alpha),
    }
}

fn pdf_current_page_outline_color(ui: &UiTheme, preset: PdfHighlightColor) -> Color {
    match preset {
        PdfHighlightColor::Auto => ui.palette.accent.to_iced(),
        PdfHighlightColor::Subtle => ui.palette.border_strong.to_iced_alpha(0.55),
        PdfHighlightColor::Sky => Color::from_rgba(0.45, 0.68, 0.92, 0.85),
        PdfHighlightColor::Mint => Color::from_rgba(0.42, 0.76, 0.62, 0.85),
        PdfHighlightColor::Sand => Color::from_rgba(0.84, 0.72, 0.42, 0.85),
        PdfHighlightColor::Peach => Color::from_rgba(0.90, 0.58, 0.48, 0.85),
        PdfHighlightColor::Lavender => Color::from_rgba(0.68, 0.58, 0.88, 0.85),
    }
}

fn pdf_search_colors(mode: PdfReadingMode) -> (Color, Color, Color) {
    match mode {
        PdfReadingMode::Paper => (
            Color::from_rgba(0.95, 0.78, 0.15, 0.34),
            Color::from_rgba(0.95, 0.48, 0.10, 0.54),
            Color::from_rgba(0.84, 0.34, 0.04, 0.90),
        ),
        PdfReadingMode::Sepia => (
            Color::from_rgba(0.88, 0.66, 0.12, 0.34),
            Color::from_rgba(0.86, 0.38, 0.08, 0.52),
            Color::from_rgba(0.72, 0.28, 0.04, 0.90),
        ),
        PdfReadingMode::Night => (
            Color::from_rgba(0.95, 0.78, 0.22, 0.30),
            Color::from_rgba(0.98, 0.55, 0.15, 0.56),
            Color::from_rgba(1.0, 0.68, 0.28, 0.92),
        ),
    }
}

pub(crate) fn pdf_page_screen_rect(
    pdf: &PdfDrawData<'_>,
    bounds: Rectangle,
    page_index: usize,
) -> Option<Rectangle> {
    let (origin_x, origin_y) =
        pdf_layout_origin(pdf.layout, bounds.size(), (pdf.scroll_x, pdf.scroll_y));
    for row in &pdf.layout.rows {
        for page in &row.pages {
            if page.page_index == page_index {
                let (rect, _, _) = snap_pdf_page_rect(
                    bounds.position(),
                    (origin_x, origin_y),
                    page,
                    pdf.scale_factor,
                );
                return Some(rect);
            }
        }
    }
    None
}

pub(crate) fn pdf_page_uv_at(
    pdf: &PdfDrawData<'_>,
    bounds: Rectangle,
    local: Point,
) -> Option<(usize, f32, f32)> {
    let size = bounds.size();
    let (origin_x, origin_y) = pdf_layout_origin(pdf.layout, size, (pdf.scroll_x, pdf.scroll_y));
    for row in &pdf.layout.rows {
        let row_y = origin_y + row.top;
        if row_y + row.height < -40.0 || row_y > size.height + 40.0 {
            continue;
        }
        for page in &row.pages {
            let (rect, _, _) = snap_pdf_page_rect(
                bounds.position(),
                (origin_x, origin_y),
                page,
                pdf.scale_factor,
            );
            if local.x >= rect.x
                && local.x <= rect.x + rect.width
                && local.y >= rect.y
                && local.y <= rect.y + rect.height
            {
                let norm_x = ((local.x - rect.x) / rect.width.max(1.0)).clamp(0.0, 1.0);
                let norm_y = ((local.y - rect.y) / rect.height.max(1.0)).clamp(0.0, 1.0);
                return Some((page.page_index, norm_x, norm_y));
            }
        }
    }
    None
}

pub(crate) fn pdf_page_uv_for(
    pdf: &PdfDrawData<'_>,
    bounds: Rectangle,
    page_index: usize,
    local: Point,
) -> Option<(f32, f32)> {
    let rect = pdf_page_screen_rect(pdf, bounds, page_index)?;
    let norm_x = ((local.x - rect.x) / rect.width.max(1.0)).clamp(0.0, 1.0);
    let norm_y = ((local.y - rect.y) / rect.height.max(1.0)).clamp(0.0, 1.0);
    Some((norm_x, norm_y))
}

fn pdf_hit_text_char(
    pdf: &PdfDrawData<'_>,
    bounds: Rectangle,
    local: Point,
    strict_only: bool,
) -> Option<(usize, usize)> {
    if !pdf.text_select_enabled {
        return None;
    }
    let (page_index, norm_x, norm_y) = pdf_page_uv_at(pdf, bounds, local)?;
    let layer = pdf.text_layers.get(&page_index)?;
    if !layer.has_text() {
        return None;
    }
    let char_idx = if strict_only {
        layer.hit_test_strict(norm_x, norm_y)?
    } else {
        layer
            .hit_test_strict(norm_x, norm_y)
            .or_else(|| layer.hit_test_nearest(norm_x, norm_y))?
    };
    Some((page_index, char_idx))
}

fn hit_test_inspected_sig(pdf: &PdfDrawData<'_>, bounds: Rectangle, local: Point) -> Option<usize> {
    if !pdf.sig_inspect_enabled || pdf.inspected_sigs.is_empty() {
        return None;
    }
    let (page_index, norm_x, norm_y) = pdf_page_uv_at(pdf, bounds, local)?;
    pdf.inspected_sigs
        .iter()
        .enumerate()
        .rev()
        .find_map(|(idx, sig)| {
            if sig.page_index != page_index {
                return None;
            }
            let [left, top, width, height] = sig.rect?;
            let inside =
                norm_x >= left && norm_x <= left + width && norm_y >= top && norm_y <= top + height;
            inside.then_some(idx)
        })
}

fn draw_pdf_search_highlights(
    frame: &mut Frame,
    pdf: &PdfOverlayData<'_>,
    page_index: usize,
    page_rect: Rectangle,
) {
    if pdf.search_matches.is_empty() {
        return;
    }
    let (match_fill, active_fill, active_border) = pdf_search_colors(pdf.reading_mode);
    for (idx, hit) in pdf.search_matches.iter().enumerate() {
        if hit.page_index != page_index {
            continue;
        }
        let is_active = pdf.active_search_match == Some(idx);
        let fill = if is_active { active_fill } else { match_fill };
        for item in &hit.rects {
            let rect_left = page_rect.x + item.left * page_rect.width;
            let rect_top = page_rect.y + item.top * page_rect.height;
            let rect_w = (item.width() * page_rect.width).max(1.0);
            let rect_h = (item.height() * page_rect.height).max(1.0);
            let pos = Point::new(rect_left, rect_top);
            let size = Size::new(rect_w, rect_h);
            frame.fill_rectangle(pos, size, fill);
            if is_active {
                let outline = CanvasPath::rectangle(pos, size);
                frame.stroke(
                    &outline,
                    canvas::Stroke::default()
                        .with_color(active_border)
                        .with_width(1.25),
                );
            }
        }
    }
}

fn draw_pdf_text_selection(
    frame: &mut Frame,
    ui: &UiTheme,
    pdf: &PdfOverlayData<'_>,
    page_index: usize,
    page_rect: Rectangle,
) {
    let Some((sel_page, start_idx, end_idx)) = pdf.selection else {
        return;
    };
    if sel_page != page_index {
        return;
    }
    let Some(layer) = pdf.text_layers.get(&page_index) else {
        return;
    };
    let fill = pdf_selection_fill(ui, pdf.reading_mode, pdf.selection_color);
    for item in layer.rects_for_range(start_idx, end_idx) {
        let rect_left = page_rect.x + item.left * page_rect.width;
        let rect_top = page_rect.y + item.top * page_rect.height;
        let rect_w = (item.width() * page_rect.width).max(1.0);
        let rect_h = (item.height() * page_rect.height).max(1.0);
        frame.fill_rectangle(
            Point::new(rect_left, rect_top),
            Size::new(rect_w, rect_h),
            fill,
        );
    }
}

fn draw_pdf_content(frame: &mut Frame, bounds: Rectangle, ui: &UiTheme, pdf: &PdfDrawData<'_>) {
    let size = bounds.size();
    let (origin_x, origin_y) = pdf_layout_origin(pdf.layout, size, (pdf.scroll_x, pdf.scroll_y));
    let scale = if pdf.scale_factor.is_finite() && pdf.scale_factor > 0.25 {
        pdf.scale_factor
    } else {
        1.0
    };

    let shadow_color = Color::from_rgba(0.0, 0.0, 0.0, 0.28);
    let placeholder_bg = ui.palette.surface_sunken.to_iced();

    for row in &pdf.layout.rows {
        let row_y = origin_y + row.top;
        if row_y + row.height < -40.0 || row_y > size.height + 40.0 {
            continue;
        }
        for page in &row.pages {
            let (rect, phys_w, phys_h) =
                snap_pdf_page_rect(bounds.position(), (origin_x, origin_y), page, scale);

            frame.fill_rectangle(
                Point::new(rect.x + 2.0, rect.y + 4.0),
                rect.size(),
                shadow_color,
            );

            let preview_override = pdf
                .preview_page
                .filter(|(idx, _)| *idx == page.page_index)
                .map(|(_, handle)| handle);

            if let Some(handle) = preview_override
                .or_else(|| pdf.rendered_pages.get(&page.page_index))
                .or_else(|| pdf.thumb_pages.get(&page.page_index))
            {
                let is_exact_1to1 = preview_override.is_none()
                    && pdf.rendered_pages.contains_key(&page.page_index)
                    && pdf.rendered_sizes.get(&page.page_index) == Some(&(phys_w, phys_h));
                let filter = if is_exact_1to1 {
                    FilterMethod::Nearest
                } else {
                    FilterMethod::Linear
                };
                frame.draw_image(rect, CanvasImage::new(handle.clone()).filter_method(filter));
            } else {
                frame.fill_rectangle(rect.position(), rect.size(), placeholder_bg);
            }

            if preview_override.is_none()
                && let Some((ov_handle, [uv_left, uv_top, uv_right, uv_bottom])) =
                    pdf.region_overlays.get(&page.page_index)
            {
                let phys_left = ((bounds.x + rect.x + uv_left * rect.width) * scale).round();
                let phys_top = ((bounds.y + rect.y + uv_top * rect.height) * scale).round();
                let phys_right = ((bounds.x + rect.x + uv_right * rect.width) * scale).round();
                let phys_bottom = ((bounds.y + rect.y + uv_bottom * rect.height) * scale).round();
                let ov_x = phys_left / scale - bounds.x;
                let ov_y = phys_top / scale - bounds.y;
                let ov_w = ((phys_right - phys_left).max(1.0)) / scale;
                let ov_h = ((phys_bottom - phys_top).max(1.0)) / scale;
                let ov_rect = Rectangle::new(Point::new(ov_x, ov_y), Size::new(ov_w, ov_h));
                frame.draw_image(ov_rect, CanvasImage::new(ov_handle.clone()));
            }
        }
    }
}

fn draw_pdf_overlay(frame: &mut Frame, bounds: Rectangle, ui: &UiTheme, pdf: &PdfOverlayData<'_>) {
    let size = bounds.size();
    let (origin_x, origin_y) = pdf_layout_origin(pdf.layout, size, (pdf.scroll_x, pdf.scroll_y));
    let page_outline = pdf_current_page_outline_color(ui, pdf.current_page_color);
    let total_layout_pages: usize = pdf.layout.rows.iter().map(|r| r.pages.len()).sum();

    for row in &pdf.layout.rows {
        let row_y = origin_y + row.top;
        if row_y + row.height < -40.0 || row_y > size.height + 40.0 {
            continue;
        }
        for page in &row.pages {
            let (rect, _, _) = snap_pdf_page_rect(
                bounds.position(),
                (origin_x, origin_y),
                page,
                pdf.scale_factor,
            );

            draw_pdf_search_highlights(frame, pdf, page.page_index, rect);
            draw_pdf_text_selection(frame, ui, pdf, page.page_index, rect);
            if let Some(stamp) = pdf.placed_stamp {
                draw_pdf_placed_stamp(frame, ui, stamp, page.page_index, rect);
            }
            if let Some(hovered) = pdf.hovered_sig {
                draw_pdf_hovered_sig(frame, ui, hovered, page.page_index, rect);
            }

            if pdf.highlight_current_page
                && page.page_index == pdf.current_page
                && total_layout_pages > 1
            {
                let outline = CanvasPath::rectangle(
                    Point::new(rect.x - 2.0, rect.y - 2.0),
                    Size::new(rect.width + 4.0, rect.height + 4.0),
                );
                frame.stroke(
                    &outline,
                    canvas::Stroke::default()
                        .with_color(page_outline)
                        .with_width(2.0),
                );
            }
        }
    }
}

impl<Message> canvas::Program<Message> for PdfOverlayCanvas<'_> {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        draw_pdf_overlay(&mut frame, bounds, &self.ui, &self.data);
        vec![frame.into_geometry()]
    }
}

impl<Message: Clone> ViewerCanvas<'_, Message> {
    fn try_start_pdf_text_select(
        &self,
        state: &mut CanvasInteraction,
        bounds: Rectangle,
        local: Point,
        clicks: u8,
    ) -> Option<Action<Message>> {
        if self.space_held {
            return None;
        }
        let CanvasContent::Pdf(pdf) = &self.content else {
            return None;
        };
        let (page_index, char_index) =
            pdf_hit_text_char(pdf, bounds, local, pdf.text_select_strict_only)?;
        if clicks == 1 {
            state.pdf_text_drag_page = Some(page_index);
            state.pdf_text_drag_origin = Some(local);
        } else {
            state.pdf_text_drag_page = None;
            state.pdf_text_drag_origin = None;
        }
        Some(
            Action::publish((self.on_event)(CanvasEvent::PdfTextSelectStart {
                page_index,
                char_index,
                clicks,
            }))
            .and_capture(),
        )
    }

    fn handle_pdf_text_drag_move(
        &self,
        state: &mut CanvasInteraction,
        bounds: Rectangle,
        page_index: usize,
        local: Point,
    ) -> Action<Message> {
        state.last_cursor = Some(local);
        if let Some(origin) = state.pdf_text_drag_origin {
            if (local.x - origin.x).abs() <= 2.0 && (local.y - origin.y).abs() <= 2.0 {
                return Action::capture();
            }
            state.pdf_text_drag_origin = None;
        }
        if let CanvasContent::Pdf(pdf) = &self.content
            && let Some(layer) = pdf.text_layers.get(&page_index)
            && let Some((norm_x, norm_y)) = pdf_page_uv_for(pdf, bounds, page_index, local)
            && let Some(char_index) = layer.hit_test_nearest(norm_x, norm_y)
        {
            return Action::publish((self.on_event)(CanvasEvent::PdfTextSelectUpdate {
                page_index,
                char_index,
            }))
            .and_capture();
        }
        Action::capture()
    }

    fn handle_button_press(
        &self,
        state: &mut CanvasInteraction,
        button: MouseButton,
        bounds: Rectangle,
        local: Point,
        window_cursor: Point,
    ) -> Action<Message> {
        state.last_cursor = Some(local);
        if button == MouseButton::Left
            && !self.space_held
            && let Some(EditOverlay::Crop { rect, frame_size }) = self.edit_overlay
            && let CanvasContent::Image { fit, .. } = self.content
        {
            let screen_rect = crop_rect_in_screen(bounds.size(), fit, frame_size, rect);
            if let Some(handle) = hit_test_crop_handle(local, screen_rect) {
                state.crop_drag_start = Some(local);
                return Action::publish((self.on_event)(CanvasEvent::CropDragStart(handle)))
                    .and_capture();
            }
            return Action::capture();
        }
        if button == MouseButton::Left
            && !self.space_held
            && matches!(self.edit_overlay, Some(EditOverlay::Horizon { .. }))
        {
            state.horizon_line_start = Some(local);
            return Action::publish((self.on_event)(CanvasEvent::HorizonLineUpdate {
                start: local,
                end: local,
            }))
            .and_capture();
        }
        if button == MouseButton::Left
            && !self.space_held
            && let CanvasContent::Pdf(pdf) = &self.content
        {
            match try_start_stamp_interaction(pdf, bounds, local, &mut state.pdf_stamp_drag) {
                StampPressOutcome::NotHandled => {}
                StampPressOutcome::StartedDrag => return Action::capture(),
                StampPressOutcome::PlaceAt(ev) => {
                    return Action::publish((self.on_event)(ev)).and_capture();
                }
            }
            if let Some(sig_idx) = hit_test_inspected_sig(pdf, bounds, local) {
                state.last_sig_hover = None;
                return Action::publish((self.on_event)(CanvasEvent::PdfSigClicked(sig_idx)))
                    .and_capture();
            }
        }
        if button == MouseButton::Right {
            state.right_pressed = true;
            state.right_used_as_chord = false;
            return Action::capture();
        }
        if button == MouseButton::Left {
            let now = Instant::now();
            let click_count = match state.last_click {
                Some((MouseButton::Left, at, prev_pt, prev_clicks))
                    if now.duration_since(at) <= Duration::from_millis(DOUBLE_CLICK_MS)
                        && (prev_pt.x - local.x).abs() <= 6.0
                        && (prev_pt.y - local.y).abs() <= 6.0 =>
                {
                    (prev_clicks % 3) + 1
                }
                _ => 1,
            };
            state.last_click = Some((MouseButton::Left, now, local, click_count));
            if let Some(action) = self.try_start_pdf_text_select(state, bounds, local, click_count)
            {
                return action;
            }
            if click_count == 2 {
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

    fn handle_active_drag_move(
        &self,
        state: &mut CanvasInteraction,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<Message>> {
        if state.crop_drag_start.is_some()
            && !matches!(self.edit_overlay, Some(EditOverlay::Crop { .. }))
        {
            state.crop_drag_start = None;
        }
        if state.horizon_line_start.is_some()
            && !matches!(self.edit_overlay, Some(EditOverlay::Horizon { .. }))
        {
            state.horizon_line_start = None;
        }
        if state.pdf_text_drag_page.is_some()
            && !matches!(&self.content, CanvasContent::Pdf(pdf) if pdf.text_select_enabled)
        {
            state.pdf_text_drag_page = None;
            state.pdf_text_drag_origin = None;
        }
        if state.pdf_stamp_drag.is_some()
            && !matches!(&self.content, CanvasContent::Pdf(pdf) if pdf.placed_stamp.is_some())
        {
            state.pdf_stamp_drag = None;
        }
        if state.crop_drag_start.is_none()
            && state.horizon_line_start.is_none()
            && state.pdf_text_drag_page.is_none()
            && state.pdf_stamp_drag.is_none()
            && state.dragging_button.is_none()
        {
            return None;
        }
        let local = local_cursor_from_window(cursor, bounds)?;
        if let Some(drag) = state.pdf_stamp_drag {
            state.last_cursor = Some(local);
            if let CanvasContent::Pdf(pdf) = &self.content
                && let Some(ev) = stamp_drag_move_event(pdf, bounds, drag, local)
            {
                return Some(Action::publish((self.on_event)(ev)).and_capture());
            }
            return Some(Action::capture());
        }
        if let Some(page_index) = state.pdf_text_drag_page {
            return Some(self.handle_pdf_text_drag_move(state, bounds, page_index, local));
        }
        if let Some(start) = state.crop_drag_start {
            state.last_cursor = Some(local);
            if let CanvasContent::Image { fit, .. } = self.content
                && let Some(EditOverlay::Crop { frame_size, .. }) = self.edit_overlay
            {
                let scale_horiz =
                    ((fit.display_width as f32) / (frame_size.0.max(1) as f32)).max(1e-4);
                let scale_vert =
                    ((fit.display_height as f32) / (frame_size.1.max(1) as f32)).max(1e-4);
                let dx = ((local.x - start.x) / scale_horiz).round() as i32;
                let dy = ((local.y - start.y) / scale_vert).round() as i32;
                return Some(
                    Action::publish((self.on_event)(CanvasEvent::CropDragUpdate { dx, dy }))
                        .and_capture(),
                );
            }
            return Some(Action::capture());
        }
        if let Some(start) = state.horizon_line_start {
            state.last_cursor = Some(local);
            return Some(
                Action::publish((self.on_event)(CanvasEvent::HorizonLineUpdate {
                    start,
                    end: local,
                }))
                .and_capture(),
            );
        }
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
        None
    }

    fn handle_cursor_moved(
        &self,
        state: &mut CanvasInteraction,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<Message>> {
        if let Some(drag_action) = self.handle_active_drag_move(state, bounds, cursor) {
            return Some(drag_action);
        }
        let Some(local) = cursor.position_in(bounds) else {
            if state.last_sig_hover.take().is_some() {
                return Some(Action::publish((self.on_event)(CanvasEvent::PdfSigHover(
                    None,
                ))));
            }
            if self.track_edge_hover && state.last_edge_hover != EdgeHoverZone::None {
                state.last_edge_hover = EdgeHoverZone::None;
                return Some(Action::publish((self.on_event)(CanvasEvent::EdgeHover(
                    EdgeHoverZone::None,
                ))));
            }
            return None;
        };
        state.last_cursor = Some(local);
        let next_sig_hover = if !self.space_held
            && let CanvasContent::Pdf(pdf) = &self.content
            && pdf.sig_inspect_enabled
        {
            hit_test_inspected_sig(pdf, bounds, local)
        } else {
            None
        };
        if next_sig_hover != state.last_sig_hover {
            state.last_sig_hover = next_sig_hover;
            return Some(Action::publish((self.on_event)(CanvasEvent::PdfSigHover(
                next_sig_hover,
            ))));
        }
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
        if button == MouseButton::Left && state.crop_drag_start.take().is_some() {
            if matches!(self.edit_overlay, Some(EditOverlay::Crop { .. })) {
                return Some(
                    Action::publish((self.on_event)(CanvasEvent::CropDragEnd)).and_capture(),
                );
            }
            return None;
        }
        if button == MouseButton::Left
            && let Some(start) = state.horizon_line_start.take()
        {
            if matches!(self.edit_overlay, Some(EditOverlay::Horizon { .. })) {
                let end = local_cursor_from_window(cursor, bounds)
                    .or(state.last_cursor)
                    .unwrap_or(start);
                return Some(
                    Action::publish((self.on_event)(CanvasEvent::HorizonLineCommit {
                        start,
                        end,
                    }))
                    .and_capture(),
                );
            }
            return None;
        }
        if button == MouseButton::Left && state.pdf_text_drag_page.take().is_some() {
            state.pdf_text_drag_origin = None;
            return Some(
                Action::publish((self.on_event)(CanvasEvent::PdfTextSelectEnd)).and_capture(),
            );
        }
        if button == MouseButton::Left && state.pdf_stamp_drag.take().is_some() {
            return Some(
                Action::publish((self.on_event)(CanvasEvent::PdfStampDragEnd)).and_capture(),
            );
        }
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

        if matches!(event, Event::Window(iced::window::Event::Unfocused)) {
            state.dragging_button = None;
            state.left_press_origin = None;
            state.left_dragged = false;
            state.right_pressed = false;
            state.right_used_as_chord = false;
            state.crop_drag_start = None;
            state.horizon_line_start = None;
            state.pdf_text_drag_page = None;
            state.pdf_text_drag_origin = None;
            state.pdf_stamp_drag = None;
            state.last_sig_hover = None;
            return None;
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
                Some(self.handle_button_press(state, button, bounds, local, win_pos))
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
                nearest_filter,
            } => {
                draw_image_content(
                    &mut frame,
                    bounds.size(),
                    handle,
                    *overlay,
                    *fit,
                    *nearest_filter,
                );
            }
            CanvasContent::Pdf(pdf) => {
                draw_pdf_content(&mut frame, bounds, &self.ui, pdf);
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
        if let Some(drag) = state.pdf_stamp_drag {
            stamp_handle_cursor(drag.handle)
        } else if state.pdf_text_drag_page.is_some() {
            mouse::Interaction::Text
        } else if state.dragging_button.is_some() || state.crop_drag_start.is_some() {
            mouse::Interaction::Grabbing
        } else if !self.space_held
            && let Some(overlay) = self.edit_overlay
        {
            match overlay {
                EditOverlay::Crop { rect, frame_size } => {
                    if let CanvasContent::Image { fit, .. } = self.content
                        && let Some(local) = cursor.position_in(bounds)
                    {
                        let screen_rect = crop_rect_in_screen(bounds.size(), fit, frame_size, rect);
                        hit_test_crop_handle(local, screen_rect).map_or_default(crop_handle_cursor)
                    } else {
                        mouse::Interaction::default()
                    }
                }
                EditOverlay::Horizon { .. } => mouse::Interaction::Crosshair,
            }
        } else if !self.space_held
            && let CanvasContent::Pdf(pdf) = &self.content
            && let Some(local) = cursor.position_in(bounds)
            && let Some(interaction) = hover_stamp_cursor(pdf, bounds, local)
        {
            interaction
        } else if !self.space_held
            && let CanvasContent::Pdf(pdf) = &self.content
            && let Some(local) = cursor.position_in(bounds)
            && hit_test_inspected_sig(pdf, bounds, local).is_some()
        {
            mouse::Interaction::Pointer
        } else if !self.space_held
            && let CanvasContent::Pdf(pdf) = &self.content
            && let Some(local) = cursor.position_in(bounds)
            && pdf_hit_text_char(pdf, bounds, local, pdf.text_select_strict_only).is_some()
        {
            mouse::Interaction::Text
        } else if self.can_pan || self.space_held {
            mouse::Interaction::Grab
        } else {
            mouse::Interaction::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use iced::{Point, Rectangle, Size, mouse};
    use kadrj_pdf::PdfLayoutPage;

    use super::{local_cursor_from_window, snap_pdf_page_rect};

    #[test]
    fn local_cursor_tracks_pointer_beyond_canvas_bounds() {
        let bounds = Rectangle::new(Point::new(100.0, 40.0), Size::new(500.0, 400.0));
        assert_eq!(
            local_cursor_from_window(mouse::Cursor::Available(Point::new(250.0, 140.0)), bounds),
            Some(Point::new(150.0, 100.0))
        );
        assert_eq!(
            local_cursor_from_window(mouse::Cursor::Available(Point::new(80.0, 460.0)), bounds),
            Some(Point::new(-20.0, 420.0))
        );
        assert_eq!(
            local_cursor_from_window(mouse::Cursor::Unavailable, bounds),
            None
        );
    }

    #[test]
    fn snap_pdf_page_rect_aligns_to_physical_pixel_grid() {
        let page = PdfLayoutPage {
            page_index: 0,
            left: 10.3,
            top: 20.7,
            width: 794.0,
            height: 1123.0,
        };
        for scale in [1.0_f32, 1.25, 1.5] {
            let bounds_pos = Point::new(41.0, 33.0);
            let (rect, phys_w, phys_h) = snap_pdf_page_rect(bounds_pos, (13.2, -5.4), &page, scale);
            let abs_left = (bounds_pos.x + rect.x) * scale;
            let abs_top = (bounds_pos.y + rect.y) * scale;
            assert!((abs_left - abs_left.round()).abs() < 1e-3);
            assert!((abs_top - abs_top.round()).abs() < 1e-3);
            assert!(((rect.width * scale) - phys_w as f32).abs() < 1e-3);
            assert!(((rect.height * scale) - phys_h as f32).abs() < 1e-3);
        }
    }
}
