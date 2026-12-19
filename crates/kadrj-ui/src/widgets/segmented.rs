//! Segmented option selector with optional leading icons.

use iced::alignment::Vertical;
use iced::widget::{Row, button, container, text};
use iced::{Background, Border, Color, Element, Length, Padding};

use crate::icons::{IconName, icon};
use crate::widgets::UiTheme;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentedOption<T> {
    pub value: T,
    pub label: String,
    pub icon: Option<IconName>,
}

impl<T> SegmentedOption<T> {
    #[must_use]
    pub fn new(value: T, label: impl Into<String>) -> Self {
        Self {
            value,
            label: label.into(),
            icon: None,
        }
    }

    #[must_use]
    pub fn with_icon(mut self, icon_name: IconName) -> Self {
        self.icon = Some(icon_name);
        self
    }
}

#[must_use]
pub fn segmented_control<'a, T, Message, F>(
    ui: &UiTheme,
    options: &[SegmentedOption<T>],
    selected: &T,
    on_select: F,
) -> Element<'a, Message>
where
    T: PartialEq + Clone + 'a,
    Message: Clone + 'a,
    F: Fn(T) -> Message,
{
    let pal = ui.palette;
    let item_radius = ui.tokens.radius.sm;
    let item_height = ui.tokens.control.height_sm;
    let mut items = Row::new()
        .spacing(ui.tokens.spacing.xxs)
        .align_y(Vertical::Center);

    for opt in options {
        let is_selected = opt.value == *selected;
        let fg = if is_selected {
            pal.accent_text.to_iced()
        } else {
            pal.text_secondary.to_iced()
        };

        let mut content = Row::new()
            .spacing(ui.tokens.spacing.xs)
            .align_y(Vertical::Center);
        if let Some(icon_name) = opt.icon {
            content = content.push(icon(icon_name, ui.tokens.control.icon_sm, fg));
        }
        content = content.push(text(opt.label.clone()).size(ui.tokens.text.caption).font(
            if is_selected {
                ui.tokens.fonts.semibold
            } else {
                ui.tokens.fonts.medium
            },
        ));

        let btn = button(
            container(content)
                .height(Length::Fixed(item_height))
                .align_y(Vertical::Center),
        )
        .padding(Padding::from([0.0, ui.tokens.spacing.sm]))
        .on_press(on_select(opt.value.clone()))
        .style(move |_theme, status| {
            let bg = if is_selected {
                match status {
                    button::Status::Hovered => pal.accent_hover.to_iced(),
                    button::Status::Pressed => pal.accent_pressed.to_iced(),
                    _ => pal.accent.to_iced(),
                }
            } else {
                match status {
                    button::Status::Hovered => pal.surface_hover.to_iced(),
                    button::Status::Pressed => pal.surface_pressed.to_iced(),
                    _ => Color::TRANSPARENT,
                }
            };
            button::Style {
                background: Some(Background::Color(bg)),
                text_color: fg,
                border: Border {
                    color: Color::TRANSPARENT,
                    width: 0.0,
                    radius: item_radius.into(),
                },
                ..button::Style::default()
            }
        });

        items = items.push(btn);
    }

    let container_bg = pal.surface_sunken.to_iced();
    let border_color = pal.border.to_iced();
    let border_width = ui.tokens.control.border_width;
    let outer_radius = ui.tokens.radius.md;

    container(items)
        .padding(ui.tokens.spacing.xxs)
        .style(move |_| container::Style {
            background: Some(Background::Color(container_bg)),
            border: Border {
                color: border_color,
                width: border_width,
                radius: outer_radius.into(),
            },
            ..container::Style::default()
        })
        .into()
}