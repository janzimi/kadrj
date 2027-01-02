//! Lightweight vector canvas overlay for live drawing & highlighting over images and PDF pages.

use iced::widget::canvas::{self, Frame, Geometry, LineCap, LineJoin, Path as CanvasPath, Stroke};
use iced::{Color, Point, Rectangle, Renderer, Theme, mouse};
use kadrj_viewer::{AnnotationStroke, FitResult};

use crate::edit_canvas::image_dest_rect;

fn draw_single_stroke(frame: &mut Frame, rect: Rectangle, stroke: &AnnotationStroke) {
    if stroke.points.is_empty() {
        return;
    }
    let min_side = rect.width.min(rect.height).max(1.0);
    let width_px = (stroke.width_ratio * min_side).max(1.5);
    let color = Color::from_rgba(
        f32::from(stroke.color_rgb[0]) / 255.0,
        f32::from(stroke.color_rgb[1]) / 255.0,
        f32::from(stroke.color_rgb[2]) / 255.0,
        stroke.alpha(),
    );
    let to_pt = |(norm_x, norm_y): (f32, f32)| {
        Point::new(
            rect.x + norm_x.clamp(0.0, 1.0) * rect.width,
            rect.y + norm_y.clamp(0.0, 1.0) * rect.height,
        )
    };
    if stroke.points.len() == 1 {
        frame.fill(
            &CanvasPath::circle(to_pt(stroke.points[0]), width_px * 0.5),
            color,
        );
        return;
    }
    let path = CanvasPath::new(|builder| {
        builder.move_to(to_pt(stroke.points[0]));
        for &pt in &stroke.points[1..] {
            builder.line_to(to_pt(pt));
        }
    });
    let mut style = Stroke::default().with_color(color).with_width(width_px);
    style.line_cap = LineCap::Round;
    style.line_join = LineJoin::Round;
    frame.stroke(&path, style);
}

pub(crate) fn draw_annotation_strokes_for_page(
    frame: &mut Frame,
    page_rect: Rectangle,
    page_index: usize,
    strokes: &[AnnotationStroke],
    active: Option<&AnnotationStroke>,
) {
    for stroke in strokes {
        if stroke.page_index == page_index {
            draw_single_stroke(frame, page_rect, stroke);
        }
    }
    if let Some(live) = active
        && live.page_index == page_index
    {
        draw_single_stroke(frame, page_rect, live);
    }
}

pub(crate) struct ImageAnnotateOverlayCanvas<'a> {
    pub(crate) fit: FitResult,
    pub(crate) strokes: &'a [AnnotationStroke],
    pub(crate) active: Option<&'a AnnotationStroke>,
}

impl<Message> canvas::Program<Message> for ImageAnnotateOverlayCanvas<'_> {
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
        let dest = image_dest_rect(bounds.size(), self.fit);
        frame.with_clip(dest, |clipped| {
            draw_annotation_strokes_for_page(clipped, dest, 0, self.strokes, self.active);
        });
        vec![frame.into_geometry()]
    }
}
