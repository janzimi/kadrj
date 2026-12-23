//! Theme selector preview cards (`Light`, `Dark`, `System`) built from palette and scale tokens.

use iced::alignment::Horizontal;
use iced::border::Radius;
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

#[derive(Clone, Copy)]
struct PreviewHalfSpec {
    is_light: bool,
    show_sidebar: bool,
    show_pill: bool,
    outer_radius: Radius,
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
    spec: PreviewHalfSpec,
    accent: Color,
) -> Element<'a, Message> {
    let raw = if spec.is_light { LIGHT } else { DARK };
    let frame_bg = raw.sidebar_bg.to_iced();
    let paper_bg = raw.surface.to_iced();
    let paper_border = raw.border.to_iced();
    let line_strong = raw.text_muted.to_iced();
    let line_soft = raw.border_strong.to_iced();
    let bar_radius = ui.tokens.scaled(2.0);
    let paper_radius = ui.tokens.radius.xs;

    let mut inner = Row::new()
        .spacing(ui.tokens.scaled(5.0))
        .height(Length::Fill)
        .width(Length::Fill);

    if spec.show_sidebar {
        let side_lines = column![
            preview_bar(
                Length::Fixed(ui.tokens.scaled(12.0)),
                ui.tokens.scaled(3.0),
                bar_radius,
                line_strong,
            ),
            preview_bar(
                Length::Fixed(ui.tokens.scaled(9.0)),
                ui.tokens.scaled(2.5),
                bar_radius,
                line_soft,
            ),
        ]
        .spacing(ui.tokens.spacing.xs)
        .padding(Padding {
            top: ui.tokens.spacing.xs,
            right: 0.0,
            bottom: 0.0,
            left: 0.0,
        });
        inner = inner.push(side_lines);
    }

    let mut content_col = column![
        preview_bar(Length::Fill, ui.tokens.scaled(3.5), bar_radius, line_strong),
        preview_bar(Length::Fill, ui.tokens.scaled(2.5), bar_radius, line_soft),
    ]
    .spacing(ui.tokens.spacing.xs)
    .width(Length::Fill);

    if spec.show_pill {
        content_col = content_col.push(
            container(preview_bar(
                Length::Fixed(ui.tokens.scaled(14.0)),
                ui.tokens.scaled(5.0),
                ui.tokens.scaled(2.5),
                accent,
            ))
            .width(Length::Fill)
            .align_x(Horizontal::Right),
        );
    }

    let paper = container(content_col)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(ui.tokens.scaled(6.0))
        .style(move |_| container::Style {
            background: Some(Background::Color(paper_bg)),
            border: Border {
                color: paper_border,
                width: 1.0,
                radius: paper_radius.into(),
            },
            ..container::Style::default()
        });

    inner = inner.push(paper);

    let half_padding = if spec.show_sidebar {
        Padding {
            top: ui.tokens.scaled(6.0),
            right: ui.tokens.scaled(6.0),
            bottom: ui.tokens.scaled(5.0),
            left: ui.tokens.scaled(6.0),
        }
    } else {
        Padding {
            top: ui.tokens.scaled(6.0),
            right: ui.tokens.scaled(6.0),
            bottom: ui.tokens.scaled(5.0),
            left: ui.tokens.scaled(4.0),
        }
    };

    container(inner)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(half_padding)
        .style(move |_| container::Style {
            background: Some(Background::Color(frame_bg)),
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: spec.outer_radius,
            },
            ..container::Style::default()
        })
        .into()
}

fn build_preview<'a, Message: 'a>(
    ui: &UiTheme,
    mode: ThemePreviewMode,
    accent: Color,
    inner_radius: f32,
) -> Element<'a, Message> {
    let top_radius = |left, right| Radius {
        top_left: left,
        top_right: right,
        bottom_right: 0.0,
        bottom_left: 0.0,
    };

    match mode {
        ThemePreviewMode::Light => preview_window_half(
            ui,
            PreviewHalfSpec {
                is_light: true,
                show_sidebar: true,
                show_pill: true,
                outer_radius: top_radius(inner_radius, inner_radius),
            },
            accent,
        ),
        ThemePreviewMode::Dark => preview_window_half(
            ui,
            PreviewHalfSpec {
                is_light: false,
                show_sidebar: true,
                show_pill: true,
                outer_radius: top_radius(inner_radius, inner_radius),
            },
            accent,
        ),
        ThemePreviewMode::System => row![
            preview_window_half(
                ui,
                PreviewHalfSpec {
                    is_light: true,
                    show_sidebar: true,
                    show_pill: false,
                    outer_radius: top_radius(inner_radius, 0.0),
                },
                accent,
            ),
            preview_window_half(
                ui,
                PreviewHalfSpec {
                    is_light: false,
                    show_sidebar: false,
                    show_pill: true,
                    outer_radius: top_radius(0.0, inner_radius),
                },
                accent,
            ),
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into(),
    }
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
    let card_radius = ui.tokens.radius.md;
    let card_width = ui.tokens.scaled(118.0);
    let preview_height = ui.tokens.scaled(64.0);
    let normal_border = ui.tokens.control.border_width;
    let border_thickness = if selected {
        ui.tokens.control.focus_ring_width
    } else {
        normal_border
    };
    let inner_radius = (card_radius - border_thickness).max(0.0);

    let preview_box = container(build_preview(ui, mode, accent, inner_radius))
        .width(Length::Fixed(card_width))
        .height(Length::Fixed(preview_height));

    let seam_color = pal.divider.to_iced();
    let seam = container(
        Space::new()
            .width(Length::Fill)
            .height(Length::Fixed(normal_border)),
    )
    .style(move |_| container::Style {
        background: Some(Background::Color(seam_color)),
        ..container::Style::default()
    });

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

    let card_body = column![preview_box, seam, caption].width(Length::Fixed(card_width));

    button(card_body)
        .padding(0)
        .on_press(on_press)
        .style(move |_theme, status| {
            let border_color = if selected {
                pal.accent_border.to_iced()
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
                    width: border_thickness,
                    radius: card_radius.into(),
                },
                ..button::Style::default()
            }
        })
        .into()
}
