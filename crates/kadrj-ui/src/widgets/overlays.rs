//! Overlay widgets: toast notifications, modal dialogs, and tooltips.

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{
    Column, Row, Space, button, container, mouse_area, opaque, scrollable, text, tooltip,
};
use iced::{Background, Border, Color, Element, Font, Length, Padding, Shadow, Vector};

use crate::icons::{IconName, icon};
use crate::widgets::UiTheme;
use crate::widgets::surface::hairline_h;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToastSizeMode {
    Compact,
    #[default]
    Standard,
    Large,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToastLayoutPreset {
    #[default]
    Full,
    Compact,
    Minimal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToastWrapMode {
    #[default]
    Wrap,
    Truncate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToastFontSize {
    Small,
    #[default]
    Normal,
    Large,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToastFontStyle {
    #[default]
    Standard,
    Bold,
    Calm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ToastStyle {
    pub size: ToastSizeMode,
    pub preset: ToastLayoutPreset,
    pub wrap: ToastWrapMode,
    pub text_size: ToastFontSize,
    pub text_style: ToastFontStyle,
    pub frameless: bool,
}

impl ToastStyle {
    #[must_use]
    pub fn width_px(self, ui: &UiTheme) -> f32 {
        match self.size {
            ToastSizeMode::Compact => ui.tokens.scaled(280.0),
            ToastSizeMode::Standard => ui.tokens.control.toast_width,
            ToastSizeMode::Large => ui.tokens.scaled(420.0),
        }
    }

    fn padding(self, ui: &UiTheme) -> Padding {
        let sp = ui.tokens.spacing;
        match self.size {
            ToastSizeMode::Compact => Padding::from([sp.xs, sp.sm]),
            ToastSizeMode::Standard => Padding::from([sp.sm, sp.md]),
            ToastSizeMode::Large => Padding::from([sp.md, sp.lg]),
        }
    }

    fn icon_px(self, ui: &UiTheme) -> f32 {
        match self.size {
            ToastSizeMode::Compact => ui.tokens.control.icon_sm,
            ToastSizeMode::Standard => ui.tokens.control.icon_md,
            ToastSizeMode::Large => ui.tokens.control.icon_lg,
        }
    }

    fn font_sizes(self, ui: &UiTheme) -> (f32, f32) {
        match self.text_size {
            ToastFontSize::Small => (ui.tokens.text.caption, ui.tokens.text.micro),
            ToastFontSize::Normal => (ui.tokens.text.body, ui.tokens.text.caption),
            ToastFontSize::Large => (ui.tokens.scaled(16.0), ui.tokens.text.body),
        }
    }

    fn fonts(self, ui: &UiTheme) -> (Font, Font) {
        match self.text_style {
            ToastFontStyle::Standard => (ui.tokens.fonts.semibold, ui.tokens.fonts.regular),
            ToastFontStyle::Bold => (ui.tokens.fonts.semibold, ui.tokens.fonts.semibold),
            ToastFontStyle::Calm => (ui.tokens.fonts.regular, ui.tokens.fonts.regular),
        }
    }

    const fn char_limits(self) -> (usize, usize) {
        match self.size {
            ToastSizeMode::Compact => (30, 40),
            ToastSizeMode::Standard => (42, 56),
            ToastSizeMode::Large => (56, 74),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastDelta {
    pub label: String,
    pub positive_saving: bool,
}

#[derive(Debug, Clone)]
pub struct ToastAction<Message> {
    pub label: String,
    pub on_press: Message,
}

#[derive(Debug, Clone)]
pub struct ToastCardData<Message> {
    pub tone: ToastTone,
    pub icon: Option<IconName>,
    pub title: String,
    pub body: Option<String>,
    pub delta: Option<ToastDelta>,
    pub action: Option<ToastAction<Message>>,
    pub on_dismiss: Option<Message>,
    pub on_card_press: Option<Message>,
    pub on_hover_enter: Option<Message>,
    pub on_hover_exit: Option<Message>,
}

fn truncate_toast_text(raw: &str, max_chars: usize) -> String {
    let trimmed = raw.trim();
    if max_chars == 0 || trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let take_len = max_chars.saturating_sub(1);
    let mut out: String = trimmed.chars().take(take_len).collect();
    while out.ends_with(char::is_whitespace) {
        out.pop();
    }
    out.push('\u{2026}');
    out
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

fn toast_delta_badge<'a, Message: 'a>(
    ui: &UiTheme,
    delta: ToastDelta,
    font_px: f32,
) -> Element<'a, Message> {
    let accent = if delta.positive_saving {
        ui.palette.overlay_success
    } else {
        ui.palette.overlay_danger
    };
    let fg = accent.to_iced();
    let bg = accent.to_iced_alpha(0.16);
    let border_color = accent.to_iced_alpha(0.42);
    let radius = ui.tokens.radius.sm;

    container(
        text(delta.label)
            .size(font_px)
            .font(ui.tokens.fonts.tabular)
            .color(fg),
    )
    .padding(Padding::from([2.0, 6.0]))
    .style(move |_| container::Style {
        background: Some(Background::Color(bg)),
        border: Border {
            color: border_color,
            width: 1.0,
            radius: radius.into(),
        },
        ..container::Style::default()
    })
    .into()
}

fn toast_action_button<'a, Message: Clone + 'a>(
    ui: &UiTheme,
    action: ToastAction<Message>,
    font_px: f32,
) -> Element<'a, Message> {
    let pal = ui.palette;
    let fg = pal.overlay_text.to_iced();
    let border_color = pal.overlay_border.to_iced();
    let (idle_bg, hover_bg, pressed_bg) = if pal.variant.is_light() {
        (
            pal.surface_hover.to_iced(),
            pal.surface_pressed.to_iced(),
            pal.border.to_iced(),
        )
    } else {
        (
            pal.overlay_border.to_iced_alpha(0.6),
            pal.overlay_border.to_iced(),
            pal.overlay_border
                .mix_toward(pal.overlay_text, 0.16)
                .to_iced(),
        )
    };
    let radius = ui.tokens.radius.sm;

    button(
        text(action.label)
            .size(font_px)
            .font(ui.tokens.fonts.semibold)
            .color(fg),
    )
    .padding(Padding::from([4.0, 8.0]))
    .on_press(action.on_press)
    .style(move |_theme, status| {
        let bg = match status {
            button::Status::Hovered => hover_bg,
            button::Status::Pressed => pressed_bg,
            _ => idle_bg,
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: fg,
            border: Border {
                color: border_color,
                width: 1.0,
                radius: radius.into(),
            },
            ..button::Style::default()
        }
    })
    .into()
}

fn build_toast_copy<'a, Message: 'a>(
    ui: &UiTheme,
    style: ToastStyle,
    title: String,
    body: Option<String>,
) -> Element<'a, Message> {
    let pal = ui.palette;
    let (title_px, body_px) = style.font_sizes(ui);
    let (title_font, body_font) = style.fonts(ui);
    let (title_limit, body_limit) = style.char_limits();

    if style.preset == ToastLayoutPreset::Compact {
        let combined = match body.filter(|detail| !detail.trim().is_empty()) {
            Some(detail) => format!("{title} \u{00b7} {}", detail.trim()),
            None => title,
        };
        let shown = if style.wrap == ToastWrapMode::Truncate {
            truncate_toast_text(&combined, title_limit.saturating_add(16))
        } else {
            combined
        };
        return text(shown)
            .size(title_px)
            .font(title_font)
            .color(pal.overlay_text.to_iced())
            .into();
    }

    let shown_title = if style.wrap == ToastWrapMode::Truncate {
        truncate_toast_text(&title, title_limit)
    } else {
        title
    };
    let mut copy = Column::new().spacing(ui.tokens.spacing.xxs).push(
        text(shown_title)
            .size(title_px)
            .font(title_font)
            .color(pal.overlay_text.to_iced()),
    );
    if let Some(detail) = body.filter(|val| !val.trim().is_empty()) {
        let shown_detail = if style.wrap == ToastWrapMode::Truncate {
            truncate_toast_text(&detail, body_limit)
        } else {
            detail
        };
        copy = copy.push(
            text(shown_detail)
                .size(body_px)
                .font(body_font)
                .color(pal.overlay_text_muted.to_iced()),
        );
    }
    copy.into()
}

#[must_use]
pub fn toast_card_styled<'a, Message: Clone + 'a>(
    ui: &UiTheme,
    style: ToastStyle,
    data: ToastCardData<Message>,
) -> Element<'a, Message> {
    let pal = ui.palette;
    let elev = ui.tokens.elevation;
    let tone_color = data.tone.accent_color(ui);
    let (_, body_px) = style.font_sizes(ui);

    let mut line = Row::new()
        .spacing(ui.tokens.spacing.sm)
        .align_y(Vertical::Center);

    if style.preset != ToastLayoutPreset::Minimal {
        let icon_name = data.icon.unwrap_or_else(|| data.tone.icon_name());
        line = line.push(icon(icon_name, style.icon_px(ui), tone_color));
    }

    let copy = build_toast_copy(ui, style, data.title, data.body);
    line = line.push(container(copy).width(Length::Fill));

    if let Some(delta) = data.delta {
        line = line.push(toast_delta_badge(ui, delta, body_px));
    }
    if let Some(action) = data.action {
        line = line.push(toast_action_button(ui, action, body_px));
    }
    if style.preset != ToastLayoutPreset::Minimal
        && let Some(dismiss_msg) = data.on_dismiss
    {
        line = line.push(overlay_close_button(ui, dismiss_msg));
    }

    let bg = pal.overlay_surface.to_iced();
    let border_color = pal.overlay_border.to_iced();
    let border_width = ui.tokens.control.border_width;
    let radius = ui.tokens.radius.lg;
    let shadow_color = pal.shadow_color.to_iced_alpha(pal.toast_shadow_alpha);

    let card_box = if style.frameless {
        container(line)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_y(Vertical::Center)
            .padding(style.padding(ui))
            .style(move |_| container::Style {
                background: Some(Background::Color(bg)),
                ..container::Style::default()
            })
    } else {
        container(line)
            .width(Length::Fixed(style.width_px(ui)))
            .padding(style.padding(ui))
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
    };

    let mut card_el: Element<'a, Message> = card_box.into();
    if data.on_hover_enter.is_some() || data.on_hover_exit.is_some() || data.on_card_press.is_some()
    {
        let mut area = mouse_area(card_el);
        if let Some(msg) = data.on_hover_enter {
            area = area.on_enter(msg);
        }
        if let Some(msg) = data.on_hover_exit {
            area = area.on_exit(msg);
        }
        if let Some(msg) = data.on_card_press {
            area = area.on_press(msg);
        }
        card_el = area.into();
    }
    card_el
}

#[must_use]
pub fn toast_card<'a, Message: Clone + 'a>(
    ui: &UiTheme,
    tone: ToastTone,
    title: impl Into<String>,
    body: Option<String>,
    on_dismiss: Option<Message>,
) -> Element<'a, Message> {
    toast_card_styled(
        ui,
        ToastStyle::default(),
        ToastCardData {
            tone,
            icon: None,
            title: title.into(),
            body,
            delta: None,
            action: None,
            on_dismiss,
            on_card_press: None,
            on_hover_enter: None,
            on_hover_exit: None,
        },
    )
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

pub struct ModalDialogSpec<'a, Message> {
    pub title: String,
    pub title_icon: Option<IconName>,
    pub header_actions: Option<Element<'a, Message>>,
    pub body: Element<'a, Message>,
    pub footer: Option<Element<'a, Message>>,
    pub on_close: Option<(Message, String)>,
    pub max_width: Option<f32>,
    pub max_height: Option<f32>,
}

impl<'a, Message: Clone + 'a> ModalDialogSpec<'a, Message> {
    #[must_use]
    pub fn view_fixed_body(self, ui: &UiTheme) -> Element<'a, Message> {
        build_modal_dialog(ui, self, false)
    }
}

fn build_modal_header<'a, Message: Clone + 'a>(
    ui: &UiTheme,
    title: String,
    title_icon: Option<IconName>,
    header_actions: Option<Element<'a, Message>>,
    on_close: Option<(Message, String)>,
) -> Element<'a, Message> {
    let pal = ui.palette;
    let mut header = Row::new()
        .spacing(ui.tokens.spacing.sm)
        .align_y(Vertical::Center);
    if let Some(icon_name) = title_icon {
        header = header.push(icon(
            icon_name,
            ui.tokens.scaled(15.0),
            pal.accent_fg.to_iced(),
        ));
    }
    header = header
        .push(
            text(title)
                .size(ui.tokens.text.body)
                .font(ui.tokens.fonts.semibold)
                .color(pal.text_primary.to_iced()),
        )
        .push(Space::new().width(Length::Fill));
    if let Some(actions) = header_actions {
        header = header.push(actions);
    }
    if let Some((close_msg, close_tip)) = on_close {
        header = header.push(dialog_close_button(ui, close_msg, close_tip));
    }
    container(header)
        .width(Length::Fill)
        .padding(Padding::from([
            ui.tokens.scaled(6.0),
            ui.tokens.scaled(14.0),
        ]))
        .align_y(Vertical::Center)
        .into()
}

fn build_modal_dialog<'a, Message: Clone + 'a>(
    ui: &UiTheme,
    spec: ModalDialogSpec<'a, Message>,
    scroll_body: bool,
) -> Element<'a, Message> {
    let pal = ui.palette;
    let elev = ui.tokens.elevation;
    let header = build_modal_header(
        ui,
        spec.title,
        spec.title_icon,
        spec.header_actions,
        spec.on_close,
    );
    let bounded_height = spec.max_height;
    let body_pad = if bounded_height.is_some() {
        Padding::from([ui.tokens.scaled(10.0), ui.tokens.scaled(14.0)])
    } else {
        Padding::from([ui.tokens.scaled(12.0), ui.tokens.scaled(14.0)])
    };
    let body_inner = container(spec.body).width(Length::Fill).padding(body_pad);
    let body_el: Element<'a, Message> = if bounded_height.is_some() && scroll_body {
        scrollable(body_inner).height(Length::Fill).into()
    } else if bounded_height.is_some() {
        body_inner.height(Length::Fill).into()
    } else {
        body_inner.into()
    };

    let mut panel_content = Column::new()
        .width(Length::Fill)
        .push(header)
        .push(hairline_h(ui))
        .push(body_el);
    if bounded_height.is_some() {
        panel_content = panel_content.height(Length::Fill);
    }
    if let Some(footer) = spec.footer {
        if bounded_height.is_some() {
            panel_content = panel_content.push(hairline_h(ui));
        }
        let footer_pad = if bounded_height.is_some() {
            Padding::from([ui.tokens.scaled(8.0), ui.tokens.scaled(14.0)])
        } else {
            Padding {
                top: 0.0,
                right: ui.tokens.scaled(14.0),
                bottom: ui.tokens.scaled(12.0),
                left: ui.tokens.scaled(14.0),
            }
        };
        panel_content = panel_content.push(
            container(footer)
                .width(Length::Fill)
                .padding(footer_pad)
                .align_x(Horizontal::Right),
        );
    }

    let bg = pal.surface.to_iced();
    let border_color = pal.border_strong.to_iced();
    let border_width = ui.tokens.control.border_width;
    let radius = ui.tokens.radius.lg;
    let shadow_color = pal.shadow_color.to_iced_alpha(pal.dialog_shadow_alpha);
    let scrim_color = pal.shadow_color.to_iced_alpha(pal.scrim_alpha);
    let max_width = spec.max_width.unwrap_or(ui.tokens.control.dialog_max_width);

    let mut dialog_box = container(panel_content)
        .max_width(max_width)
        .width(Length::Fill)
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
    if let Some(max_height) = bounded_height {
        dialog_box = dialog_box.max_height(max_height);
    }

    let backdrop = container(dialog_box)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .padding(ui.tokens.scaled(16.0))
        .style(move |_| container::Style {
            background: Some(Background::Color(scrim_color)),
            ..container::Style::default()
        });

    opaque(backdrop)
}

#[must_use]
pub fn modal_dialog_custom<'a, Message: Clone + 'a>(
    ui: &UiTheme,
    spec: ModalDialogSpec<'a, Message>,
) -> Element<'a, Message> {
    build_modal_dialog(ui, spec, true)
}

#[must_use]
pub fn modal_dialog<'a, Message: Clone + 'a>(
    ui: &UiTheme,
    title: impl Into<String>,
    body: impl Into<Element<'a, Message>>,
    footer: impl Into<Element<'a, Message>>,
    on_close: Option<(Message, String)>,
) -> Element<'a, Message> {
    modal_dialog_custom(
        ui,
        ModalDialogSpec {
            title: title.into(),
            title_icon: None,
            header_actions: None,
            body: body.into(),
            footer: Some(footer.into()),
            on_close,
            max_width: None,
            max_height: None,
        },
    )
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

    use super::{ToastSizeMode, ToastStyle, ToastTone, truncate_toast_text};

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

    #[test]
    fn toast_style_widths_scale_monotonically() {
        let ui = UiTheme::new(
            ThemePalette::build(ThemeVariant::Dark, DEFAULT_ACCENT, 0),
            UiTokens::default(),
        );
        let compact = ToastStyle {
            size: ToastSizeMode::Compact,
            ..ToastStyle::default()
        }
        .width_px(&ui);
        let standard = ToastStyle::default().width_px(&ui);
        let large = ToastStyle {
            size: ToastSizeMode::Large,
            ..ToastStyle::default()
        }
        .width_px(&ui);
        assert!(compact < standard);
        assert!(standard < large);
    }

    #[test]
    fn truncate_toast_text_respects_utf8_boundaries() {
        assert_eq!(truncate_toast_text("Сохранено", 20), "Сохранено");
        assert_eq!(
            truncate_toast_text("Сохранено на диск", 10),
            "Сохранено\u{2026}"
        );
        assert_eq!(truncate_toast_text("abcdefgh", 5), "abcd\u{2026}");
    }
}
