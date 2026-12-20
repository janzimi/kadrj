//! Split action button with a primary trigger and secondary dropdown trigger.

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Row, Space, button, container, row, text};
use iced::{Background, Element, Length, Padding};

use crate::icons::{IconName, icon};
use crate::widgets::UiTheme;
use crate::widgets::button::{ButtonTone, button_colors, styled_button_box};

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
