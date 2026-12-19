//! Interactive controls: buttons, split buttons, toggle switches, segmented controls, and steppers.

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Row, Space, button, container, row, text, text_input};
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

fn button_colors(ui: &UiTheme, tone: ButtonTone, status: button::Status) -> (Color, Color, Color) {
    let pal = ui.palette;
    let (base_bg, hover_bg, pressed_bg, fg, border) = match tone {
        ButtonTone::Primary => (
            pal.accent,
            pal.accent_hover,
            pal.accent_pressed,
            pal.accent_text,
            pal.accent,
        ),
        ButtonTone::Secondary => (
            pal.surface_raised,
            pal.surface_hover,
            pal.surface_pressed,
            pal.text_primary,
            pal.border,
        ),
        ButtonTone::Ghost => (
            pal.surface,
            pal.surface_hover,
            pal.surface_pressed,
            pal.text_secondary,
            pal.surface,
        ),
        ButtonTone::Danger => (
            pal.surface_raised,
            pal.danger.mix_toward(pal.surface, 0.84),
            pal.danger.mix_toward(pal.surface, 0.76),
            pal.danger,
            pal.danger.mix_toward(pal.border, 0.45),
        ),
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

fn styled_button_box(
    ui: &UiTheme,
    tone: ButtonTone,
    status: button::Status,
    radius: f32,
) -> button::Style {
    let (bg, fg, border_color) = button_colors(ui, tone, status);
    let border_width = if tone == ButtonTone::Ghost && status == button::Status::Active {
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

#[must_use]
pub fn split_button<'a, Message: Clone + 'a>(
    ui: &UiTheme,
    label: impl Into<String>,
    leading_icon: Option<IconName>,
    tone: ButtonTone,
    on_primary: Option<Message>,
    on_menu: Option<Message>,
) -> Element<'a, Message> {
    let theme_copy = *ui;
    let radius = ui.tokens.radius.md;
    let height = ui.tokens.control.height_md;
    let (_, primary_fg, _) = button_colors(
        ui,
        tone,
        if on_primary.is_some() {
            button::Status::Active
        } else {
            button::Status::Disabled
        },
    );
    let (_, menu_fg, _) = button_colors(
        ui,
        tone,
        if on_menu.is_some() {
            button::Status::Active
        } else {
            button::Status::Disabled
        },
    );

    let mut primary_content = Row::new()
        .spacing(ui.tokens.spacing.xs)
        .align_y(Vertical::Center);
    if let Some(name) = leading_icon {
        primary_content = primary_content.push(icon(name, ui.tokens.control.icon_sm, primary_fg));
    }
    primary_content = primary_content.push(
        text(label.into())
            .size(ui.tokens.text.body)
            .font(ui.tokens.fonts.medium),
    );

    let primary_btn = button(
        container(primary_content)
            .height(Length::Fixed(height))
            .align_y(Vertical::Center),
    )
    .padding(Padding::from([0.0, ui.tokens.spacing.md]))
    .on_press_maybe(on_primary)
    .style(move |_theme, status| {
        let mut style = styled_button_box(&theme_copy, tone, status, radius);
        style.border.radius = iced::border::Radius {
            top_left: radius,
            top_right: 0.0,
            bottom_right: 0.0,
            bottom_left: radius,
        };
        style
    });

    let sep_color = ui.palette.border_strong.to_iced();
    let sep = container(
        Space::new()
            .width(Length::Fixed(ui.tokens.control.border_width))
            .height(Length::Fixed(height)),
    )
    .style(move |_| container::Style {
        background: Some(Background::Color(sep_color)),
        ..container::Style::default()
    });

    let menu_btn = button(
        container(icon(
            IconName::ChevronDown,
            ui.tokens.control.icon_sm,
            menu_fg,
        ))
        .width(Length::Fixed(ui.tokens.control.height_sm))
        .height(Length::Fixed(height))
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center),
    )
    .padding(0)
    .on_press_maybe(on_menu)
    .style(move |_theme, status| {
        let mut style = styled_button_box(&theme_copy, tone, status, radius);
        style.border.radius = iced::border::Radius {
            top_left: 0.0,
            top_right: radius,
            bottom_right: radius,
            bottom_left: 0.0,
        };
        style
    });

    row![primary_btn, sep, menu_btn]
        .align_y(Vertical::Center)
        .into()
}

#[must_use]
pub fn toggle_switch<'a, Message: Clone + 'a>(
    ui: &UiTheme,
    checked: bool,
    on_toggle: Message,
) -> Element<'a, Message> {
    let width = ui.tokens.control.toggle_width;
    let height = ui.tokens.control.toggle_height;
    let pad = 2.0f32;
    let knob_size = (height - pad * 2.0).max(10.0);
    let pal = ui.palette;

    let knob_color = if checked {
        pal.accent_text.to_iced()
    } else {
        pal.text_primary.to_iced()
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
        .on_press(on_toggle)
        .style(move |_theme, status| {
            let (bg, border_color) = if checked {
                let fill = match status {
                    button::Status::Hovered => pal.accent_hover,
                    button::Status::Pressed => pal.accent_pressed,
                    _ => pal.accent,
                };
                (fill.to_iced(), fill.to_iced())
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
    let height = ui.tokens.control.height_sm;
    let radius = ui.tokens.radius.sm;
    let border_width = ui.tokens.control.border_width;

    let dec_btn = icon_button(ui, IconName::Minus, ButtonTone::Secondary, on_decrement);
    let inc_btn = icon_button(ui, IconName::Plus, ButtonTone::Secondary, on_increment);

    let input = text_input("", value_text)
        .on_input(on_input)
        .font(ui.tokens.fonts.tabular)
        .size(ui.tokens.text.body)
        .width(Length::Fixed(ui.tokens.scaled(68.0)))
        .padding(Padding::from([ui.tokens.spacing.xs, ui.tokens.spacing.sm]))
        .style(move |theme, status| {
            let mut style = text_input::default(theme, status);
            style.background = Background::Color(pal.surface_sunken.to_iced());
            style.value = pal.text_primary.to_iced();
            style.placeholder = pal.text_muted.to_iced();
            style.selection = pal.accent.to_iced_alpha(0.35);
            style.border = Border {
                color: match status {
                    text_input::Status::Focused { .. } => pal.accent.to_iced(),
                    text_input::Status::Hovered => pal.border_strong.to_iced(),
                    _ => pal.border.to_iced(),
                },
                width: border_width,
                radius: radius.into(),
            };
            style
        });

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemePreviewMode {
    Light,
    Dark,
    System,
}

fn preview_window_half<'a, Message: 'a>(
    is_light: bool,
    accent: Color,
    show_sidebar: bool,
    show_pill: bool,
) -> Element<'a, Message> {
    let bg = if is_light {
        Color::from_rgb8(248, 249, 251)
    } else {
        Color::from_rgb8(24, 24, 26)
    };
    let line_strong = if is_light {
        Color::from_rgb8(140, 146, 156)
    } else {
        Color::from_rgb8(120, 124, 132)
    };
    let line_soft = if is_light {
        Color::from_rgb8(210, 214, 220)
    } else {
        Color::from_rgb8(64, 66, 72)
    };

    let mut inner = Row::new()
        .spacing(6)
        .height(Length::Fill)
        .width(Length::Fill);
    if show_sidebar {
        let side_lines = iced::widget::column![
            container(
                Space::new()
                    .width(Length::Fixed(14.0))
                    .height(Length::Fixed(3.0))
            )
            .style(move |_| container::Style {
                background: Some(Background::Color(line_strong)),
                border: Border {
                    radius: 2.0.into(),
                    ..Border::default()
                },
                ..container::Style::default()
            }),
            container(
                Space::new()
                    .width(Length::Fixed(10.0))
                    .height(Length::Fixed(3.0))
            )
            .style(move |_| container::Style {
                background: Some(Background::Color(line_soft)),
                border: Border {
                    radius: 2.0.into(),
                    ..Border::default()
                },
                ..container::Style::default()
            }),
        ]
        .spacing(4);
        inner = inner.push(side_lines);
    }

    let mut content_col = iced::widget::column![
        container(Space::new().width(Length::Fill).height(Length::Fixed(4.0))).style(move |_| {
            container::Style {
                background: Some(Background::Color(line_strong)),
                border: Border {
                    radius: 2.0.into(),
                    ..Border::default()
                },
                ..container::Style::default()
            }
        }),
        container(Space::new().width(Length::Fill).height(Length::Fixed(3.0))).style(move |_| {
            container::Style {
                background: Some(Background::Color(line_soft)),
                border: Border {
                    radius: 2.0.into(),
                    ..Border::default()
                },
                ..container::Style::default()
            }
        }),
    ]
    .spacing(5)
    .width(Length::Fill);

    if show_pill {
        content_col = content_col.push(
            container(
                container(
                    Space::new()
                        .width(Length::Fixed(14.0))
                        .height(Length::Fixed(6.0)),
                )
                .style(move |_| container::Style {
                    background: Some(Background::Color(accent)),
                    border: Border {
                        radius: 3.0.into(),
                        ..Border::default()
                    },
                    ..container::Style::default()
                }),
            )
            .width(Length::Fill)
            .align_x(Horizontal::Right),
        );
    }

    inner = inner.push(content_col);

    container(inner)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(8)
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

    let preview: Element<'a, Message> = match mode {
        ThemePreviewMode::Light => preview_window_half(true, accent, true, true),
        ThemePreviewMode::Dark => preview_window_half(false, accent, true, true),
        ThemePreviewMode::System => row![
            preview_window_half(true, accent, true, false),
            preview_window_half(false, accent, false, true),
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into(),
    };

    let preview_box = container(preview)
        .width(Length::Fixed(ui.tokens.scaled(116.0)))
        .height(Length::Fixed(ui.tokens.scaled(64.0)));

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

    let card_body =
        iced::widget::column![preview_box, caption].width(Length::Fixed(ui.tokens.scaled(116.0)));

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
                    width: if selected { 2.0 } else { 1.0 },
                    radius: radius.into(),
                },
                ..button::Style::default()
            }
        })
        .into()
}
