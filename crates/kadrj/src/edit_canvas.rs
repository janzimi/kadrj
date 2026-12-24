//! Top-layer canvas overlays for photo editing (4-rect crop dimming, dual-contrast guides, handles).

use iced::widget::canvas::{self, Frame, Geometry, Path as CanvasPath, Stroke};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme, mouse};
use kadrj_ui::UiTheme;
use kadrj_viewer::{CropHandle, FitResult, OrientedRect};

const CORNER_HIT_RADIUS_PX: f32 = 14.0;
const EDGE_HIT_MARGIN_PX: f32 = 9.0;
const CORNER_ARM_PX: f32 = 18.0;
const CORNER_SHADOW_PX: f32 = 6.0;
const CORNER_STROKE_PX: f32 = 3.0;
const EDGE_PILL_LEN_PX: f32 = 22.0;
const EDGE_PILL_THICK_PX: f32 = 4.0;
const EDGE_PILL_MIN_SPAN_PX: f32 = 42.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EditOverlay {
    Crop {
        rect: OrientedRect,
        frame_size: (u32, u32),
    },
    Horizon {
        line: Option<(Point, Point)>,
    },
}

pub struct EditOverlayCanvas {
    pub ui: UiTheme,
    pub fit: FitResult,
    pub overlay: EditOverlay,
}

impl<Message> canvas::Program<Message> for EditOverlayCanvas {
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
        match self.overlay {
            EditOverlay::Crop { rect, frame_size } => {
                draw_crop_overlay(&mut frame, bounds.size(), self.fit, frame_size, rect);
            }
            EditOverlay::Horizon { line } => {
                draw_horizon_overlay(&mut frame, bounds.size(), &self.ui, self.fit, line);
            }
        }
        vec![frame.into_geometry()]
    }
}

#[must_use]
pub fn image_dest_rect(bounds: Size, fit: FitResult) -> Rectangle {
    let width = (fit.display_width as f32).max(1.0);
    let height = (fit.display_height as f32).max(1.0);
    let left = (bounds.width - width) * 0.5 + fit.pan_x as f32;
    let top = (bounds.height - height) * 0.5 + fit.pan_y as f32;
    Rectangle::new(Point::new(left, top), Size::new(width, height))
}

#[must_use]
pub fn crop_rect_in_screen(
    bounds: Size,
    fit: FitResult,
    frame_size: (u32, u32),
    rect: OrientedRect,
) -> Rectangle {
    let img = image_dest_rect(bounds, fit);
    let scale_h = img.width / (frame_size.0.max(1) as f32);
    let scale_v = img.height / (frame_size.1.max(1) as f32);
    Rectangle::new(
        Point::new(
            img.x + (rect.x as f32) * scale_h,
            img.y + (rect.y as f32) * scale_v,
        ),
        Size::new(
            ((rect.width as f32) * scale_h).max(1.0),
            ((rect.height as f32) * scale_v).max(1.0),
        ),
    )
}

#[must_use]
pub fn hit_test_crop_handle(cursor: Point, screen_rect: Rectangle) -> Option<CropHandle> {
    let right = screen_rect.x + screen_rect.width;
    let bottom = screen_rect.y + screen_rect.height;
    let corners = [
        (
            CropHandle::NorthWest,
            Point::new(screen_rect.x, screen_rect.y),
        ),
        (CropHandle::NorthEast, Point::new(right, screen_rect.y)),
        (CropHandle::SouthWest, Point::new(screen_rect.x, bottom)),
        (CropHandle::SouthEast, Point::new(right, bottom)),
    ];
    for (handle, pt) in corners {
        if (cursor.x - pt.x).hypot(cursor.y - pt.y) <= CORNER_HIT_RADIUS_PX {
            return Some(handle);
        }
    }

    let in_horiz =
        cursor.x >= screen_rect.x - EDGE_HIT_MARGIN_PX && cursor.x <= right + EDGE_HIT_MARGIN_PX;
    let in_vert =
        cursor.y >= screen_rect.y - EDGE_HIT_MARGIN_PX && cursor.y <= bottom + EDGE_HIT_MARGIN_PX;
    if in_horiz && (cursor.y - screen_rect.y).abs() <= EDGE_HIT_MARGIN_PX {
        return Some(CropHandle::North);
    }
    if in_horiz && (cursor.y - bottom).abs() <= EDGE_HIT_MARGIN_PX {
        return Some(CropHandle::South);
    }
    if in_vert && (cursor.x - screen_rect.x).abs() <= EDGE_HIT_MARGIN_PX {
        return Some(CropHandle::West);
    }
    if in_vert && (cursor.x - right).abs() <= EDGE_HIT_MARGIN_PX {
        return Some(CropHandle::East);
    }
    if cursor.x >= screen_rect.x
        && cursor.x <= right
        && cursor.y >= screen_rect.y
        && cursor.y <= bottom
    {
        return Some(CropHandle::Move);
    }
    None
}

#[must_use]
pub const fn crop_handle_cursor(handle: CropHandle) -> mouse::Interaction {
    match handle {
        CropHandle::Move => mouse::Interaction::Move,
        CropHandle::North | CropHandle::South => mouse::Interaction::ResizingVertically,
        CropHandle::West | CropHandle::East => mouse::Interaction::ResizingHorizontally,
        CropHandle::NorthWest | CropHandle::SouthEast => mouse::Interaction::ResizingDiagonallyDown,
        CropHandle::NorthEast | CropHandle::SouthWest => mouse::Interaction::ResizingDiagonallyUp,
    }
}

#[must_use]
pub fn crop_dimming_rects(bounds: Size, cutout: Rectangle) -> Vec<Rectangle> {
    let mut rects = Vec::with_capacity(4);
    if bounds.width <= 0.0 || bounds.height <= 0.0 {
        return rects;
    }
    let cut_left = cutout.x.clamp(0.0, bounds.width);
    let cut_top = cutout.y.clamp(0.0, bounds.height);
    let cut_right = (cutout.x + cutout.width).clamp(cut_left, bounds.width);
    let cut_bottom = (cutout.y + cutout.height).clamp(cut_top, bounds.height);

    if cut_top > 0.0 {
        rects.push(Rectangle::new(
            Point::ORIGIN,
            Size::new(bounds.width, cut_top),
        ));
    }
    if bounds.height > cut_bottom {
        rects.push(Rectangle::new(
            Point::new(0.0, cut_bottom),
            Size::new(bounds.width, bounds.height - cut_bottom),
        ));
    }
    let mid_h = cut_bottom - cut_top;
    if mid_h > 0.0 {
        if cut_left > 0.0 {
            rects.push(Rectangle::new(
                Point::new(0.0, cut_top),
                Size::new(cut_left, mid_h),
            ));
        }
        if bounds.width > cut_right {
            rects.push(Rectangle::new(
                Point::new(cut_right, cut_top),
                Size::new(bounds.width - cut_right, mid_h),
            ));
        }
    }
    rects
}

fn stroke_dual_line(frame: &mut Frame, from: Point, to: Point, shadow: Stroke, fg: Stroke) {
    let line = CanvasPath::line(from, to);
    frame.stroke(&line, shadow);
    frame.stroke(&line, fg);
}

fn stroke_dual_corner(frame: &mut Frame, corner: Point, dir_h: f32, dir_v: f32, arm: f32) {
    let bracket = CanvasPath::new(|builder| {
        builder.move_to(Point::new(corner.x + dir_h * arm, corner.y));
        builder.line_to(corner);
        builder.line_to(Point::new(corner.x, corner.y + dir_v * arm));
    });
    frame.stroke(
        &bracket,
        Stroke::default()
            .with_color(Color::from_rgba(0.0, 0.0, 0.0, 0.86))
            .with_width(CORNER_SHADOW_PX),
    );
    frame.stroke(
        &bracket,
        Stroke::default()
            .with_color(Color::WHITE)
            .with_width(CORNER_STROKE_PX),
    );
}

fn draw_edge_pill(frame: &mut Frame, center: Point, size: Size) {
    let half_w = size.width * 0.5;
    let half_h = size.height * 0.5;
    frame.fill_rectangle(
        Point::new(center.x - half_w - 1.5, center.y - half_h - 1.5),
        Size::new(size.width + 3.0, size.height + 3.0),
        Color::from_rgba(0.0, 0.0, 0.0, 0.84),
    );
    frame.fill_rectangle(
        Point::new(center.x - half_w, center.y - half_h),
        size,
        Color::WHITE,
    );
}

fn draw_crop_handles(frame: &mut Frame, screen_rect: Rectangle) {
    let right = screen_rect.x + screen_rect.width;
    let bottom = screen_rect.y + screen_rect.height;
    let arm = CORNER_ARM_PX
        .min(screen_rect.width * 0.4)
        .min(screen_rect.height * 0.4)
        .max(4.0);

    stroke_dual_corner(
        frame,
        Point::new(screen_rect.x, screen_rect.y),
        1.0,
        1.0,
        arm,
    );
    stroke_dual_corner(frame, Point::new(right, screen_rect.y), -1.0, 1.0, arm);
    stroke_dual_corner(frame, Point::new(screen_rect.x, bottom), 1.0, -1.0, arm);
    stroke_dual_corner(frame, Point::new(right, bottom), -1.0, -1.0, arm);

    let center_h = screen_rect.x + screen_rect.width * 0.5;
    let center_v = screen_rect.y + screen_rect.height * 0.5;
    if screen_rect.width >= EDGE_PILL_MIN_SPAN_PX {
        let horiz_pill = Size::new(EDGE_PILL_LEN_PX, EDGE_PILL_THICK_PX);
        draw_edge_pill(frame, Point::new(center_h, screen_rect.y), horiz_pill);
        draw_edge_pill(frame, Point::new(center_h, bottom), horiz_pill);
    }
    if screen_rect.height >= EDGE_PILL_MIN_SPAN_PX {
        let vert_pill = Size::new(EDGE_PILL_THICK_PX, EDGE_PILL_LEN_PX);
        draw_edge_pill(frame, Point::new(screen_rect.x, center_v), vert_pill);
        draw_edge_pill(frame, Point::new(right, center_v), vert_pill);
    }
}

pub fn draw_crop_overlay(
    frame: &mut Frame,
    bounds: Size,
    fit: FitResult,
    frame_size: (u32, u32),
    rect: OrientedRect,
) {
    let screen_rect = crop_rect_in_screen(bounds, fit, frame_size, rect);
    let right = screen_rect.x + screen_rect.width;
    let bottom = screen_rect.y + screen_rect.height;

    // Four explicit non-overlapping dimming strips work identically on wgpu and tiny-skia.
    let scrim = Color::from_rgba(0.0, 0.0, 0.0, 0.58);
    for strip in crop_dimming_rects(bounds, screen_rect) {
        frame.fill_rectangle(strip.position(), strip.size(), scrim);
    }

    // Dual-contrast rule-of-thirds grid inside the crop area.
    let grid_shadow = Stroke::default()
        .with_color(Color::from_rgba(0.0, 0.0, 0.0, 0.42))
        .with_width(2.2);
    let grid_light = Stroke::default()
        .with_color(Color::from_rgba(1.0, 1.0, 1.0, 0.56))
        .with_width(1.0);
    for step in [1.0f32 / 3.0, 2.0 / 3.0] {
        let col_x = screen_rect.x + screen_rect.width * step;
        let row_y = screen_rect.y + screen_rect.height * step;
        stroke_dual_line(
            frame,
            Point::new(col_x, screen_rect.y),
            Point::new(col_x, bottom),
            grid_shadow,
            grid_light,
        );
        stroke_dual_line(
            frame,
            Point::new(screen_rect.x, row_y),
            Point::new(right, row_y),
            grid_shadow,
            grid_light,
        );
    }

    let outline = CanvasPath::rectangle(screen_rect.position(), screen_rect.size());
    frame.stroke(
        &outline,
        Stroke::default()
            .with_color(Color::from_rgba(0.0, 0.0, 0.0, 0.80))
            .with_width(3.5),
    );
    frame.stroke(
        &outline,
        Stroke::default().with_color(Color::WHITE).with_width(1.5),
    );

    draw_crop_handles(frame, screen_rect);
}

pub fn draw_horizon_overlay(
    frame: &mut Frame,
    bounds: Size,
    ui: &UiTheme,
    fit: FitResult,
    line: Option<(Point, Point)>,
) {
    const DIVISIONS: usize = 8;

    let img = image_dest_rect(bounds, fit);
    let right = img.x + img.width;
    let bottom = img.y + img.height;

    let grid_shadow = Stroke::default()
        .with_color(Color::from_rgba(0.0, 0.0, 0.0, 0.34))
        .with_width(2.0);
    let grid_light = Stroke::default()
        .with_color(Color::from_rgba(1.0, 1.0, 1.0, 0.44))
        .with_width(1.0);
    let center_shadow = Stroke::default()
        .with_color(Color::from_rgba(0.0, 0.0, 0.0, 0.62))
        .with_width(2.8);
    let center_light = Stroke::default()
        .with_color(Color::from_rgba(1.0, 1.0, 1.0, 0.84))
        .with_width(1.25);

    for idx in 1..DIVISIONS {
        let frac = (idx as f32) / (DIVISIONS as f32);
        let (shadow, light) = if idx == DIVISIONS / 2 {
            (center_shadow, center_light)
        } else {
            (grid_shadow, grid_light)
        };
        let col_x = img.x + img.width * frac;
        let row_y = img.y + img.height * frac;
        stroke_dual_line(
            frame,
            Point::new(col_x, img.y),
            Point::new(col_x, bottom),
            shadow,
            light,
        );
        stroke_dual_line(
            frame,
            Point::new(img.x, row_y),
            Point::new(right, row_y),
            shadow,
            light,
        );
    }

    let border = CanvasPath::rectangle(img.position(), img.size());
    frame.stroke(
        &border,
        Stroke::default()
            .with_color(Color::from_rgba(0.0, 0.0, 0.0, 0.55))
            .with_width(2.2),
    );
    frame.stroke(
        &border,
        Stroke::default()
            .with_color(Color::from_rgba(1.0, 1.0, 1.0, 0.72))
            .with_width(1.0),
    );

    if let Some((start, end)) = line {
        let accent = ui.palette.accent.to_iced();
        stroke_dual_line(
            frame,
            start,
            end,
            Stroke::default()
                .with_color(Color::from_rgba(0.0, 0.0, 0.0, 0.84))
                .with_width(5.0),
            Stroke::default().with_color(accent).with_width(2.5),
        );
        let dark = Color::from_rgba(0.0, 0.0, 0.0, 0.86);
        for pt in [start, end] {
            frame.fill(&CanvasPath::circle(pt, 6.0), dark);
            frame.fill(&CanvasPath::circle(pt, 4.0), accent);
        }
    }
}

#[cfg(test)]
mod tests {
    use iced::{Point, Rectangle, Size};
    use kadrj_viewer::{CropHandle, FitResult, OrientedRect};

    use super::{crop_dimming_rects, crop_rect_in_screen, hit_test_crop_handle};

    #[test]
    fn crop_screen_mapping_and_handle_hit_test_work_at_any_zoom() {
        let fit = FitResult {
            scale: 2.0,
            display_width: 400.0,
            display_height: 200.0,
            pan_x: 0.0,
            pan_y: 0.0,
            can_pan: false,
        };
        let screen = crop_rect_in_screen(
            Size::new(800.0, 600.0),
            fit,
            (200, 100),
            OrientedRect::new(50, 25, 100, 50),
        );
        assert!((screen.x - 300.0).abs() < 1e-4);
        assert!((screen.y - 250.0).abs() < 1e-4);
        assert!((screen.width - 200.0).abs() < 1e-4);
        assert!((screen.height - 100.0).abs() < 1e-4);

        assert_eq!(
            hit_test_crop_handle(Point::new(300.0, 250.0), screen),
            Some(CropHandle::NorthWest)
        );
        assert_eq!(
            hit_test_crop_handle(Point::new(500.0, 350.0), screen),
            Some(CropHandle::SouthEast)
        );
        assert_eq!(
            hit_test_crop_handle(Point::new(400.0, 250.0), screen),
            Some(CropHandle::North)
        );
        assert_eq!(
            hit_test_crop_handle(Point::new(400.0, 300.0), screen),
            Some(CropHandle::Move)
        );
        assert_eq!(hit_test_crop_handle(Point::new(50.0, 50.0), screen), None);
    }

    #[test]
    fn crop_dimming_rects_cover_exact_complement_without_overlap() {
        let bounds = Size::new(800.0, 600.0);
        let cutout = Rectangle::new(Point::new(150.0, 100.0), Size::new(400.0, 300.0));
        let strips = crop_dimming_rects(bounds, cutout);
        assert_eq!(strips.len(), 4);

        let strips_area: f32 = strips.iter().map(|r| r.width * r.height).sum();
        let expected_area = bounds.width * bounds.height - cutout.width * cutout.height;
        assert!((strips_area - expected_area).abs() < 1e-2);

        for (idx, first) in strips.iter().enumerate() {
            assert!(first.intersection(&cutout).is_none());
            for second in &strips[idx + 1..] {
                assert!(first.intersection(second).is_none());
            }
        }

        assert_eq!(
            crop_dimming_rects(bounds, Rectangle::new(Point::ORIGIN, bounds)),
            Vec::<Rectangle>::new()
        );

        let partial = Rectangle::new(Point::new(-50.0, -20.0), Size::new(200.0, 120.0));
        let partial_area: f32 = crop_dimming_rects(bounds, partial)
            .iter()
            .map(|r| r.width * r.height)
            .sum();
        assert!((partial_area - (800.0 * 600.0 - 150.0 * 100.0)).abs() < 1e-2);
    }
}
