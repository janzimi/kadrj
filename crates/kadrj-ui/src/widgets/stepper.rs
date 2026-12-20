//! Symmetric numeric stepper (`−` / tabular input with inline unit suffix / `+`).

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{container, row, stack, text, text_input};
use iced::{Element, Length, Padding};

use crate::icons::IconName;
use crate::widgets::UiTheme;
use crate::widgets::button::{ButtonTone, icon_button};
use crate::widgets::text_field::{text_field_padding_y, text_field_style};

#[must_use]
pub fn numeric_stepper<'a, Message, F>(
    ui: &UiTheme,
    value_text: &str,
    unit_suffix: Option<&str>,
    on_decrement: Option<Message>,
    on_increment: Option<Message>,
    on_input: F,
) -> Element<'a, Message>
where
    Message: Clone + 'a,
    F: Fn(String) -> Message + 'a,
{
    let theme_copy = *ui;
    let suffix = unit_suffix.filter(|unit| !unit.is_empty());
    let v_pad = text_field_padding_y(ui);

    let (box_width, right_pad, align) = if let Some(unit) = suffix {
        let unit_chars = unit.chars().count() as f32;
        let suffix_space = ui.tokens.scaled(unit_chars * 8.0 + 6.0);
        (
            ui.tokens.scaled(54.0) + suffix_space,
            ui.tokens.spacing.sm + suffix_space,
            Horizontal::Right,
        )
    } else {
        (
            ui.tokens.scaled(64.0),
            ui.tokens.spacing.sm,
            Horizontal::Center,
        )
    };

    let input = text_input("", value_text)
        .on_input(on_input)
        .font(ui.tokens.fonts.tabular)
        .size(ui.tokens.text.body)
        .align_x(align)
        .width(Length::Fixed(box_width))
        .padding(Padding {
            top: v_pad,
            right: right_pad,
            bottom: v_pad,
            left: ui.tokens.spacing.sm,
        })
        .style(move |theme, status| text_field_style(&theme_copy, theme, status));

    let field: Element<'a, Message> = if let Some(unit) = suffix {
        let suffix_overlay = container(
            text(unit.to_string())
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.tabular)
                .color(ui.palette.text_muted.to_iced()),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding {
            top: 0.0,
            right: ui.tokens.spacing.sm,
            bottom: 0.0,
            left: 0.0,
        })
        .align_x(Horizontal::Right)
        .align_y(Vertical::Center);

        stack![input, suffix_overlay]
            .width(Length::Fixed(box_width))
            .into()
    } else {
        input.into()
    };

    let dec_btn = icon_button(ui, IconName::Minus, ButtonTone::Secondary, on_decrement);
    let inc_btn = icon_button(ui, IconName::Plus, ButtonTone::Secondary, on_increment);

    row![dec_btn, field, inc_btn]
        .spacing(ui.tokens.spacing.xs)
        .align_y(Vertical::Center)
        .into()
}
