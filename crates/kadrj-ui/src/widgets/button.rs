//! Action and icon buttons styled via `ThemePalette` and `UiTokens`.

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Row, button, container, text};
use iced::{Background, Border, Color, Element, Length, Padding};

use crate::icons::{IconName, icon};
use crate::widgets::UiTheme;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonTone {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

pub(crate) fn button_colors(
    ui: &UiTheme,
    tone: ButtonTone,
    status: button::Status,
) -> (Color, Color, Color) {
    let pal = ui.palette;

    if tone == ButtonTone::Ghost {
        return match status {
            button::Status::Active => (
                Color::TRANSPARENT,
                pal.text_secondary.to_iced(),
                Color::TRANSPARENT,
            ),
            button::Status::Hovered => (
                pal.surface_hover.to_iced(),
                pal.text_primary.to_iced(),
                Color::TRANSPARENT,
            ),
            button::Status::Pressed => (
                pal.surface_pressed.to_iced(),
                pal.text_primary.to_iced(),
                Color::TRANSPARENT,
            ),
            button::Status::Disabled => (
                Color::TRANSPARENT,
                pal.text_muted.to_iced(),
                Color::TRANSPARENT,
            ),
        };
    }

    let (base_bg, hover_bg, pressed_bg, fg, border) = match tone {
        ButtonTone::Primary => (
            pal.accent,
            pal.accent_hover,
            pal.accent_pressed,
            pal.accent_text,
            pal.accent_border,
        ),
        ButtonTone::Secondary => (
            pal.surface_raised,
            pal.surface_hover,
            pal.surface_pressed,
            pal.text_primary,
            pal.border_strong,
        ),
        ButtonTone::Danger => (
            pal.surface_raised,
            pal.danger.mix_toward(pal.surface, 0.84),
            pal.danger.mix_toward(pal.surface, 0.76),
            pal.danger,
            pal.danger.mix_toward(pal.border, 0.45),
        ),
        ButtonTone::Ghost => unreachable!(),
    };

    match status {
        button::Status::Active => (base_bg.to_iced(), fg.to_iced(), border.to_iced()),
        button::Status::Hovered => (hover_bg.to_iced(), fg.to_iced(), border.to_iced()),
        button::Status::Pressed => (pressed_bg.to_iced(), fg.to_iced(), border.to_iced()),
        button::Status::Disabled => (
            pal.surface_sunken.to_iced(),
            pal.text_muted.to_iced(),
            pal.border.to_iced(),
        ),
    }
}

pub(crate) fn styled_button_box(
    ui: &UiTheme,
    tone: ButtonTone,
    status: button::Status,
    radius: f32,
) -> button::Style {
    let (bg, fg, border_color) = button_colors(ui, tone, status);
    let border_width = if tone == ButtonTone::Ghost {
        0.0
    } else {
        ui.tokens.control.border_width
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: fg,
        border: Border {
            color: border_color,
            width: border_width,
            radius: radius.into(),
        },
        ..button::Style::default()
    }
}

#[must_use]
pub fn action_button<'a, Message: Clone + 'a>(
    ui: &UiTheme,
    label: impl Into<String>,
    leading_icon: Option<IconName>,
    tone: ButtonTone,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let theme_copy = *ui;
    let (_, fg_color, _) = button_colors(
        ui,
        tone,
        if on_press.is_some() {
            button::Status::Active
        } else {
            button::Status::Disabled
        },
    );

    let mut inner = Row::new()
        .spacing(ui.tokens.spacing.xs)
        .align_y(Vertical::Center);
    if let Some(name) = leading_icon {
        inner = inner.push(icon(name, ui.tokens.control.icon_sm, fg_color));
    }
    inner = inner.push(
        text(label.into())
            .size(ui.tokens.text.body)
            .font(ui.tokens.fonts.medium),
    );

    let radius = ui.tokens.radius.md;
    button(
        container(inner)
            .height(Length::Fixed(ui.tokens.control.height_md))
            .align_y(Vertical::Center),
    )
    .padding(Padding::from([0.0, ui.tokens.spacing.md]))
    .on_press_maybe(on_press)
    .style(move |_theme, status| styled_button_box(&theme_copy, tone, status, radius))
    .into()
}

#[must_use]
pub fn icon_button<'a, Message: Clone + 'a>(
    ui: &UiTheme,
    icon_name: IconName,
    tone: ButtonTone,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let theme_copy = *ui;
    let (_, fg_color, _) = button_colors(
        ui,
        tone,
        if on_press.is_some() {
            button::Status::Active
        } else {
            button::Status::Disabled
        },
    );
    let side = ui.tokens.control.height_md;
    let radius = ui.tokens.radius.md;

    button(
        container(icon(icon_name, ui.tokens.control.icon_md, fg_color))
            .width(Length::Fixed(side))
            .height(Length::Fixed(side))
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
    )
    .padding(0)
    .on_press_maybe(on_press)
    .style(move |_theme, status| styled_button_box(&theme_copy, tone, status, radius))
    .into()
}
