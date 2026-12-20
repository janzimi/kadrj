//! Custom accent toggle swatch (rainbow gradient) and 36-step `OKLCH` hue strip.

use iced::alignment::{Horizontal, Vertical};
use iced::border::Radius;
use iced::gradient::Linear;
use iced::widget::{Row, Space, button, container};
use iced::{Background, Border, Color, Element, Gradient, Length, Radians};

use crate::icons::{IconName, icon};
use crate::oklch::Srgb;
use crate::palette::accent_from_hue;
use crate::widgets::UiTheme;

const HUE_STEPS: u16 = 36;

#[must_use]
pub fn custom_accent_swatch<'a, Message: Clone + 'a>(
    ui: &UiTheme,
    active: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let pal = ui.palette;
    let swatch_size = ui.tokens.scaled(24.0);
    let ring_width = if active {
        ui.tokens.control.focus_ring_width
    } else {
        ui.tokens.control.border_width
    };
    let ring_color = if active {
        pal.text_primary.to_iced()
    } else {
        pal.border.to_iced()
    };

    let rainbow = Linear::new(Radians(std::f32::consts::FRAC_PI_4))
        .add_stop(0.0, Srgb::from_rgb8(239, 98, 68).to_iced())
        .add_stop(0.35, Srgb::from_rgb8(234, 179, 8).to_iced())
        .add_stop(0.68, Srgb::from_rgb8(34, 197, 94).to_iced())
        .add_stop(1.0, Srgb::from_rgb8(99, 102, 241).to_iced());

    let inner: Element<'a, Message> = if active {
        icon(
            IconName::Check,
            ui.tokens.scaled(12.0),
            Srgb::WHITE.to_iced(),
        )
        .into()
    } else {
        Space::new().into()
    };

    button(
        container(inner)
            .width(Length::Fixed(swatch_size))
            .height(Length::Fixed(swatch_size))
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
    )
    .padding(0)
    .on_press(on_press)
    .style(move |_theme, _status| button::Style {
        background: Some(Background::Gradient(Gradient::Linear(rainbow))),
        border: Border {
            color: ring_color,
            width: ring_width,
            radius: (swatch_size / 2.0).into(),
        },
        ..button::Style::default()
    })
    .into()
}

#[must_use]
pub fn hue_strip<'a, Message, F>(ui: &UiTheme, on_pick: F) -> Element<'a, Message>
where
    Message: Clone + 'a,
    F: Fn(Srgb) -> Message,
{
    let step_width = ui.tokens.scaled(7.0);
    let strip_height = ui.tokens.scaled(22.0);
    let border_width = ui.tokens.control.border_width;
    let outer_radius = ui.tokens.radius.xs;
    let inner_radius = (outer_radius - border_width).max(0.0);

    let mut cells = Row::new().align_y(Vertical::Center);
    for step in 0..HUE_STEPS {
        let hue_color = accent_from_hue(f32::from(step) * (360.0 / f32::from(HUE_STEPS)));
        let fill = hue_color.to_iced();
        let hover_fill = hue_color.mix_toward(Srgb::WHITE, 0.2).to_iced();

        let cell_radius = if step == 0 {
            Radius {
                top_left: inner_radius,
                top_right: 0.0,
                bottom_right: 0.0,
                bottom_left: inner_radius,
            }
        } else if step + 1 == HUE_STEPS {
            Radius {
                top_left: 0.0,
                top_right: inner_radius,
                bottom_right: inner_radius,
                bottom_left: 0.0,
            }
        } else {
            Radius::from(0.0)
        };

        let cell = button(
            Space::new()
                .width(Length::Fixed(step_width))
                .height(Length::Fixed(strip_height)),
        )
        .padding(0)
        .on_press(on_pick(hue_color))
        .style(move |_theme, status| {
            let bg = if matches!(status, button::Status::Hovered | button::Status::Pressed) {
                hover_fill
            } else {
                fill
            };
            button::Style {
                background: Some(Background::Color(bg)),
                border: Border {
                    color: Color::TRANSPARENT,
                    width: 0.0,
                    radius: cell_radius,
                },
                ..button::Style::default()
            }
        });

        cells = cells.push(cell);
    }

    let border_color = ui.palette.border.to_iced();
    container(cells)
        .style(move |_| container::Style {
            border: Border {
                color: border_color,
                width: border_width,
                radius: outer_radius.into(),
            },
            ..container::Style::default()
        })
        .into()
}
