//! Overlay widgets: toast notifications, modal dialogs, and tooltips.

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Column, Space, button, column, container, opaque, row, text, tooltip};
use iced::{Background, Border, Color, Element, Length, Padding, Shadow, Vector};

use crate::icons::{IconName, icon};
use crate::widgets::UiTheme;
use crate::widgets::surface::divider;

pub use iced::widget::tooltip::Position as TooltipPosition;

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
            Self::Info => ui.palette.overlay_info.to_iced(),
            Self::Success => ui.palette.overlay_success.to_iced(),
            Self::Warning => ui.palette.overlay_warning.to_iced(),
            Self::Danger => ui.palette.overlay_danger.to_iced(),
        }
    }
}

fn overlay_close_button<'a, Message: Clone + 'a>(
    ui: &UiTheme,
    on_press: Message,
) -> Element<'a, Message> {
    let pal = ui.palette;
    let side = ui.tokens.control.height_sm;
    let radius = ui.tokens.radius.md;
    let fg = pal.overlay_text_muted.to_iced();
    let fg_hover = pal.overlay_text.to_iced();
    let (hover_bg, pressed_bg) = if pal.variant.is_light() {
        (pal.surface_hover.to_iced(), pal.surface_pressed.to_iced())
    } else {
        (
            pal.overlay_border.to_iced(),
            pal.overlay_border
                .mix_toward(pal.overlay_text, 0.14)
                .to_iced(),
        )
    };

    button(
        container(icon(IconName::Close, ui.tokens.control.icon_sm, fg))
            .width(Length::Fixed(side))
            .height(Length::Fixed(side))
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
    )
    .padding(0)
    .on_press(on_press)
    .style(move |_theme, status| {
        let (bg, text_color) = match status {
            button::Status::Hovered => (hover_bg, fg_hover),
            button::Status::Pressed => (pressed_bg, fg_hover),
            _ => (Color::TRANSPARENT, fg),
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

#[must_use]
pub fn toast_card<'a, Message: Clone + 'a>(
    ui: &UiTheme,
    tone: ToastTone,
    title: impl Into<String>,
    body: Option<String>,
    on_dismiss: Option<Message>,
) -> Element<'a, Message> {
    let pal = ui.palette;
    let elev = ui.tokens.elevation;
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
        line = line.push(overlay_close_button(ui, dismiss_msg));
    }

    let bg = pal.overlay_surface.to_iced();
    let border_color = pal.overlay_border.to_iced();
    let border_width = ui.tokens.control.border_width;
    let radius = ui.tokens.radius.lg;
    let shadow_color = pal.shadow_color.to_iced_alpha(pal.toast_shadow_alpha);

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
                color: shadow_color,
                offset: Vector::new(0.0, elev.toast_offset_y),
                blur_radius: elev.toast_blur,
            },
            ..container::Style::default()
        })
        .into()
}

fn dialog_close_button<'a, Message: Clone + 'a>(
    ui: &UiTheme,
    on_press: Message,
    tooltip_label: String,
) -> Element<'a, Message> {
    let pal = ui.palette;
    let side = ui.tokens.control.height_sm;
    let radius = ui.tokens.radius.sm;
    let fg = pal.text_muted.to_iced();
    let fg_hover = pal.text_primary.to_iced();
    let hover_bg = pal.surface_hover.to_iced();
    let pressed_bg = pal.surface_pressed.to_iced();

    let btn = button(
        container(icon(IconName::Close, ui.tokens.control.icon_sm, fg))
            .width(Length::Fixed(side))
            .height(Length::Fixed(side))
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
    )
    .padding(0)
    .on_press(on_press)
    .style(move |_theme, status| {
        let (bg, text_color) = match status {
            button::Status::Hovered => (hover_bg, fg_hover),
            button::Status::Pressed => (pressed_bg, fg_hover),
            _ => (Color::TRANSPARENT, fg),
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
    });

    if tooltip_label.is_empty() {
        btn.into()
    } else {
        ui_tooltip(ui, btn, tooltip_label, TooltipPosition::Bottom)
    }
}

#[must_use]
pub fn modal_dialog<'a, Message: Clone + 'a>(
    ui: &UiTheme,
    title: impl Into<String>,
    body: impl Into<Element<'a, Message>>,
    footer: impl Into<Element<'a, Message>>,
    on_close: Option<(Message, String)>,
) -> Element<'a, Message> {
    let pal = ui.palette;
    let elev = ui.tokens.elevation;

    let mut header = row![
        container(
            text(title.into())
                .size(ui.tokens.text.body)
                .font(ui.tokens.fonts.semibold)
                .color(pal.text_primary.to_iced()),
        )
        .width(Length::Fill),
    ]
    .align_y(Vertical::Center);

    if let Some((close_msg, close_tip)) = on_close {
        header = header.push(dialog_close_button(ui, close_msg, close_tip));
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
    .spacing(ui.tokens.spacing.sm)
    .width(Length::Fill);

    let bg = pal.surface.to_iced();
    let border_color = pal.border_strong.to_iced();
    let border_width = ui.tokens.control.border_width;
    let radius = ui.tokens.radius.lg;
    let shadow_color = pal.shadow_color.to_iced_alpha(pal.dialog_shadow_alpha);
    let scrim_color = pal.shadow_color.to_iced_alpha(pal.scrim_alpha);

    let dialog_box = container(panel_content)
        .max_width(ui.tokens.control.dialog_max_width)
        .width(Length::Fill)
        .padding(Padding {
            top: ui.tokens.scaled(12.0),
            right: ui.tokens.scaled(16.0),
            bottom: ui.tokens.scaled(14.0),
            left: ui.tokens.scaled(16.0),
        })
        .style(move |_| container::Style {
            background: Some(Background::Color(bg)),
            border: Border {
                color: border_color,
                width: border_width,
                radius: radius.into(),
            },
            shadow: Shadow {
                color: shadow_color,
                offset: Vector::new(0.0, elev.dialog_offset_y),
                blur_radius: elev.dialog_blur,
            },
            ..container::Style::default()
        });

    let backdrop = container(dialog_box)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .padding(ui.tokens.spacing.xl)
        .style(move |_| container::Style {
            background: Some(Background::Color(scrim_color)),
            ..container::Style::default()
        });

    opaque(backdrop)
}

#[must_use]
pub fn ui_tooltip<'a, Message: 'a>(
    ui: &UiTheme,
    content: impl Into<Element<'a, Message>>,
    label: impl Into<String>,
    position: TooltipPosition,
) -> Element<'a, Message> {
    let tip_bg = ui.palette.overlay_surface.to_iced();
    let tip_border = ui.palette.overlay_border.to_iced();
    let tip_text = ui.palette.overlay_text.to_iced();
    let radius = ui.tokens.radius.sm;

    tooltip(
        content,
        container(
            text(label.into())
                .size(ui.tokens.text.micro)
                .color(tip_text),
        )
        .padding(Padding::from([4.0, 8.0]))
        .style(move |_| container::Style {
            background: Some(Background::Color(tip_bg)),
            border: Border {
                color: tip_border,
                width: 1.0,
                radius: radius.into(),
            },
            ..container::Style::default()
        }),
        position,
    )
    .gap(6.0)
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
        for variant in [ThemeVariant::Light, ThemeVariant::Dark, ThemeVariant::Gray] {
            let ui = UiTheme::new(
                ThemePalette::build(variant, DEFAULT_ACCENT, 0),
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
}
