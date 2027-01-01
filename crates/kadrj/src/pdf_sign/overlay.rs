//! Interactive PDF signature stamp overlay rendering, DPI-snapped hit testing, and drag math.

use iced::widget::canvas::{self, Frame, Image as CanvasImage, Path as CanvasPath};
use iced::widget::image::Handle as ImageHandle;
use iced::{Color, Point, Rectangle, Size, mouse};
use kadrj_ui::UiTheme;
use kadrj_viewer::{NormalizedStampRect, SignDragHandle};

use crate::viewer_canvas::{
    CanvasEvent, PdfDrawData, pdf_page_screen_rect, pdf_page_uv_at, pdf_page_uv_for,
};

#[derive(Debug, Clone, Copy)]
pub(crate) struct PdfStampDrag {
    pub(crate) page_index: usize,
    pub(crate) handle: SignDragHandle,
    pub(crate) start_uv: (f32, f32),
    pub(crate) orig_rect: NormalizedStampRect,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PdfPlacedStampOverlay<'a> {
    pub(crate) page_index: usize,
    pub(crate) rect: NormalizedStampRect,
    pub(crate) handle: &'a ImageHandle,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum StampPressOutcome {
    NotHandled,
    StartedDrag,
    PlaceAt(CanvasEvent),
}

pub(crate) fn stamp_screen_rect_on_page(
    page_rect: Rectangle,
    stamp_rect: NormalizedStampRect,
) -> Rectangle {
    Rectangle::new(
        Point::new(
            page_rect.x + stamp_rect.left * page_rect.width,
            page_rect.y + stamp_rect.top * page_rect.height,
        ),
        Size::new(
            (stamp_rect.width * page_rect.width).max(4.0),
            (stamp_rect.height * page_rect.height).max(4.0),
        ),
    )
}

fn pdf_stamp_screen_rect(
    pdf: &PdfDrawData<'_>,
    bounds: Rectangle,
    page_index: usize,
    stamp_rect: NormalizedStampRect,
) -> Option<Rectangle> {
    let page_rect = pdf_page_screen_rect(pdf, bounds, page_index)?;
    Some(stamp_screen_rect_on_page(page_rect, stamp_rect))
}

pub(crate) fn hit_test_stamp_handle(cursor: Point, rect: Rectangle) -> Option<SignDragHandle> {
    const STAMP_CORNER_HIT_PX: f32 = 12.0;
    let right = rect.x + rect.width;
    let bottom = rect.y + rect.height;
    for (handle, corner) in [
        (SignDragHandle::NorthWest, Point::new(rect.x, rect.y)),
        (SignDragHandle::NorthEast, Point::new(right, rect.y)),
        (SignDragHandle::SouthWest, Point::new(rect.x, bottom)),
        (SignDragHandle::SouthEast, Point::new(right, bottom)),
    ] {
        if (cursor.x - corner.x).hypot(cursor.y - corner.y) <= STAMP_CORNER_HIT_PX {
            return Some(handle);
        }
    }
    if cursor.x >= rect.x && cursor.x <= right && cursor.y >= rect.y && cursor.y <= bottom {
        return Some(SignDragHandle::Move);
    }
    None
}

pub(crate) const fn stamp_handle_cursor(handle: SignDragHandle) -> mouse::Interaction {
    match handle {
        SignDragHandle::Move => mouse::Interaction::Move,
        SignDragHandle::NorthWest | SignDragHandle::SouthEast => {
            mouse::Interaction::ResizingDiagonallyDown
        }
        SignDragHandle::NorthEast | SignDragHandle::SouthWest => {
            mouse::Interaction::ResizingDiagonallyUp
        }
    }
}

pub(crate) fn hover_stamp_cursor(
    pdf: &PdfDrawData<'_>,
    bounds: Rectangle,
    local: Point,
) -> Option<mouse::Interaction> {
    if let Some((page_index, stamp_rect)) = pdf.placed_stamp
        && let Some(screen_rect) = pdf_stamp_screen_rect(pdf, bounds, page_index, stamp_rect)
        && let Some(handle) = hit_test_stamp_handle(local, screen_rect)
    {
        return Some(stamp_handle_cursor(handle));
    }
    if pdf.sign_place_enabled && pdf_page_uv_at(pdf, bounds, local).is_some() {
        return Some(mouse::Interaction::Crosshair);
    }
    None
}

pub(crate) fn try_start_stamp_interaction(
    pdf: &PdfDrawData<'_>,
    bounds: Rectangle,
    local: Point,
    drag_slot: &mut Option<PdfStampDrag>,
) -> StampPressOutcome {
    if let Some((page_index, stamp_rect)) = pdf.placed_stamp
        && let Some(screen_rect) = pdf_stamp_screen_rect(pdf, bounds, page_index, stamp_rect)
        && let Some(handle) = hit_test_stamp_handle(local, screen_rect)
        && let Some((start_u, start_v)) = pdf_page_uv_for(pdf, bounds, page_index, local)
    {
        *drag_slot = Some(PdfStampDrag {
            page_index,
            handle,
            start_uv: (start_u, start_v),
            orig_rect: stamp_rect,
        });
        return StampPressOutcome::StartedDrag;
    }
    if pdf.sign_place_enabled
        && let Some((page_index, norm_x, norm_y)) = pdf_page_uv_at(pdf, bounds, local)
    {
        return StampPressOutcome::PlaceAt(CanvasEvent::PdfStampPlaceAt {
            page_index,
            center_u: norm_x,
            center_v: norm_y,
        });
    }
    StampPressOutcome::NotHandled
}

pub(crate) fn stamp_drag_move_event(
    pdf: &PdfDrawData<'_>,
    bounds: Rectangle,
    drag: PdfStampDrag,
    local: Point,
) -> Option<CanvasEvent> {
    let (current_u, current_v) = pdf_page_uv_for(pdf, bounds, drag.page_index, local)?;
    Some(CanvasEvent::PdfStampDragUpdate {
        page_index: drag.page_index,
        handle: drag.handle,
        start_u: drag.start_uv.0,
        start_v: drag.start_uv.1,
        current_u,
        current_v,
        orig_rect: drag.orig_rect,
    })
}

pub(crate) fn draw_pdf_placed_stamp(
    frame: &mut Frame,
    ui: &UiTheme,
    stamp: PdfPlacedStampOverlay<'_>,
    page_index: usize,
    page_rect: Rectangle,
) {
    if stamp.page_index != page_index {
        return;
    }
    let stamp_rect = stamp_screen_rect_on_page(page_rect, stamp.rect);
    frame.draw_image(stamp_rect, CanvasImage::new(stamp.handle.clone()));
    let accent = ui.palette.accent.to_iced();
    let outline = CanvasPath::rectangle(stamp_rect.position(), stamp_rect.size());
    frame.stroke(
        &outline,
        canvas::Stroke::default()
            .with_color(Color::from_rgba(0.0, 0.0, 0.0, 0.55))
            .with_width(3.0),
    );
    frame.stroke(
        &outline,
        canvas::Stroke::default().with_color(accent).with_width(1.5),
    );
    let handle_side = 8.0_f32;
    let half = handle_side * 0.5;
    let right = stamp_rect.x + stamp_rect.width;
    let bottom = stamp_rect.y + stamp_rect.height;
    for pt in [
        Point::new(stamp_rect.x, stamp_rect.y),
        Point::new(right, stamp_rect.y),
        Point::new(stamp_rect.x, bottom),
        Point::new(right, bottom),
    ] {
        frame.fill_rectangle(
            Point::new(pt.x - half - 1.0, pt.y - half - 1.0),
            Size::new(handle_side + 2.0, handle_side + 2.0),
            Color::WHITE,
        );
        frame.fill_rectangle(
            Point::new(pt.x - half, pt.y - half),
            Size::new(handle_side, handle_side),
            accent,
        );
    }
}

#[cfg(test)]
mod tests {
    use iced::{Point, Rectangle, Size};
    use kadrj_pdf::PdfLayoutPage;
    use kadrj_viewer::{NormalizedStampRect, SignDragHandle};

    use super::{hit_test_stamp_handle, stamp_screen_rect_on_page};
    use crate::viewer_canvas::snap_pdf_page_rect;

    #[test]
    fn hit_test_stamp_handle_detects_corners_and_body() {
        let rect = Rectangle::new(Point::new(100.0, 200.0), Size::new(180.0, 80.0));
        assert_eq!(
            hit_test_stamp_handle(Point::new(102.0, 201.0), rect),
            Some(SignDragHandle::NorthWest)
        );
        assert_eq!(
            hit_test_stamp_handle(Point::new(280.0, 200.0), rect),
            Some(SignDragHandle::NorthEast)
        );
        assert_eq!(
            hit_test_stamp_handle(Point::new(100.0, 280.0), rect),
            Some(SignDragHandle::SouthWest)
        );
        assert_eq!(
            hit_test_stamp_handle(Point::new(278.0, 279.0), rect),
            Some(SignDragHandle::SouthEast)
        );
        assert_eq!(
            hit_test_stamp_handle(Point::new(190.0, 240.0), rect),
            Some(SignDragHandle::Move)
        );
        assert_eq!(hit_test_stamp_handle(Point::new(40.0, 40.0), rect), None);
    }

    #[test]
    fn stamp_rect_aligns_with_snapped_page_on_fractional_dpi() {
        let page = PdfLayoutPage {
            page_index: 0,
            left: 17.4,
            top: 23.6,
            width: 595.0,
            height: 842.0,
        };
        let stamp = NormalizedStampRect {
            left: 0.5,
            top: 0.75,
            width: 0.3,
            height: 0.12,
        };
        for scale in [1.0_f32, 1.25, 1.5] {
            let (page_rect, _, _) =
                snap_pdf_page_rect(Point::new(41.0, 36.0), (12.2, -4.8), &page, scale);
            let screen = stamp_screen_rect_on_page(page_rect, stamp);
            let top_left = Point::new(screen.x, screen.y);
            let bottom_right = Point::new(screen.x + screen.width, screen.y + screen.height);
            assert_eq!(
                hit_test_stamp_handle(top_left, screen),
                Some(SignDragHandle::NorthWest)
            );
            assert_eq!(
                hit_test_stamp_handle(bottom_right, screen),
                Some(SignDragHandle::SouthEast)
            );
        }
    }
}
