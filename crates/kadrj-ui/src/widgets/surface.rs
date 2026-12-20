//! Surface containers: Arke-style cards, grouped setting lists, rows with icons, and sidebar items.

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Column, Row, Space, button, column, container, row, stack, text};
use iced::{Background, Border, Color, Element, Length, Padding};

use crate::icons::{IconName, icon};
use crate::widgets::UiTheme;

#[must_use]
pub fn divider<'a, Message: 'a>(ui: &UiTheme) -> Element<'a, Message> {
    let line_color = ui.palette.divider.to_iced();
    let height = ui.tokens.control.border_width;
    container(
        Space::new()
            .width(Length::Fill)
            .height(Length::Fixed(height)),
    )
    .width(Length::Fill)
    .style(move |_| container::Style {
        background: Some(Background::Color(line_color)),
        ..container::Style::default()
    })
    .into()
}

#[must_use]
pub fn hairline_h<'a, Message: 'a>(ui: &UiTheme) -> Element<'a, Message> {
    let line_color = ui.palette.border.to_iced();
    container(Space::new().width(Length::Fill).height(Length::Fixed(1.0)))
        .width(Length::Fill)
        .height(Length::Fixed(1.0))
        .style(move |_| container::Style {
            background: Some(Background::Color(line_color)),
            ..container::Style::default()
        })
        .into()
}

#[must_use]
pub fn hairline_v<'a, Message: 'a>(ui: &UiTheme) -> Element<'a, Message> {
    let line_color = ui.palette.border.to_iced();
    container(Space::new().width(Length::Fixed(1.0)).height(Length::Fill))
        .width(Length::Fixed(1.0))
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(line_color)),
            ..container::Style::default()
        })
        .into()
}

#[must_use]
pub fn toolbar_separator<'a, Message: 'a>(ui: &UiTheme, height: f32) -> Element<'a, Message> {
    let line_color = ui.palette.border_strong.to_iced();
    let line = container(
        Space::new()
            .width(Length::Fixed(1.0))
            .height(Length::Fixed(height)),
    )
    .width(Length::Fixed(1.0))
    .height(Length::Fixed(height))
    .style(move |_| container::Style {
        background: Some(Background::Color(line_color)),
        ..container::Style::default()
    });
    container(line)
        .padding(Padding::from([0.0, 4.0]))
        .align_y(Vertical::Center)
        .into()
}

#[must_use]
pub fn card<'a, Message: 'a>(
    ui: &UiTheme,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    let surface = ui.palette.surface.to_iced();
    let border_color = ui.palette.border.to_iced();
    let border_width = ui.tokens.control.border_width;
    let radius = ui.tokens.radius.md;

    container(content)
        .width(Length::Fill)
        .padding(ui.tokens.control.card_padding)
        .style(move |_| container::Style {
            background: Some(Background::Color(surface)),
            border: Border {
                color: border_color,
                width: border_width,
                radius: radius.into(),
            },
            ..container::Style::default()
        })
        .into()
}

#[must_use]
pub fn section_card<'a, Message: 'a>(
    ui: &UiTheme,
    title: impl Into<String>,
    subtitle: Option<String>,
    body: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut header = Column::new().spacing(ui.tokens.spacing.xxs).push(
        text(title.into())
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.semibold)
            .color(ui.palette.text_secondary.to_iced()),
    );

    if let Some(desc) = subtitle
        && !desc.is_empty()
    {
        header = header.push(
            text(desc)
                .size(ui.tokens.text.micro)
                .color(ui.palette.text_muted.to_iced()),
        );
    }

    column![header, card(ui, body)]
        .spacing(ui.tokens.spacing.sm)
        .width(Length::Fill)
        .into()
}

#[must_use]
pub fn settings_group<'a, Message: 'a>(
    ui: &UiTheme,
    title: Option<String>,
    rows: Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut list = Column::new().width(Length::Fill);
    for (idx, item) in rows.into_iter().enumerate() {
        if idx > 0 {
            list = list.push(divider(ui));
        }
        list = list.push(item);
    }

    let surface = ui.palette.surface.to_iced();
    let border_color = ui.palette.border.to_iced();
    let border_width = ui.tokens.control.border_width;
    let radius = ui.tokens.radius.md;

    let group_card = container(list)
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(surface)),
            border: Border {
                color: border_color,
                width: border_width,
                radius: radius.into(),
            },
            ..container::Style::default()
        });

    if let Some(heading) = title
        && !heading.is_empty()
    {
        column![
            text(heading)
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.semibold)
                .color(ui.palette.text_secondary.to_iced()),
            group_card,
        ]
        .spacing(ui.tokens.spacing.sm)
        .width(Length::Fill)
        .into()
    } else {
        group_card.into()
    }
}

#[must_use]
pub fn setting_row<'a, Message: 'a>(
    ui: &UiTheme,
    label: impl Into<String>,
    description: Option<String>,
    control: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    setting_row_item(ui, None, label, description, false, control)
}

#[must_use]
pub fn setting_row_item<'a, Message: 'a>(
    ui: &UiTheme,
    leading_icon: Option<IconName>,
    label: impl Into<String>,
    description: Option<String>,
    accent_bar: bool,
    control: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut labels = Column::new().spacing(ui.tokens.spacing.xxs).push(
        text(label.into())
            .size(ui.tokens.text.body)
            .color(ui.palette.text_primary.to_iced()),
    );

    if let Some(desc) = description
        && !desc.is_empty()
    {
        labels = labels.push(
            text(desc)
                .size(ui.tokens.text.caption)
                .color(ui.palette.text_muted.to_iced()),
        );
    }

    let mut line = Row::new()
        .spacing(ui.tokens.spacing.md)
        .align_y(Vertical::Center)
        .width(Length::Fill);

    if let Some(icon_name) = leading_icon {
        let icon_slot = container(icon(
            icon_name,
            ui.tokens.control.icon_md,
            ui.palette.text_secondary.to_iced(),
        ))
        .width(Length::Fixed(ui.tokens.scaled(22.0)))
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center);
        line = line.push(icon_slot);
    }

    line = line
        .push(container(labels).width(Length::Fill))
        .push(container(control).align_y(Vertical::Center));

    let inner = container(line)
        .width(Length::Fill)
        .padding(ui.tokens.control.row_padding);

    if accent_bar {
        let bar_color = ui.palette.accent.to_iced();
        let bar_width = ui.tokens.control.accent_bar_width;
        let bar_radius = bar_width / 2.0;
        let bar = container(
            Space::new()
                .width(Length::Fixed(bar_width))
                .height(Length::Fill),
        )
        .style(move |_| container::Style {
            background: Some(Background::Color(bar_color)),
            border: Border {
                radius: iced::border::Radius {
                    top_left: 0.0,
                    top_right: bar_radius,
                    bottom_right: bar_radius,
                    bottom_left: 0.0,
                },
                ..Border::default()
            },
            ..container::Style::default()
        });
        let bar_overlay = container(bar)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(Padding::from([ui.tokens.spacing.xs, 0.0]))
            .align_x(Horizontal::Left);
        stack![inner, bar_overlay].width(Length::Fill).into()
    } else {
        inner.into()
    }
}

#[must_use]
pub fn nav_item<'a, Message: Clone + 'a>(
    ui: &UiTheme,
    icon_name: IconName,
    label: impl Into<String>,
    active: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let pal = ui.palette;
    let radius = ui.tokens.radius.md;
    let hover_bg = pal.sidebar_bg.mix_toward(pal.nav_active, 0.6).to_iced();
    let fg = if active {
        pal.text_primary.to_iced()
    } else {
        pal.text_secondary.to_iced()
    };

    let content = row![
        icon(icon_name, ui.tokens.control.icon_md, fg),
        text(label.into()).size(ui.tokens.text.body).color(fg),
    ]
    .spacing(ui.tokens.spacing.sm)
    .align_y(Vertical::Center);

    button(
        container(content)
            .width(Length::Fill)
            .height(Length::Fixed(ui.tokens.control.height_md))
            .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([0.0, ui.tokens.spacing.md]))
    .on_press(on_press)
    .style(move |_theme, status| {
        let bg = if active {
            pal.nav_active.to_iced()
        } else {
            match status {
                button::Status::Hovered => hover_bg,
                button::Status::Pressed => pal.nav_active.to_iced(),
                _ => Color::TRANSPARENT,
            }
        };
        let text_color =
            if active || matches!(status, button::Status::Hovered | button::Status::Pressed) {
                pal.text_primary.to_iced()
            } else {
                pal.text_secondary.to_iced()
            };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color,
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: radius.into(),
            },
            ..button::Style::default()
        }
    })
    .into()
}
