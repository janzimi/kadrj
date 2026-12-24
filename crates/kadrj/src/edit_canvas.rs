//! Interactive canvas overlays for photo editing (crop cutout dimming, fixed-size handles).

use iced::widget::canvas::{self, Fill, Frame, Path as CanvasPath, Stroke};
use iced::{Color, Point, Rectangle, Size, mouse};
use kadrj_ui::UiTheme;
use kadrj_viewer::{CropHandle, FitResult, OrientedRect};

const CORNER_HIT_RADIUS_PX: f32 = 12.0;
const EDGE_HIT_MARGIN_PX: f32 = 8.0;
const CORNER_ARM_PX: f32 = 14.0;
const CORNER_STROKE_PX: f32 = 3.0;
const EDGE_PILL_LEN_PX: f32 = 18.0;
const EDGE_PILL_THICK_PX: f32 = 3.5;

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

fn stroke_corner_bracket(frame: &mut Frame, corner: Point, dir_h: f32, dir_v: f32, stroke: Stroke) {
    let bracket = CanvasPath::new(|builder| {
        builder.move_to(Point::new(corner.x + dir_h * CORNER_ARM_PX, corner.y));
        builder.line_to(corner);
        builder.line_to(Point::new(corner.x, corner.y + dir_v * CORNER_ARM_PX));
    });
    frame.stroke(&bracket, stroke);
}

pub fn draw_crop_overlay(
    frame: &mut Frame,
    bounds: Size,
    ui: &UiTheme,
    fit: FitResult,
    frame_size: (u32, u32),
    rect: OrientedRect,
) {
    let screen_rect = crop_rect_in_screen(bounds, fit, frame_size, rect);
    let right = screen_rect.x + screen_rect.width;
    let bottom = screen_rect.y + screen_rect.height;

    // Single even-odd path dims outside the crop rectangle without any seam overlaps.
    let scrim_path = CanvasPath::new(|builder| {
        builder.rectangle(Point::ORIGIN, bounds);
        builder.rectangle(screen_rect.position(), screen_rect.size());
    });
    frame.fill(
        &scrim_path,
        Fill {
            style: canvas::Style::Solid(Color::from_rgba(0.0, 0.0, 0.0, 0.56)),
            rule: canvas::fill::Rule::EvenOdd,
        },
    );

    // Subtle rule-of-thirds grid inside the crop area.
    let grid_stroke = Stroke::default()
        .with_color(Color::from_rgba(1.0, 1.0, 1.0, 0.34))
        .with_width(1.0);
    for step in [1.0f32 / 3.0, 2.0 / 3.0] {
        let col_x = screen_rect.x + screen_rect.width * step;
        let row_y = screen_rect.y + screen_rect.height * step;
        frame.stroke(
            &CanvasPath::line(Point::new(col_x, screen_rect.y), Point::new(col_x, bottom)),
            grid_stroke,
        );
        frame.stroke(
            &CanvasPath::line(Point::new(screen_rect.x, row_y), Point::new(right, row_y)),
            grid_stroke,
        );
    }

    let outline = CanvasPath::rectangle(screen_rect.position(), screen_rect.size());
    frame.stroke(
        &outline,
        Stroke::default().with_color(Color::WHITE).with_width(1.5),
    );

    let accent = ui.palette.accent.to_iced();
    let bracket_stroke = Stroke::default()
        .with_color(accent)
        .with_width(CORNER_STROKE_PX);
    stroke_corner_bracket(
        frame,
        Point::new(screen_rect.x, screen_rect.y),
        1.0,
        1.0,
        bracket_stroke,
    );
    stroke_corner_bracket(
        frame,
        Point::new(right, screen_rect.y),
        -1.0,
        1.0,
        bracket_stroke,
    );
    stroke_corner_bracket(
        frame,
        Point::new(screen_rect.x, bottom),
        1.0,
        -1.0,
        bracket_stroke,
    );
    stroke_corner_bracket(frame, Point::new(right, bottom), -1.0, -1.0, bracket_stroke);

    let center_h = screen_rect.x + screen_rect.width * 0.5;
    let center_v = screen_rect.y + screen_rect.height * 0.5;
    let half_len = EDGE_PILL_LEN_PX * 0.5;
    let half_thick = EDGE_PILL_THICK_PX * 0.5;
    frame.fill_rectangle(
        Point::new(center_h - half_len, screen_rect.y - half_thick),
        Size::new(EDGE_PILL_LEN_PX, EDGE_PILL_THICK_PX),
        Color::WHITE,
    );
    frame.fill_rectangle(
        Point::new(center_h - half_len, bottom - half_thick),
        Size::new(EDGE_PILL_LEN_PX, EDGE_PILL_THICK_PX),
        Color::WHITE,
    );
    frame.fill_rectangle(
        Point::new(screen_rect.x - half_thick, center_v - half_len),
        Size::new(EDGE_PILL_THICK_PX, EDGE_PILL_LEN_PX),
        Color::WHITE,
    );
    frame.fill_rectangle(
        Point::new(right - half_thick, center_v - half_len),
        Size::new(EDGE_PILL_THICK_PX, EDGE_PILL_LEN_PX),
        Color::WHITE,
    );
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

    let grid_stroke = Stroke::default()
        .with_color(Color::from_rgba(1.0, 1.0, 1.0, 0.30))
        .with_width(1.0);
    let center_stroke = Stroke::default()
        .with_color(Color::from_rgba(1.0, 1.0, 1.0, 0.55))
        .with_width(1.25);

    for idx in 1..DIVISIONS {
        let frac = (idx as f32) / (DIVISIONS as f32);
        let stroke = if idx == DIVISIONS / 2 {
            center_stroke
        } else {
            grid_stroke
        };
        let col_x = img.x + img.width * frac;
        let row_y = img.y + img.height * frac;
        frame.stroke(
            &CanvasPath::line(Point::new(col_x, img.y), Point::new(col_x, bottom)),
            stroke,
        );
        frame.stroke(
            &CanvasPath::line(Point::new(img.x, row_y), Point::new(right, row_y)),
            stroke,
        );
    }

    if let Some((start, end)) = line {
        let accent = ui.palette.accent.to_iced();
        frame.stroke(
            &CanvasPath::line(start, end),
            Stroke::default().with_color(accent).with_width(2.5),
        );
        frame.fill(&CanvasPath::circle(start, 4.5), accent);
        frame.fill(&CanvasPath::circle(end, 4.5), accent);
    }
}

#[cfg(test)]
mod tests {
    use iced::{Point, Size};
    use kadrj_viewer::{CropHandle, FitResult, OrientedRect};

    use super::{crop_rect_in_screen, hit_test_crop_handle};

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
}
