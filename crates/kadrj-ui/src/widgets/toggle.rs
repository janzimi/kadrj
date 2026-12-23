//! Pill toggle switch with scalable padding and disabled state support.

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Space, button, container};
use iced::{Background, Border, Color, Element, Length};

use crate::widgets::UiTheme;

#[must_use]
pub fn toggle_switch<'a, Message: Clone + 'a>(
    ui: &UiTheme,
    checked: bool,
    on_toggle: Option<Message>,
) -> Element<'a, Message> {
    let width = ui.tokens.control.toggle_width;
    let height = ui.tokens.control.toggle_height;
    let pad = ui.tokens.control.toggle_padding;
    let knob_size = (height - pad * 2.0).max(ui.tokens.scaled(10.0));
    let pal = ui.palette;
    let disabled = on_toggle.is_none();

    let knob_color = if disabled {
        pal.text_muted.to_iced()
    } else if checked {
        pal.accent_text.to_iced()
    } else {
        pal.text_secondary.to_iced()
    };

    let knob = container(
        Space::new()
            .width(Length::Fixed(knob_size))
            .height(Length::Fixed(knob_size)),
    )
    .style(move |_| container::Style {
        background: Some(Background::Color(knob_color)),
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: (knob_size / 2.0).into(),
        },
        ..container::Style::default()
    });

    let track_content = container(knob)
        .width(Length::Fixed(width))
        .height(Length::Fixed(height))
        .padding(pad)
        .align_x(if checked {
            Horizontal::Right
        } else {
            Horizontal::Left
        })
        .align_y(Vertical::Center);

    let border_width = ui.tokens.control.border_width;
    button(track_content)
        .padding(0)
        .on_press_maybe(on_toggle)
        .style(move |_theme, status| {
            let (bg, border_color) = if matches!(status, button::Status::Disabled) {
                (pal.surface_sunken.to_iced(), pal.border.to_iced())
            } else if checked {
                let fill = match status {
                    button::Status::Hovered => pal.accent_hover,
                    button::Status::Pressed => pal.accent_pressed,
                    _ => pal.accent,
                };
                let checked_border = if pal.accent_border == pal.accent {
                    Color::TRANSPARENT
                } else {
                    pal.accent_border.to_iced()
                };
                (fill.to_iced(), checked_border)
            } else {
                let fill = match status {
                    button::Status::Hovered => pal.surface_hover,
                    button::Status::Pressed => pal.surface_pressed,
                    _ => pal.surface_sunken,
                };
                (fill.to_iced(), pal.border_strong.to_iced())
            };
            button::Style {
                background: Some(Background::Color(bg)),
                text_color: knob_color,
                border: Border {
                    color: border_color,
                    width: border_width,
                    radius: (height / 2.0).into(),
                },
                ..button::Style::default()
            }
        })
        .into()
}
