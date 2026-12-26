//! Split action button with a primary trigger and secondary dropdown trigger.

mod dropdown_overlay;

use iced::advanced::layout::{self, Layout};
use iced::advanced::overlay;
use iced::advanced::renderer::{self, Renderer as _};
use iced::advanced::widget::{self, Tree};
use iced::advanced::{Clipboard, Shell, Widget};
use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Row, Space, button, container, row, text};
use iced::{
    Background, Border, Color, Element, Event, Length, Padding, Point, Rectangle, Renderer, Shadow,
    Size, Theme, Vector, mouse,
};

use crate::icons::{IconName, icon};
use crate::widgets::UiTheme;
use crate::widgets::button::{ButtonTone, button_colors, styled_button_box};

use self::dropdown_overlay::{SplitDropdownOverlay, build_split_menu_panel};

#[derive(Debug, Clone)]
pub struct SplitMenuItem<Message> {
    pub label: String,
    pub selected: bool,
    pub on_press: Message,
}

impl<Message> SplitMenuItem<Message> {
    #[must_use]
    pub fn new(label: impl Into<String>, selected: bool, on_press: Message) -> Self {
        Self {
            label: label.into(),
            selected,
            on_press,
        }
    }
}

#[must_use]
pub fn split_button<'a, Message: Clone + 'a>(
    ui: &UiTheme,
    label: impl Into<String>,
    leading_icon: Option<IconName>,
    tone: ButtonTone,
    on_primary: Option<Message>,
    on_menu: Option<Message>,
) -> Element<'a, Message> {
    let theme_copy = *ui;
    let radius = ui.tokens.radius.md;
    let height = ui.tokens.control.height_md;
    let (_, primary_fg, _) = button_colors(
        ui,
        tone,
        if on_primary.is_some() {
            button::Status::Active
        } else {
            button::Status::Disabled
        },
    );
    let (_, menu_fg, _) = button_colors(
        ui,
        tone,
        if on_menu.is_some() {
            button::Status::Active
        } else {
            button::Status::Disabled
        },
    );

    let mut primary_content = Row::new()
        .spacing(ui.tokens.spacing.xs)
        .align_y(Vertical::Center);
    if let Some(name) = leading_icon {
        primary_content = primary_content.push(icon(name, ui.tokens.control.icon_sm, primary_fg));
    }
    primary_content = primary_content.push(
        text(label.into())
            .size(ui.tokens.text.body)
            .font(ui.tokens.fonts.medium),
    );

    let primary_btn = button(
        container(primary_content)
            .height(Length::Fixed(height))
            .align_y(Vertical::Center),
    )
    .padding(Padding::from([0.0, ui.tokens.spacing.md]))
    .on_press_maybe(on_primary)
    .style(move |_theme, status| {
        let mut style = styled_button_box(&theme_copy, tone, status, radius);
        style.border.radius = iced::border::Radius {
            top_left: radius,
            top_right: 0.0,
            bottom_right: 0.0,
            bottom_left: radius,
        };
        style
    });

    let sep_color = if tone == ButtonTone::Primary {
        ui.palette.accent_text.to_iced_alpha(0.32)
    } else {
        ui.palette.border_strong.to_iced()
    };
    let sep = container(
        Space::new()
            .width(Length::Fixed(ui.tokens.control.border_width))
            .height(Length::Fixed(height)),
    )
    .style(move |_| container::Style {
        background: Some(Background::Color(sep_color)),
        ..container::Style::default()
    });

    let menu_btn = button(
        container(icon(
            IconName::ChevronDown,
            ui.tokens.control.icon_sm,
            menu_fg,
        ))
        .width(Length::Fixed(ui.tokens.control.height_sm))
        .height(Length::Fixed(height))
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center),
    )
    .padding(0)
    .on_press_maybe(on_menu)
    .style(move |_theme, status| {
        let mut style = styled_button_box(&theme_copy, tone, status, radius);
        style.border.radius = iced::border::Radius {
            top_left: 0.0,
            top_right: radius,
            bottom_right: radius,
            bottom_left: 0.0,
        };
        style
    });

    row![primary_btn, sep, menu_btn]
        .align_y(Vertical::Center)
        .into()
}

#[must_use]
pub fn split_dropdown_button<'a, Message: Clone + 'a>(
    ui: &UiTheme,
    label: impl Into<String>,
    leading_icon: Option<IconName>,
    tone: ButtonTone,
    width: Length,
    on_primary: Option<Message>,
    items: Vec<SplitMenuItem<Message>>,
) -> Element<'a, Message> {
    let theme_copy = *ui;
    let radius = ui.tokens.radius.sm;
    let height = ui.tokens.control.height_md;
    let menu_enabled = on_primary.is_some() && !items.is_empty();
    let (_, primary_fg, _) = button_colors(
        ui,
        tone,
        if on_primary.is_some() {
            button::Status::Active
        } else {
            button::Status::Disabled
        },
    );
    let (_, menu_fg, _) = button_colors(
        ui,
        tone,
        if menu_enabled {
            button::Status::Active
        } else {
            button::Status::Disabled
        },
    );

    let mut primary_content = Row::new()
        .spacing(ui.tokens.spacing.xs)
        .align_y(Vertical::Center);
    if let Some(name) = leading_icon {
        primary_content = primary_content.push(icon(name, ui.tokens.control.icon_sm, primary_fg));
    }
    primary_content = primary_content.push(
        text(label.into())
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.semibold)
            .wrapping(text::Wrapping::None),
    );

    let fill_len = if width == Length::Shrink {
        Length::Shrink
    } else {
        Length::Fill
    };
    let primary_btn = button(
        container(primary_content)
            .width(fill_len)
            .height(Length::Fixed(height))
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
    )
    .width(fill_len)
    .padding(Padding::from([0.0, ui.tokens.spacing.sm]))
    .on_press_maybe(on_primary)
    .style(move |_theme, status| {
        let mut style = styled_button_box(&theme_copy, tone, status, radius);
        style.border.radius = iced::border::Radius {
            top_left: radius,
            top_right: 0.0,
            bottom_right: 0.0,
            bottom_left: radius,
        };
        style
    });

    let chevron_icon: Element<'a, Message> = container(icon(
        IconName::ChevronDown,
        ui.tokens.control.icon_sm,
        menu_fg,
    ))
    .width(Length::Fill)
    .height(Length::Fill)
    .align_x(Horizontal::Center)
    .align_y(Vertical::Center)
    .into();

    Element::new(SplitDropdown {
        ui: *ui,
        tone,
        width,
        height,
        radius,
        menu_enabled,
        primary: primary_btn.into(),
        chevron_icon,
        menu: build_split_menu_panel(ui, items),
    })
}

fn split_primary_width_bounds(
    width: Length,
    height: f32,
    limits: layout::Limits,
    extra_w: f32,
) -> (f32, f32) {
    match width {
        Length::Shrink => {
            let min_w = (limits.min().width - extra_w).max(0.0);
            let max_w = (limits.max().width - extra_w).max(min_w);
            (min_w, max_w)
        }
        Length::Fixed(px) => {
            let target_w = px.clamp(limits.min().width, limits.max().width);
            let inner_w = (target_w - extra_w).max(0.0);
            (inner_w, inner_w)
        }
        Length::Fill | Length::FillPortion(_) => {
            let resolved = limits.resolve(width, Length::Fixed(height), Size::ZERO);
            let inner_w = (resolved.width - extra_w).max(0.0);
            (inner_w, inner_w)
        }
    }
}

#[derive(Default)]
struct SplitDropdownState {
    is_open: bool,
}

struct SplitDropdown<'a, Message> {
    ui: UiTheme,
    tone: ButtonTone,
    width: Length,
    height: f32,
    radius: f32,
    menu_enabled: bool,
    primary: Element<'a, Message>,
    chevron_icon: Element<'a, Message>,
    menu: Element<'a, Message>,
}

impl<Message> Widget<Message, Theme, Renderer> for SplitDropdown<'_, Message> {
    fn tag(&self) -> widget::tree::Tag {
        widget::tree::Tag::of::<SplitDropdownState>()
    }

    fn state(&self) -> widget::tree::State {
        widget::tree::State::new(SplitDropdownState::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![
            Tree::new(&self.primary),
            Tree::new(&self.chevron_icon),
            Tree::new(&self.menu),
        ]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&[&self.primary, &self.chevron_icon, &self.menu]);
    }

    fn size(&self) -> Size<Length> {
        Size::new(self.width, Length::Fixed(self.height))
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let sep_w = self.ui.tokens.control.border_width;
        let chevron_w = self.ui.tokens.control.height_sm;
        let (primary_min_w, primary_max_w) =
            split_primary_width_bounds(self.width, self.height, *limits, sep_w + chevron_w);
        let primary_limits = layout::Limits::new(
            Size::new(primary_min_w, self.height),
            Size::new(primary_max_w, self.height),
        );
        let primary_node =
            self.primary
                .as_widget_mut()
                .layout(&mut tree.children[0], renderer, &primary_limits);
        let primary_w = primary_node.size().width;
        let chevron_limits = layout::Limits::new(
            Size::new(chevron_w, self.height),
            Size::new(chevron_w, self.height),
        );
        let chevron_node = self
            .chevron_icon
            .as_widget_mut()
            .layout(&mut tree.children[1], renderer, &chevron_limits)
            .move_to(Point::new(primary_w + sep_w, 0.0));
        let total_size = Size::new(primary_w + sep_w + chevron_w, self.height);
        layout::Node::with_children(total_size, vec![primary_node, chevron_node])
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<SplitDropdownState>();
        if !self.menu_enabled {
            state.is_open = false;
        }
        let mut children = layout.children();
        let Some(primary_layout) = children.next() else {
            return;
        };
        let Some(chevron_layout) = children.next() else {
            return;
        };
        if self.menu_enabled
            && matches!(
                event,
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
            )
            && cursor.is_over(chevron_layout.bounds())
        {
            state.is_open = !state.is_open;
            shell.request_redraw();
            shell.capture_event();
            return;
        }
        self.primary.as_widget_mut().update(
            &mut tree.children[0],
            event,
            primary_layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let mut children = layout.children();
        let Some(primary_layout) = children.next() else {
            return mouse::Interaction::None;
        };
        let Some(chevron_layout) = children.next() else {
            return mouse::Interaction::None;
        };
        if self.menu_enabled && cursor.is_over(chevron_layout.bounds()) {
            return mouse::Interaction::Pointer;
        }
        self.primary.as_widget().mouse_interaction(
            &tree.children[0],
            primary_layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<SplitDropdownState>();
        let mut children = layout.children();
        let Some(primary_layout) = children.next() else {
            return;
        };
        let Some(chevron_layout) = children.next() else {
            return;
        };
        self.primary.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            primary_layout,
            cursor,
            viewport,
        );
        let sep_color = if self.tone == ButtonTone::Primary {
            self.ui.palette.accent_text.to_iced_alpha(0.32)
        } else {
            self.ui.palette.border_strong.to_iced()
        };
        let sep_bounds = Rectangle {
            x: primary_layout.bounds().x + primary_layout.bounds().width,
            y: primary_layout.bounds().y,
            width: self.ui.tokens.control.border_width,
            height: primary_layout.bounds().height,
        };
        renderer.fill_quad(
            renderer::Quad {
                bounds: sep_bounds,
                border: Border::default(),
                shadow: Shadow::default(),
                snap: true,
            },
            Background::Color(sep_color),
        );
        let chevron_bounds = chevron_layout.bounds();
        let chevron_status = if !self.menu_enabled {
            button::Status::Disabled
        } else if state.is_open {
            button::Status::Pressed
        } else if cursor.is_over(chevron_bounds) {
            button::Status::Hovered
        } else {
            button::Status::Active
        };
        let mut btn_style = styled_button_box(&self.ui, self.tone, chevron_status, self.radius);
        btn_style.border.radius = iced::border::Radius {
            top_left: 0.0,
            top_right: self.radius,
            bottom_right: self.radius,
            bottom_left: 0.0,
        };
        renderer.fill_quad(
            renderer::Quad {
                bounds: chevron_bounds,
                border: btn_style.border,
                shadow: btn_style.shadow,
                snap: true,
            },
            btn_style
                .background
                .unwrap_or(Background::Color(Color::TRANSPARENT)),
        );
        self.chevron_icon.as_widget().draw(
            &tree.children[1],
            renderer,
            theme,
            style,
            chevron_layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        _renderer: &Renderer,
        _viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let state = tree.state.downcast_mut::<SplitDropdownState>();
        if !state.is_open || !self.menu_enabled {
            return None;
        }
        let anchor = layout.bounds() + translation;
        Some(overlay::Element::new(Box::new(SplitDropdownOverlay {
            content: &mut self.menu,
            tree: &mut tree.children[2],
            is_open: &mut state.is_open,
            anchor,
            min_width: self.ui.tokens.scaled(196.0).max(anchor.width),
            gap: self.ui.tokens.spacing.xs,
        })))
    }
}

#[cfg(test)]
mod tests {
    use iced::advanced::layout;
    use iced::{Length, Size};

    use super::split_primary_width_bounds;

    #[test]
    fn split_primary_width_bounds_handles_shrink_fixed_and_fill() {
        let limits = layout::Limits::new(Size::ZERO, Size::new(400.0, 40.0));

        let (shrink_min, shrink_max) =
            split_primary_width_bounds(Length::Shrink, 32.0, limits, 25.0);
        assert!((shrink_min - 0.0).abs() < 1e-3);
        assert!((shrink_max - 375.0).abs() < 1e-3);

        let (fixed_min, fixed_max) =
            split_primary_width_bounds(Length::Fixed(180.0), 32.0, limits, 25.0);
        assert!((fixed_min - 155.0).abs() < 1e-3);
        assert!((fixed_max - 155.0).abs() < 1e-3);

        let (fill_min, fill_max) = split_primary_width_bounds(Length::Fill, 32.0, limits, 25.0);
        assert!((fill_min - 375.0).abs() < 1e-3);
        assert!((fill_max - 375.0).abs() < 1e-3);
    }
}
