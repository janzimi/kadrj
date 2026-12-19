//! Theme selector preview cards (`Light`, `Dark`, `System`) built from palette and scale tokens.

use iced::alignment::Horizontal;
use iced::widget::{Row, Space, button, column, container, row, text};
use iced::{Background, Border, Color, Element, Length, Padding};

use crate::palette::{DARK, LIGHT};
use crate::widgets::UiTheme;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemePreviewMode {
    Light,
    Dark,
    System,
}

fn preview_bar<'a, Message: 'a>(
    width: Length,
    height: f32,
    radius: f32,
    color: Color,
) -> Element<'a, Message> {
    container(Space::new().width(width).height(Length::Fixed(height)))
        .style(move |_| container::Style {
            background: Some(Background::Color(color)),
            border: Border {
                radius: radius.into(),
                ..Border::default()
            },
            ..container::Style::default()
        })
        .into()
}

fn preview_window_half<'a, Message: 'a>(
    ui: &UiTheme,
    is_light: bool,
    accent: Color,
    show_sidebar: bool,
    show_pill: bool,
) -> Element<'a, Message> {
    let raw = if is_light { LIGHT } else { DARK };
    let bg = raw.canvas.to_iced();
    let line_strong = raw.text_muted.to_iced();
    let line_soft = raw.border_strong.to_iced();
    let bar_radius = ui.tokens.scaled(2.0);

    let mut inner = Row::new()
        .spacing(ui.tokens.scaled(6.0))
        .height(Length::Fill)
        .width(Length::Fill);

    if show_sidebar {
        let side_lines = column![
            preview_bar(
                Length::Fixed(ui.tokens.scaled(14.0)),
                ui.tokens.scaled(3.0),
                bar_radius,
                line_strong,
            ),
            preview_bar(
                Length::Fixed(ui.tokens.scaled(10.0)),
                ui.tokens.scaled(3.0),
                bar_radius,
                line_soft,
            ),
        ]
        .spacing(ui.tokens.spacing.xs);
        inner = inner.push(side_lines);
    }

    let mut content_col = column![
        preview_bar(Length::Fill, ui.tokens.scaled(4.0), bar_radius, line_strong),
        preview_bar(Length::Fill, ui.tokens.scaled(3.0), bar_radius, line_soft),
    ]
    .spacing(ui.tokens.scaled(5.0))
    .width(Length::Fill);

    if show_pill {
        content_col = content_col.push(
            container(preview_bar(
                Length::Fixed(ui.tokens.scaled(14.0)),
                ui.tokens.scaled(6.0),
                ui.tokens.scaled(3.0),
                accent,
            ))
            .width(Length::Fill)
            .align_x(Horizontal::Right),
        );
    }

    inner = inner.push(content_col);

    container(inner)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(ui.tokens.spacing.sm)
        .style(move |_| container::Style {
            background: Some(Background::Color(bg)),
            ..container::Style::default()
        })
        .into()
}

#[must_use]
pub fn theme_preview_card<'a, Message: Clone + 'a>(
    ui: &UiTheme,
    mode: ThemePreviewMode,
    label: impl Into<String>,
    selected: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let pal = ui.palette;
    let accent = pal.accent.to_iced();
    let radius = ui.tokens.radius.lg;
    let card_width = ui.tokens.scaled(116.0);
    let preview_height = ui.tokens.scaled(64.0);
    let selected_border = ui.tokens.control.focus_ring_width;
    let normal_border = ui.tokens.control.border_width;

    let preview: Element<'a, Message> = match mode {
        ThemePreviewMode::Light => preview_window_half(ui, true, accent, true, true),
        ThemePreviewMode::Dark => preview_window_half(ui, false, accent, true, true),
        ThemePreviewMode::System => row![
            preview_window_half(ui, true, accent, true, false),
            preview_window_half(ui, false, accent, false, true),
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into(),
    };

    let preview_box = container(preview)
        .width(Length::Fixed(card_width))
        .height(Length::Fixed(preview_height));

    let caption = container(
        text(label.into())
            .size(ui.tokens.text.caption)
            .color(if selected {
                pal.text_primary.to_iced()
            } else {
                pal.text_secondary.to_iced()
            }),
    )
    .width(Length::Fill)
    .padding(Padding::from([ui.tokens.spacing.xs, ui.tokens.spacing.sm]))
    .align_x(Horizontal::Center);

    let card_body = column![preview_box, caption].width(Length::Fixed(card_width));

    button(card_body)
        .padding(0)
        .on_press(on_press)
        .style(move |_theme, status| {
            let border_color = if selected {
                pal.accent.to_iced()
            } else if matches!(status, button::Status::Hovered) {
                pal.border_strong.to_iced()
            } else {
                pal.border.to_iced()
            };
            button::Style {
                background: Some(Background::Color(pal.surface_raised.to_iced())),
                text_color: pal.text_primary.to_iced(),
                border: Border {
                    color: border_color,
                    width: if selected {
                        selected_border
                    } else {
                        normal_border
                    },
                    radius: radius.into(),
                },
                ..button::Style::default()
            }
        })
        .into()
}