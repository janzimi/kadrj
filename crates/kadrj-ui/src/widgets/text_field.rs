//! Styled single-line text input aligned to `height_md` with accent focus rings.

use iced::widget::text_input;
use iced::{Background, Border, Element, Font, Length, Padding, Theme};

use crate::widgets::UiTheme;

pub(crate) fn text_field_padding_y(ui: &UiTheme) -> f32 {
    ((ui.tokens.control.height_md - ui.tokens.text.body * 1.3) / 2.0)
        .round()
        .max(ui.tokens.spacing.xs)
}

pub(crate) fn text_field_style(
    ui: &UiTheme,
    theme: &Theme,
    status: text_input::Status,
) -> text_input::Style {
    let pal = ui.palette;
    let radius = ui.tokens.radius.md;
    let border_width = ui.tokens.control.border_width;
    let focus_width = ui.tokens.control.focus_ring_width;

    let mut style = text_input::default(theme, status);
    style.background = Background::Color(match status {
        text_input::Status::Focused { .. } => pal.surface.to_iced(),
        _ => pal.surface_sunken.to_iced(),
    });
    style.value = if matches!(status, text_input::Status::Disabled) {
        pal.text_muted.to_iced()
    } else {
        pal.text_primary.to_iced()
    };
    style.placeholder = pal.text_muted.to_iced();
    style.selection = pal.accent.to_iced_alpha(0.35);
    let (color, width_px) = match status {
        text_input::Status::Focused { .. } => (pal.accent_border.to_iced(), focus_width),
        text_input::Status::Hovered => (pal.border_strong.to_iced(), border_width),
        text_input::Status::Active | text_input::Status::Disabled => {
            (pal.border.to_iced(), border_width)
        }
    };
    style.border = Border {
        color,
        width: width_px,
        radius: radius.into(),
    };
    style
}

#[must_use]
pub fn text_field<'a, Message, F>(
    ui: &UiTheme,
    placeholder: &str,
    value: &str,
    width: Length,
    font: Font,
    on_input: F,
) -> Element<'a, Message>
where
    Message: Clone + 'a,
    F: Fn(String) -> Message + 'a,
{
    let theme_copy = *ui;
    let v_pad = text_field_padding_y(ui);

    text_input(placeholder, value)
        .on_input(on_input)
        .font(font)
        .size(ui.tokens.text.body)
        .width(width)
        .padding(Padding::from([v_pad, ui.tokens.spacing.sm]))
        .style(move |theme, status| text_field_style(&theme_copy, theme, status))
        .into()
}
