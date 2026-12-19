//! Overlay widgets: toast notifications and modal dialogs.

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Column, Space, column, container, row, text};
use iced::{Background, Border, Color, Element, Length, Padding, Shadow, Vector};

use crate::icons::{IconName, icon};
use crate::widgets::UiTheme;
use crate::widgets::controls::{ButtonTone, icon_button};
use crate::widgets::surface::divider;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastTone {
    Info,
    Success,
    Warning,
    Danger,
}

impl ToastTone {
    #[must_use]
    pub const fn icon_name(self) -> IconName {
        match self {
            Self::Info => IconName::Info,
            Self::Success => IconName::Check,
            Self::Warning | Self::Danger => IconName::Warning,
        }
    }

    #[must_use]
    pub fn accent_color(self, ui: &UiTheme) -> Color {
        match self {
            Self::Info => ui.palette.accent_fg.to_iced(),
            Self::Success => ui.palette.success.to_iced(),
            Self::Warning => ui.palette.warning.to_iced(),
            Self::Danger => ui.palette.danger.to_iced(),
        }
    }
}

#[must_use]
pub fn toast_card<'a, Message: Clone + 'a>(
    ui: &UiTheme,
    tone: ToastTone,
    title: impl Into<String>,
    body: Option<String>,
    on_dismiss: Option<Message>,
) -> Element<'a, Message> {
    let pal = ui.palette;
    let tone_color = tone.accent_color(ui);

    let mut copy = Column::new().spacing(ui.tokens.spacing.xxs).push(
        text(title.into())
            .size(ui.tokens.text.body)
            .font(ui.tokens.fonts.semibold)
            .color(pal.overlay_text.to_iced()),
    );
    if let Some(detail) = body
        && !detail.is_empty()
    {
        copy = copy.push(
            text(detail)
                .size(ui.tokens.text.caption)
                .color(pal.overlay_text_muted.to_iced()),
        );
    }

    let mut line = row![
        icon(tone.icon_name(), ui.tokens.control.icon_md, tone_color),
        container(copy).width(Length::Fill),
    ]
    .spacing(ui.tokens.spacing.sm)
    .align_y(Vertical::Center);

    if let Some(dismiss_msg) = on_dismiss {
        line = line.push(icon_button(
            ui,
            IconName::Close,
            ButtonTone::Ghost,
            Some(dismiss_msg),
        ));
    }

    let bg = pal.overlay_surface.to_iced();
    let border_color = pal.overlay_border.to_iced();
    let border_width = ui.tokens.control.border_width;
    let radius = ui.tokens.radius.lg;

    container(line)
        .width(Length::Fixed(ui.tokens.control.toast_width))
        .padding(Padding::from([ui.tokens.spacing.sm, ui.tokens.spacing.md]))
        .style(move |_| container::Style {
            background: Some(Background::Color(bg)),
            border: Border {
                color: border_color,
                width: border_width,
                radius: radius.into(),
            },
            shadow: Shadow {
                color: Color::from_rgba(0.0, 0.0, 0.0, 0.32),
                offset: Vector::new(0.0, 6.0),
                blur_radius: 18.0,
            },
            ..container::Style::default()
        })
        .into()
}

#[must_use]
pub fn modal_dialog<'a, Message: Clone + 'a>(
    ui: &UiTheme,
    title: impl Into<String>,
    body: impl Into<Element<'a, Message>>,
    footer: impl Into<Element<'a, Message>>,
    on_close: Option<Message>,
) -> Element<'a, Message> {
    let pal = ui.palette;

    let mut header = row![
        container(
            text(title.into())
                .size(ui.tokens.text.title)
                .font(ui.tokens.fonts.semibold)
                .color(pal.text_primary.to_iced()),
        )
        .width(Length::Fill),
    ]
    .align_y(Vertical::Center);

    if let Some(close_msg) = on_close {
        header = header.push(icon_button(
            ui,
            IconName::Close,
            ButtonTone::Ghost,
            Some(close_msg),
        ));
    }

    let panel_content = column![
        header,
        divider(ui),
        body.into(),
        Space::new().height(Length::Fixed(ui.tokens.spacing.xs)),
        container(footer)
            .width(Length::Fill)
            .align_x(Horizontal::Right),
    ]
    .spacing(ui.tokens.spacing.md)
    .width(Length::Fill);

    let bg = pal.surface.to_iced();
    let border_color = pal.border_strong.to_iced();
    let border_width = ui.tokens.control.border_width;
    let radius = ui.tokens.radius.lg;

    let dialog_box = container(panel_content)
        .max_width(ui.tokens.control.dialog_max_width)
        .width(Length::Fill)
        .padding(ui.tokens.control.card_padding)
        .style(move |_| container::Style {
            background: Some(Background::Color(bg)),
            border: Border {
                color: border_color,
                width: border_width,
                radius: radius.into(),
            },
            shadow: Shadow {
                color: Color::from_rgba(0.0, 0.0, 0.0, 0.45),
                offset: Vector::new(0.0, 12.0),
                blur_radius: 28.0,
            },
            ..container::Style::default()
        });

    container(dialog_box)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .padding(ui.tokens.spacing.xl)
        .style(|_| container::Style {
            background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.52))),
            ..container::Style::default()
        })
        .into()
}

#[cfg(test)]
mod tests {
    use crate::palette::{DEFAULT_ACCENT, ThemePalette, ThemeVariant};
    use crate::tokens::UiTokens;
    use crate::widgets::UiTheme;

    use super::ToastTone;

    #[test]
    fn toast_tones_map_to_distinct_semantic_colors() {
        let ui = UiTheme::new(
            ThemePalette::build(ThemeVariant::Dark, DEFAULT_ACCENT, 0),
            UiTokens::default(),
        );
        let info = ToastTone::Info.accent_color(&ui);
        let success = ToastTone::Success.accent_color(&ui);
        let warning = ToastTone::Warning.accent_color(&ui);
        let danger = ToastTone::Danger.accent_color(&ui);

        assert_ne!(info, success);
        assert_ne!(success, warning);
        assert_ne!(warning, danger);
    }
}
