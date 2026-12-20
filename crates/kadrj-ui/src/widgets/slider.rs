//! Theme-styled slider using `ThemePalette` and scalable `UiTokens`.

use std::ops::RangeInclusive;

use iced::widget::{Slider, slider};
use iced::{Background, Border, Element, Length};

use crate::widgets::UiTheme;

#[must_use]
pub fn ui_slider<'a, T, Message, F>(
    ui: &UiTheme,
    range: RangeInclusive<T>,
    value: T,
    step: T,
    on_change: F,
) -> Element<'a, Message>
where
    T: Copy + From<u8> + PartialOrd + 'a,
    f64: From<T>,
    Message: Clone + 'a,
    F: Fn(T) -> Message + 'a,
    Slider<'a, T, Message>: Into<Element<'a, Message>>,
{
    let pal = ui.palette;
    let rail_width = ui.tokens.scaled(4.0);
    let rail_radius = ui.tokens.radius.pill;
    let handle_radius = ui.tokens.scaled(7.0);
    let border_width = ui.tokens.control.border_width;
    let focus_width = ui.tokens.control.focus_ring_width;

    slider(range, value, on_change)
        .step(step)
        .width(Length::Fill)
        .style(move |_theme, status| {
            let (handle_bg, handle_border_width) = match status {
                slider::Status::Active => (pal.accent, border_width),
                slider::Status::Hovered => (pal.accent_hover, focus_width),
                slider::Status::Dragged => (pal.accent_pressed, focus_width),
            };
            slider::Style {
                rail: slider::Rail {
                    backgrounds: (
                        Background::Color(pal.accent.to_iced()),
                        Background::Color(pal.surface_sunken.to_iced()),
                    ),
                    width: rail_width,
                    border: Border {
                        color: pal.border.to_iced(),
                        width: border_width,
                        radius: rail_radius.into(),
                    },
                },
                handle: slider::Handle {
                    shape: slider::HandleShape::Circle {
                        radius: handle_radius,
                    },
                    background: Background::Color(handle_bg.to_iced()),
                    border_width: handle_border_width,
                    border_color: pal.accent_text.to_iced(),
                },
            }
        })
        .into()
}
