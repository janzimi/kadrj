//! Thin right-edge overlay scrollbar for multi-page documents (PDF and multi-page TIFF).

use iced::alignment::Horizontal;
use iced::widget::canvas::{self, Action, Frame, Geometry, Path as CanvasPath};
use iced::widget::{Canvas, container};
use iced::{Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, mouse};
use kadrj_ui::UiTheme;

use crate::viewer_canvas::PDF_VIEWPORT_PADDING;

use super::{KadrjApp, Message};

const BAR_WIDTH_PX: f32 = 14.0;
const TRACK_MARGIN_Y_PX: f32 = 6.0;
const MIN_THUMB_HEIGHT_PX: f32 = 28.0;
const IDLE_THUMB_WIDTH_PX: f32 = 4.0;
const ACTIVE_THUMB_WIDTH_PX: f32 = 8.0;
const RIGHT_INSET_PX: f32 = 3.0;

#[derive(Debug, Clone, Copy)]
pub(super) struct DocScrollbarMetrics {
    pub(super) ratio: f32,
    pub(super) thumb_fraction: f32,
}

#[derive(Debug, Default)]
pub(super) struct DocScrollbarState {
    hovered: bool,
    dragging: bool,
    grab_offset_y: f32,
}

struct DocScrollbarCanvas {
    ui: UiTheme,
    metrics: DocScrollbarMetrics,
}

pub(super) fn compute_thumb_span(track_height: f32, thumb_fraction: f32, ratio: f32) -> (f32, f32) {
    let usable_h = (track_height - TRACK_MARGIN_Y_PX * 2.0).max(1.0);
    let thumb_h = (usable_h * thumb_fraction.clamp(0.05, 1.0))
        .max(MIN_THUMB_HEIGHT_PX)
        .min(usable_h);
    let travel = (usable_h - thumb_h).max(0.0);
    let thumb_top = TRACK_MARGIN_Y_PX + travel * ratio.clamp(0.0, 1.0);
    (thumb_top, thumb_h)
}

pub(super) fn ratio_from_pointer_y(
    track_height: f32,
    thumb_h: f32,
    local_y: f32,
    grab_offset_y: f32,
) -> f32 {
    let usable_h = (track_height - TRACK_MARGIN_Y_PX * 2.0).max(1.0);
    let travel = (usable_h - thumb_h).max(1.0);
    ((local_y - grab_offset_y - TRACK_MARGIN_Y_PX) / travel).clamp(0.0, 1.0)
}

impl canvas::Program<Message> for DocScrollbarCanvas {
    type State = DocScrollbarState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<Message>> {
        if matches!(event, Event::Window(iced::window::Event::Unfocused)) {
            state.dragging = false;
            state.hovered = false;
            return None;
        }
        let Event::Mouse(mouse_event) = event else {
            return None;
        };
        match mouse_event {
            mouse::Event::CursorMoved { .. } => {
                state.hovered = cursor.is_over(bounds);
                if state.dragging
                    && let Some(pos) = cursor.position()
                {
                    let local_y = pos.y - bounds.y;
                    let (_, thumb_h) = compute_thumb_span(
                        bounds.height,
                        self.metrics.thumb_fraction,
                        self.metrics.ratio,
                    );
                    let ratio =
                        ratio_from_pointer_y(bounds.height, thumb_h, local_y, state.grab_offset_y);
                    return Some(
                        Action::publish(Message::DocScrollbarSetRatio(ratio)).and_capture(),
                    );
                }
                None
            }
            mouse::Event::CursorLeft => {
                state.hovered = false;
                None
            }
            mouse::Event::ButtonPressed(mouse::Button::Left) => {
                let local = cursor.position_in(bounds)?;
                let (thumb_top, thumb_h) = compute_thumb_span(
                    bounds.height,
                    self.metrics.thumb_fraction,
                    self.metrics.ratio,
                );
                state.dragging = true;
                if local.y >= thumb_top && local.y <= thumb_top + thumb_h {
                    state.grab_offset_y = local.y - thumb_top;
                    return Some(Action::capture());
                }
                state.grab_offset_y = thumb_h * 0.5;
                let ratio =
                    ratio_from_pointer_y(bounds.height, thumb_h, local.y, state.grab_offset_y);
                Some(Action::publish(Message::DocScrollbarSetRatio(ratio)).and_capture())
            }
            mouse::Event::ButtonReleased(mouse::Button::Left) => {
                if state.dragging {
                    state.dragging = false;
                    return Some(Action::capture());
                }
                None
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let active = state.hovered || state.dragging;
        if active {
            let track_color = self.ui.palette.surface_sunken.to_iced_alpha(0.32);
            frame.fill_rectangle(Point::ORIGIN, bounds.size(), track_color);
        }
        let (thumb_top, thumb_h) = compute_thumb_span(
            bounds.height,
            self.metrics.thumb_fraction,
            self.metrics.ratio,
        );
        let thumb_w = if active {
            ACTIVE_THUMB_WIDTH_PX
        } else {
            IDLE_THUMB_WIDTH_PX
        };
        let thumb_x = (bounds.width - thumb_w - RIGHT_INSET_PX).max(1.0);
        let thumb_color = if state.dragging {
            self.ui.palette.accent.to_iced_alpha(0.85)
        } else if state.hovered {
            self.ui.palette.text_secondary.to_iced_alpha(0.68)
        } else {
            self.ui.palette.text_muted.to_iced_alpha(0.42)
        };
        let thumb_path = CanvasPath::rounded_rectangle(
            Point::new(thumb_x, thumb_top),
            Size::new(thumb_w, thumb_h),
            (thumb_w * 0.5).into(),
        );
        frame.fill(&thumb_path, thumb_color);
        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.dragging || cursor.is_over(bounds) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }
}

impl KadrjApp {
    pub(super) fn doc_scrollbar_metrics(&self) -> Option<DocScrollbarMetrics> {
        if self.is_editing_tool_active() || self.is_compress_panel_open() {
            return None;
        }
        if self.is_pdf_active()
            && let Some(layout) = &self.pdf_layout
        {
            let pad2 = PDF_VIEWPORT_PADDING * 2.0;
            let total_h = layout.total_height + pad2;
            let vp_h = self.viewport_size.height as f32;
            let max_y = (total_h - vp_h).max(0.0);
            if max_y > 1.0 {
                return Some(DocScrollbarMetrics {
                    ratio: (self.pdf_scroll_y / max_y).clamp(0.0, 1.0),
                    thumb_fraction: (vp_h / total_h.max(1.0)).clamp(0.06, 1.0),
                });
            }
        }
        let total_pages = self.total_pages();
        if total_pages > 1 {
            let ratio = (self.current_page as f32) / ((total_pages - 1) as f32);
            let thumb_fraction = (1.0 / (total_pages as f32)).clamp(0.06, 1.0);
            return Some(DocScrollbarMetrics {
                ratio: ratio.clamp(0.0, 1.0),
                thumb_fraction,
            });
        }
        None
    }

    pub(super) fn view_doc_scrollbar(&self, ui: &UiTheme) -> Option<Element<'_, Message>> {
        let metrics = self.doc_scrollbar_metrics()?;
        let bar = Canvas::new(DocScrollbarCanvas { ui: *ui, metrics })
            .width(Length::Fixed(BAR_WIDTH_PX))
            .height(Length::Fill);
        Some(
            container(bar)
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Horizontal::Right)
                .into(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{compute_thumb_span, ratio_from_pointer_y};

    #[test]
    fn scrollbar_thumb_respects_minimum_height_and_bounds() {
        let (top_start, thumb_h) = compute_thumb_span(400.0, 0.01, 0.0);
        assert!((top_start - 6.0).abs() < 1e-3);
        assert!((thumb_h - 28.0).abs() < 1e-3);

        let (top_end, thumb_h_end) = compute_thumb_span(400.0, 0.25, 1.0);
        assert!((top_end + thumb_h_end - 394.0).abs() < 1e-3);
    }

    #[test]
    fn scrollbar_pointer_ratio_roundtrips_and_clamps() {
        let (thumb_top, thumb_h) = compute_thumb_span(500.0, 0.2, 0.6);
        let recovered = ratio_from_pointer_y(500.0, thumb_h, thumb_top + 10.0, 10.0);
        assert!((recovered - 0.6).abs() < 1e-3);
        assert!(ratio_from_pointer_y(500.0, thumb_h, -50.0, 0.0).abs() < 1e-6);
        assert!((ratio_from_pointer_y(500.0, thumb_h, 999.0, 0.0) - 1.0).abs() < 1e-6);
    }
}
