//! Unified notification presentation bridge between `NotificationConfig` and `kadrj-ui` toasts.

use std::path::PathBuf;

use iced::alignment::{Horizontal, Vertical};
use iced::widget::container;
use iced::{Element, Length, Padding};
use kadrj_platform::{
    NativeToastDelta, NativeToastPayload, NativeToastTone, NotificationCategory,
    NotificationConfig, ToastCardPreset, ToastPosition, ToastSize, ToastTextSize, ToastTextStyle,
    ToastTextWrap, append_app_log, dispatch_native_toast,
};
use kadrj_ui::{
    IconName, ToastCardData, ToastDelta, ToastFontSize, ToastFontStyle, ToastLayoutPreset,
    ToastSizeMode, ToastStyle, ToastTone, ToastWrapMode, UiTheme, toast_card_styled,
};
use kadrj_viewer::format_delta_label;
use rust_i18n::t;

use crate::app::{ActiveToast, Message};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ToastSample {
    pub(crate) tone: ToastTone,
    pub(crate) icon: Option<IconName>,
    pub(crate) title: String,
    pub(crate) body: Option<String>,
    pub(crate) delta: Option<ToastDelta>,
}

#[derive(Debug, Clone)]
pub(crate) struct ToastNotice {
    pub(crate) category: NotificationCategory,
    pub(crate) tone: ToastTone,
    pub(crate) title: String,
    pub(crate) body: Option<String>,
    pub(crate) delta: Option<ToastDelta>,
    pub(crate) allow_background_native: bool,
}

impl ToastNotice {
    #[must_use]
    pub(crate) fn new(
        category: NotificationCategory,
        tone: ToastTone,
        title: impl Into<String>,
    ) -> Self {
        Self {
            category,
            tone,
            title: title.into(),
            body: None,
            delta: None,
            allow_background_native: false,
        }
    }

    #[must_use]
    pub(crate) fn with_body(mut self, body: impl Into<String>) -> Self {
        self.body = Some(body.into());
        self
    }

    #[must_use]
    pub(crate) fn with_body_opt(mut self, body: Option<String>) -> Self {
        self.body = body;
        self
    }

    #[must_use]
    pub(crate) fn with_delta(mut self, delta: Option<ToastDelta>) -> Self {
        self.delta = delta;
        self
    }

    #[must_use]
    pub(crate) const fn background(mut self) -> Self {
        self.allow_background_native = true;
        self
    }
}

#[must_use]
pub(crate) fn toast_delta_from_bytes(before: u64, after: u64) -> Option<ToastDelta> {
    if before == 0 {
        return None;
    }
    let label = format_delta_label(before, after)?;
    Some(ToastDelta {
        label,
        positive_saving: after <= before,
    })
}

#[must_use]
pub(crate) const fn category_title_key(category: NotificationCategory) -> &'static str {
    match category {
        NotificationCategory::Clipboard => "notif.cat_clipboard",
        NotificationCategory::Editing => "notif.cat_editing",
        NotificationCategory::Compression => "notif.cat_compression",
        NotificationCategory::Deletion => "notif.cat_deletion",
        NotificationCategory::Interface => "notif.cat_interface",
        NotificationCategory::Alerts => "notif.cat_alerts",
    }
}

#[must_use]
pub(crate) const fn category_desc_key(category: NotificationCategory) -> &'static str {
    match category {
        NotificationCategory::Clipboard => "notif.cat_clipboard_desc",
        NotificationCategory::Editing => "notif.cat_editing_desc",
        NotificationCategory::Compression => "notif.cat_compression_desc",
        NotificationCategory::Deletion => "notif.cat_deletion_desc",
        NotificationCategory::Interface => "notif.cat_interface_desc",
        NotificationCategory::Alerts => "notif.cat_alerts_desc",
    }
}

#[must_use]
pub(crate) const fn category_icon(category: NotificationCategory) -> IconName {
    match category {
        NotificationCategory::Clipboard => IconName::Copy,
        NotificationCategory::Editing => IconName::Save,
        NotificationCategory::Compression => IconName::Compress,
        NotificationCategory::Deletion => IconName::Trash,
        NotificationCategory::Interface => IconName::Sliders,
        NotificationCategory::Alerts => IconName::Warning,
    }
}

#[must_use]
pub(crate) fn sample_toast_for_category(category: NotificationCategory) -> ToastSample {
    match category {
        NotificationCategory::Clipboard => ToastSample {
            tone: ToastTone::Success,
            icon: None,
            title: t!("msg.copied_image").into_owned(),
            body: None,
            delta: None,
        },
        NotificationCategory::Editing => ToastSample {
            tone: ToastTone::Success,
            icon: None,
            title: t!("edit.saved").into_owned(),
            body: Some("photo_01.jpg".to_string()),
            delta: None,
        },
        NotificationCategory::Compression => ToastSample {
            tone: ToastTone::Success,
            icon: None,
            title: t!("notif.sample_compress_title").into_owned(),
            body: Some(t!("notif.sample_compress_body").into_owned()),
            delta: Some(ToastDelta {
                label: "\u{2212}67%".to_string(),
                positive_saving: true,
            }),
        },
        NotificationCategory::Deletion => ToastSample {
            tone: ToastTone::Danger,
            icon: Some(IconName::Trash),
            title: t!("msg.moved_to_trash").into_owned(),
            body: Some("photo_01.jpg".to_string()),
            delta: None,
        },
        NotificationCategory::Interface => ToastSample {
            tone: ToastTone::Info,
            icon: None,
            title: t!("settings.page_reset_done").into_owned(),
            body: None,
            delta: None,
        },
        NotificationCategory::Alerts => ToastSample {
            tone: ToastTone::Warning,
            icon: None,
            title: t!("edit.save_failed").into_owned(),
            body: Some(t!("notif.sample_alert_body").into_owned()),
            delta: None,
        },
    }
}

const fn to_native_tone(tone: ToastTone) -> NativeToastTone {
    match tone {
        ToastTone::Info => NativeToastTone::Info,
        ToastTone::Success => NativeToastTone::Success,
        ToastTone::Warning => NativeToastTone::Warning,
        ToastTone::Danger => NativeToastTone::Danger,
    }
}

#[must_use]
pub(crate) const fn is_alert_notification(category: NotificationCategory, tone: ToastTone) -> bool {
    !matches!(category, NotificationCategory::Deletion)
        && matches!(tone, ToastTone::Warning | ToastTone::Danger)
}

#[must_use]
pub(crate) fn build_native_toast_payload(
    cfg: &NotificationConfig,
    category: NotificationCategory,
    sample: ToastSample,
    log_path: Option<PathBuf>,
) -> NativeToastPayload {
    let tone = to_native_tone(sample.tone);
    let is_alert = is_alert_notification(category, sample.tone);
    let delta = if cfg.os_context_menu_show_delta {
        sample.delta.map(|val| NativeToastDelta {
            label: val.label,
            positive_saving: val.positive_saving,
        })
    } else {
        None
    };
    NativeToastPayload {
        tone,
        is_deletion: category == NotificationCategory::Deletion,
        title: sample.title,
        body: sample.body,
        delta,
        log_path,
        log_label: t!("notif.open_log").into_owned(),
        duration_secs: cfg.effective_duration_secs(is_alert),
    }
}

pub(crate) fn dispatch_sample_native_toast(
    category: NotificationCategory,
    cfg: &NotificationConfig,
) -> Result<(), String> {
    let sample = sample_toast_for_category(category);
    let log_path = if category == NotificationCategory::Alerts {
        append_app_log("WARN", &sample.title)
    } else {
        None
    };
    let payload = build_native_toast_payload(cfg, category, sample, log_path);
    dispatch_native_toast(&payload)
}

pub(crate) fn dispatch_notice_native_toast(
    notice: &ToastNotice,
    cfg: &NotificationConfig,
) -> Result<(), String> {
    let is_alert = is_alert_notification(notice.category, notice.tone);
    let log_path = if is_alert {
        let level = if notice.tone == ToastTone::Danger {
            "ERROR"
        } else {
            "WARN"
        };
        let entry = match notice.body.as_deref() {
            Some(detail) if !detail.trim().is_empty() => format!("{}: {detail}", notice.title),
            _ => notice.title.clone(),
        };
        append_app_log(level, &entry)
    } else {
        None
    };
    let sample = ToastSample {
        tone: notice.tone,
        icon: (notice.category == NotificationCategory::Deletion).then_some(IconName::Trash),
        title: notice.title.clone(),
        body: notice.body.clone(),
        delta: notice.delta.clone(),
    };
    let payload = build_native_toast_payload(cfg, notice.category, sample, log_path);
    dispatch_native_toast(&payload)
}

#[must_use]
pub(crate) const fn toast_style_from_config(cfg: &NotificationConfig) -> ToastStyle {
    let size = match cfg.size {
        ToastSize::Compact => ToastSizeMode::Compact,
        ToastSize::Standard => ToastSizeMode::Standard,
        ToastSize::Large => ToastSizeMode::Large,
    };
    let preset = match cfg.card_preset {
        ToastCardPreset::Full => ToastLayoutPreset::Full,
        ToastCardPreset::Compact => ToastLayoutPreset::Compact,
        ToastCardPreset::Minimal => ToastLayoutPreset::Minimal,
    };
    let wrap = match cfg.text_wrap {
        ToastTextWrap::Wrap => ToastWrapMode::Wrap,
        ToastTextWrap::Truncate => ToastWrapMode::Truncate,
    };
    let text_size = match cfg.text_size {
        ToastTextSize::Small => ToastFontSize::Small,
        ToastTextSize::Normal => ToastFontSize::Normal,
        ToastTextSize::Large => ToastFontSize::Large,
    };
    let text_style = match cfg.text_style {
        ToastTextStyle::Standard => ToastFontStyle::Standard,
        ToastTextStyle::Bold => ToastFontStyle::Bold,
        ToastTextStyle::Calm => ToastFontStyle::Calm,
    };
    ToastStyle {
        size,
        preset,
        wrap,
        text_size,
        text_style,
        frameless: false,
    }
}

#[must_use]
pub(crate) const fn toast_alignment(position: ToastPosition) -> (Horizontal, Vertical) {
    match position {
        ToastPosition::TopLeft => (Horizontal::Left, Vertical::Top),
        ToastPosition::TopCenter => (Horizontal::Center, Vertical::Top),
        ToastPosition::TopRight => (Horizontal::Right, Vertical::Top),
        ToastPosition::BottomLeft => (Horizontal::Left, Vertical::Bottom),
        ToastPosition::BottomCenter => (Horizontal::Center, Vertical::Bottom),
        ToastPosition::BottomRight => (Horizontal::Right, Vertical::Bottom),
    }
}

#[must_use]
pub(crate) fn toast_overlay_padding(
    ui: &UiTheme,
    position: ToastPosition,
    fullscreen: bool,
    settings_open: bool,
) -> Padding {
    let side_pad = ui.tokens.spacing.lg;
    let is_top = matches!(
        position,
        ToastPosition::TopLeft | ToastPosition::TopCenter | ToastPosition::TopRight
    );
    let top_pad = if fullscreen {
        side_pad
    } else if settings_open {
        ui.tokens.scaled(56.0)
    } else {
        ui.tokens.scaled(48.0)
    };
    let bottom_pad = if fullscreen || settings_open {
        side_pad
    } else {
        ui.tokens.scaled(58.0)
    };
    Padding {
        top: if is_top { top_pad } else { side_pad },
        right: side_pad,
        bottom: if is_top { side_pad } else { bottom_pad },
        left: side_pad,
    }
}

#[must_use]
pub(crate) fn view_in_app_toast<'a>(
    ui: &UiTheme,
    cfg: &NotificationConfig,
    fullscreen: bool,
    settings_open: bool,
    toast: &ActiveToast,
) -> Element<'a, Message> {
    let style = toast_style_from_config(cfg);
    let (horiz, vert) = toast_alignment(cfg.position);
    let on_card_press =
        (cfg.card_preset == ToastCardPreset::Minimal).then_some(Message::DismissToast);
    let on_hover_enter = cfg.pause_on_hover.then_some(Message::ToastHover(true));
    let on_hover_exit = cfg.pause_on_hover.then_some(Message::ToastHover(false));
    let delta = if cfg.os_context_menu_show_delta {
        toast.delta.clone()
    } else {
        None
    };

    let card = toast_card_styled(
        ui,
        style,
        ToastCardData {
            tone: toast.tone,
            icon: toast.icon,
            title: toast.title.clone(),
            body: toast.body.clone(),
            delta,
            action: None,
            on_dismiss: Some(Message::DismissToast),
            on_card_press,
            on_hover_enter,
            on_hover_exit,
        },
    );

    container(card)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(horiz)
        .align_y(vert)
        .padding(toast_overlay_padding(
            ui,
            cfg.position,
            fullscreen,
            settings_open,
        ))
        .into()
}

#[cfg(test)]
mod tests {
    use iced::alignment::{Horizontal, Vertical};
    use kadrj_platform::{
        MIN_ALERT_TOAST_DURATION_SECS, NotificationCategory, NotificationConfig, ToastPosition,
    };
    use kadrj_ui::{
        DEFAULT_ACCENT, IconName, ThemePalette, ThemeVariant, ToastTone, UiTheme, UiTokens,
    };

    use super::{
        build_native_toast_payload, category_desc_key, category_title_key,
        sample_toast_for_category, toast_alignment, toast_overlay_padding,
    };

    #[test]
    fn toast_alignment_covers_all_six_positions() {
        assert_eq!(
            toast_alignment(ToastPosition::TopLeft),
            (Horizontal::Left, Vertical::Top)
        );
        assert_eq!(
            toast_alignment(ToastPosition::TopCenter),
            (Horizontal::Center, Vertical::Top)
        );
        assert_eq!(
            toast_alignment(ToastPosition::TopRight),
            (Horizontal::Right, Vertical::Top)
        );
        assert_eq!(
            toast_alignment(ToastPosition::BottomLeft),
            (Horizontal::Left, Vertical::Bottom)
        );
        assert_eq!(
            toast_alignment(ToastPosition::BottomCenter),
            (Horizontal::Center, Vertical::Bottom)
        );
        assert_eq!(
            toast_alignment(ToastPosition::BottomRight),
            (Horizontal::Right, Vertical::Bottom)
        );
    }

    #[test]
    fn toast_overlay_padding_avoids_top_and_bottom_bars_when_windowed() {
        let ui = UiTheme::new(
            ThemePalette::build(ThemeVariant::Dark, DEFAULT_ACCENT, 0),
            UiTokens::default(),
        );
        let top_windowed = toast_overlay_padding(&ui, ToastPosition::TopRight, false, false);
        let top_fullscreen = toast_overlay_padding(&ui, ToastPosition::TopRight, true, false);
        assert!(top_windowed.top > top_fullscreen.top);

        let bottom_windowed = toast_overlay_padding(&ui, ToastPosition::BottomRight, false, false);
        let bottom_settings = toast_overlay_padding(&ui, ToastPosition::BottomRight, false, true);
        assert!(bottom_windowed.bottom > bottom_settings.bottom);
    }

    #[test]
    fn every_category_has_non_empty_metadata_and_preview_sample() {
        for &category in NotificationCategory::ALL {
            assert_ne!(category_title_key(category), "");
            assert_ne!(category_desc_key(category), "");
            let sample = sample_toast_for_category(category);
            assert_ne!(sample.title.trim(), "");
        }
        let compress_sample = sample_toast_for_category(NotificationCategory::Compression);
        assert!(compress_sample.delta.is_some());
        let del_sample = sample_toast_for_category(NotificationCategory::Deletion);
        assert_eq!(del_sample.tone, ToastTone::Danger);
        assert_eq!(del_sample.icon, Some(IconName::Trash));
    }

    #[test]
    fn native_payload_respects_alert_duration_deletion_flag_and_delta_toggle() {
        let mut cfg = NotificationConfig::default();
        let del_payload = build_native_toast_payload(
            &cfg,
            NotificationCategory::Deletion,
            sample_toast_for_category(NotificationCategory::Deletion),
            None,
        );
        assert!(del_payload.is_deletion);
        assert!(!del_payload.is_alert());
        assert_eq!(del_payload.duration_secs, cfg.duration_secs);

        let alert_payload = build_native_toast_payload(
            &cfg,
            NotificationCategory::Alerts,
            sample_toast_for_category(NotificationCategory::Alerts),
            None,
        );
        assert!(!alert_payload.is_deletion);
        assert!(alert_payload.is_alert());
        assert!(alert_payload.duration_secs >= MIN_ALERT_TOAST_DURATION_SECS);

        cfg.os_context_menu_show_delta = false;
        let compress_payload = build_native_toast_payload(
            &cfg,
            NotificationCategory::Compression,
            sample_toast_for_category(NotificationCategory::Compression),
            None,
        );
        assert!(!compress_payload.is_deletion);
        assert!(compress_payload.delta.is_none());
    }
}
