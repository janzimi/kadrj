//! Overlay menu and viewport-aware placement for `split_dropdown_button`.

use iced::advanced::layout::{self, Layout};
use iced::advanced::overlay;
use iced::advanced::renderer;
use iced::advanced::widget::Tree;
use iced::advanced::{Clipboard, Shell};
use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Column, Space, button, container, row, text};
use iced::{
    Background, Border, Color, Element, Event, Length, Padding, Point, Rectangle, Renderer, Shadow,
    Size, Theme, Vector, keyboard, mouse, window,
};

use crate::icons::{IconName, icon};
use crate::widgets::UiTheme;

use super::SplitMenuItem;

const MENU_EDGE_MARGIN: f32 = 4.0;

pub(super) fn compute_menu_width(min_width: f32, viewport_width: f32) -> f32 {
    let avail_w = (viewport_width - MENU_EDGE_MARGIN * 2.0).max(1.0);
    min_width.min(avail_w)
}

pub(super) fn compute_menu_position(
    anchor: Rectangle,
    menu_size: Size,
    viewport: Size,
    gap: f32,
) -> Point {
    let space_below = viewport.height - (anchor.y + anchor.height + gap);
    let space_above = anchor.y - gap;
    let max_y = (viewport.height - menu_size.height - MENU_EDGE_MARGIN).max(MENU_EDGE_MARGIN);
    let pos_y = if space_below >= menu_size.height || space_below >= space_above {
        (anchor.y + anchor.height + gap).min(max_y)
    } else {
        (anchor.y - gap - menu_size.height).max(MENU_EDGE_MARGIN)
    };
    let max_x = (viewport.width - menu_size.width - MENU_EDGE_MARGIN).max(MENU_EDGE_MARGIN);
    let pos_x = (anchor.x + anchor.width - menu_size.width).clamp(MENU_EDGE_MARGIN, max_x);
    Point::new(pos_x, pos_y)
}

pub(super) fn build_split_menu_panel<'a, Message: Clone + 'a>(
    ui: &UiTheme,
    items: Vec<SplitMenuItem<Message>>,
) -> Element<'a, Message> {
    let pal = ui.palette;
    let elev = ui.tokens.elevation;
    let bg = pal.overlay_surface.to_iced();
    let border_col = pal.overlay_border.to_iced();
    let hover_bg = if pal.variant.is_light() {
        pal.nav_active.to_iced()
    } else {
        pal.overlay_border.to_iced()
    };
    let text_col = pal.overlay_text.to_iced();
    let accent_col = pal.accent_fg.to_iced();
    let item_radius = ui.tokens.radius.sm;
    let menu_radius = ui.tokens.radius.md;
    let border_width = ui.tokens.control.border_width;
    let shadow = Shadow {
        color: pal.shadow_color.to_iced_alpha(pal.toast_shadow_alpha),
        offset: Vector::new(0.0, elev.toast_offset_y),
        blur_radius: elev.toast_blur,
    };

    let mut col = Column::new().spacing(2);
    for item in items {
        let check_slot: Element<'a, Message> = if item.selected {
            icon(IconName::Check, ui.tokens.scaled(12.0), accent_col).into()
        } else {
            Space::new().into()
        };
        let fg = if item.selected { accent_col } else { text_col };
        let row_content = row![
            container(check_slot)
                .width(Length::Fixed(ui.tokens.scaled(14.0)))
                .align_x(Horizontal::Center)
                .align_y(Vertical::Center),
            text(item.label)
                .size(ui.tokens.text.caption)
                .font(if item.selected {
                    ui.tokens.fonts.semibold
                } else {
                    ui.tokens.fonts.regular
                })
                .wrapping(text::Wrapping::None)
                .color(fg),
        ]
        .spacing(6)
        .align_y(Vertical::Center);

        col = col.push(
            button(row_content)
                .width(Length::Fill)
                .padding(Padding::from([5.0, 8.0]))
                .on_press(item.on_press)
                .style(move |_, status| {
                    let hovered =
                        matches!(status, button::Status::Hovered | button::Status::Pressed);
                    button::Style {
                        background: Some(Background::Color(if hovered {
                            hover_bg
                        } else {
                            Color::TRANSPARENT
                        })),
                        text_color: fg,
                        border: Border {
                            radius: item_radius.into(),
                            ..Border::default()
                        },
                        ..button::Style::default()
                    }
                }),
        );
    }

    container(col)
        .padding(4.0)
        .style(move |_| container::Style {
            background: Some(Background::Color(bg)),
            border: Border {
                color: border_col,
                width: border_width,
                radius: menu_radius.into(),
            },
            shadow,
            ..container::Style::default()
        })
        .into()
}

pub(super) struct SplitDropdownOverlay<'a, 'b, Message> {
    pub(super) content: &'b mut Element<'a, Message>,
    pub(super) tree: &'b mut Tree,
    pub(super) is_open: &'b mut bool,
    pub(super) anchor: Rectangle,
    pub(super) min_width: f32,
    pub(super) gap: f32,
}

impl<Message> overlay::Overlay<Message, Theme, Renderer> for SplitDropdownOverlay<'_, '_, Message> {
    fn layout(&mut self, renderer: &Renderer, bounds: Size) -> layout::Node {
        let menu_w = compute_menu_width(self.min_width, bounds.width);
        let max_h = (bounds.height - MENU_EDGE_MARGIN * 2.0).max(40.0);
        let limits = layout::Limits::new(Size::new(menu_w, 0.0), Size::new(menu_w, max_h));
        let node = self
            .content
            .as_widget_mut()
            .layout(self.tree, renderer, &limits);
        let pos = compute_menu_position(self.anchor, node.size(), bounds, self.gap);
        node.move_to(pos)
    }

    fn draw(
        &self,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        let bounds = layout.bounds();
        self.content
            .as_widget()
            .draw(self.tree, renderer, theme, style, layout, cursor, &bounds);
    }

    fn update(
        &mut self,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
    ) {
        if matches!(
            event,
            Event::Window(window::Event::Unfocused | window::Event::Resized(_))
        ) {
            *self.is_open = false;
            shell.request_redraw();
            return;
        }
        if matches!(
            event,
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(keyboard::key::Named::Escape),
                ..
            })
        ) {
            *self.is_open = false;
            shell.request_redraw();
            shell.capture_event();
            return;
        }
        let bounds = layout.bounds();
        if matches!(
            event,
            Event::Mouse(mouse::Event::ButtonPressed(
                mouse::Button::Left | mouse::Button::Right
            ))
        ) && !cursor.is_over(bounds)
        {
            *self.is_open = false;
            shell.request_redraw();
            if cursor.is_over(self.anchor) {
                shell.capture_event();
            }
            return;
        }
        self.content.as_widget_mut().update(
            self.tree, event, layout, cursor, renderer, clipboard, shell, &bounds,
        );
        if matches!(
            event,
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
        ) && cursor.is_over(bounds)
            && shell.is_event_captured()
        {
            *self.is_open = false;
            shell.request_redraw();
        }
    }

    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let bounds = layout.bounds();
        self.content
            .as_widget()
            .mouse_interaction(self.tree, layout, cursor, &bounds, renderer)
    }
}

#[cfg(test)]
mod tests {
    use iced::{Point, Rectangle, Size};

    use super::{compute_menu_position, compute_menu_width};

    #[test]
    fn menu_opens_below_when_space_allows_and_flips_above_near_bottom() {
        let viewport = Size::new(1024.0, 680.0);
        let menu_size = Size::new(180.0, 96.0);

        let top_anchor = Rectangle::new(Point::new(800.0, 48.0), Size::new(180.0, 32.0));
        let pos_below = compute_menu_position(top_anchor, menu_size, viewport, 4.0);
        assert!((pos_below.y - 84.0).abs() < 0.1);
        assert!((pos_below.x - 800.0).abs() < 0.1);

        let bottom_anchor = Rectangle::new(Point::new(800.0, 636.0), Size::new(180.0, 32.0));
        let pos_above = compute_menu_position(bottom_anchor, menu_size, viewport, 4.0);
        assert!((pos_above.y - (636.0 - 4.0 - 96.0)).abs() < 0.1);
    }

    #[test]
    fn menu_clamps_horizontally_within_viewport() {
        let viewport = Size::new(400.0, 600.0);
        let menu_size = Size::new(180.0, 80.0);
        let left_anchor = Rectangle::new(Point::new(10.0, 100.0), Size::new(80.0, 32.0));
        let pos = compute_menu_position(left_anchor, menu_size, viewport, 4.0);
        assert!(pos.x >= 4.0);
        assert!(pos.x + menu_size.width <= viewport.width - 4.0);
    }

    #[test]
    fn menu_width_matches_anchor_without_stretching_across_viewport() {
        assert!((compute_menu_width(196.0, 1280.0) - 196.0).abs() < 0.1);
        assert!((compute_menu_width(240.0, 180.0) - 172.0).abs() < 0.1);
    }
}
