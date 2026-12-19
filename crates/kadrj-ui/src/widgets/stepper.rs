//! Numeric stepper (`−` / tabular input / optional unit suffix / `+`).

use iced::alignment::Vertical;
use iced::widget::{container, row, text};
use iced::{Element, Length};

use crate::icons::IconName;
use crate::widgets::UiTheme;
use crate::widgets::button::{ButtonTone, icon_button};
use crate::widgets::text_field::text_field;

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
    let pal = ui.palette;
    let height = ui.tokens.control.height_md;

    let dec_btn = icon_button(ui, IconName::Minus, ButtonTone::Secondary, on_decrement);
    let inc_btn = icon_button(ui, IconName::Plus, ButtonTone::Secondary, on_increment);

    let input = text_field(
        ui,
        "",
        value_text,
        Length::Fixed(ui.tokens.scaled(68.0)),
        ui.tokens.fonts.tabular,
        on_input,
    );

    let mut line = row![dec_btn, input]
        .spacing(ui.tokens.spacing.xs)
        .align_y(Vertical::Center);

    if let Some(suffix) = unit_suffix
        && !suffix.is_empty()
    {
        line = line.push(
            container(
                text(suffix.to_string())
                    .size(ui.tokens.text.caption)
                    .font(ui.tokens.fonts.tabular)
                    .color(pal.text_muted.to_iced()),
            )
            .height(Length::Fixed(height))
            .align_y(Vertical::Center),
        );
    }

    line.push(inc_btn).into()
}