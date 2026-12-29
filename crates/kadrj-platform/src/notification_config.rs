//! Notification appearance, placement, timing, and category configuration (`v2`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::deserialize_lenient_enum;

pub const MIN_TOAST_DURATION_SECS: u8 = 2;
pub const MAX_TOAST_DURATION_SECS: u8 = 15;
pub const DEFAULT_TOAST_DURATION_SECS: u8 = 4;
pub const MIN_ALERT_TOAST_DURATION_SECS: u8 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppNotificationMode {
    Off,
    #[default]
    InApp,
    Os,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToastPosition {
    TopLeft,
    TopCenter,
    TopRight,
    BottomLeft,
    BottomCenter,
    #[default]
    BottomRight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToastSize {
    Compact,
    #[default]
    Standard,
    Large,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToastTextWrap {
    #[default]
    Wrap,
    Truncate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToastCardPreset {
    #[default]
    Full,
    Compact,
    Minimal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToastTextSize {
    Small,
    #[default]
    Normal,
    Large,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToastTextStyle {
    #[default]
    Standard,
    Bold,
    Calm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationCategory {
    Clipboard,
    Editing,
    #[default]
    Compression,
    Deletion,
    Interface,
    Alerts,
}

impl NotificationCategory {
    pub const ALL: &'static [Self] = &[
        Self::Clipboard,
        Self::Editing,
        Self::Compression,
        Self::Deletion,
        Self::Interface,
        Self::Alerts,
    ];
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationCategories {
    pub clipboard: bool,
    pub editing: bool,
    pub compression: bool,
    pub deletion: bool,
    pub interface: bool,
    pub alerts: bool,
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

impl Default for NotificationCategories {
    fn default() -> Self {
        Self {
            clipboard: true,
            editing: true,
            compression: true,
            deletion: true,
            interface: true,
            alerts: true,
            other: BTreeMap::new(),
        }
    }
}

impl NotificationCategories {
    #[must_use]
    pub const fn is_enabled(&self, category: NotificationCategory) -> bool {
        match category {
            NotificationCategory::Clipboard => self.clipboard,
            NotificationCategory::Editing => self.editing,
            NotificationCategory::Compression => self.compression,
            NotificationCategory::Deletion => self.deletion,
            NotificationCategory::Interface => self.interface,
            NotificationCategory::Alerts => self.alerts,
        }
    }

    pub fn toggle(&mut self, category: NotificationCategory) {
        match category {
            NotificationCategory::Clipboard => self.clipboard = !self.clipboard,
            NotificationCategory::Editing => self.editing = !self.editing,
            NotificationCategory::Compression => self.compression = !self.compression,
            NotificationCategory::Deletion => self.deletion = !self.deletion,
            NotificationCategory::Interface => self.interface = !self.interface,
            NotificationCategory::Alerts => self.alerts = !self.alerts,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationConfig {
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub app_mode: AppNotificationMode,
    pub in_app_enabled: bool,
    pub native_background_enabled: bool,
    pub os_context_menu_enabled: bool,
    pub os_context_menu_show_delta: bool,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub position: ToastPosition,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub native_position: ToastPosition,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub size: ToastSize,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub card_preset: ToastCardPreset,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub text_wrap: ToastTextWrap,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub text_size: ToastTextSize,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub text_style: ToastTextStyle,
    pub duration_secs: u8,
    pub pause_on_hover: bool,
    pub categories: NotificationCategories,
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

impl Default for NotificationConfig {
    fn default() -> Self {
        Self {
            app_mode: AppNotificationMode::InApp,
            in_app_enabled: true,
            native_background_enabled: true,
            os_context_menu_enabled: true,
            os_context_menu_show_delta: true,
            position: ToastPosition::BottomRight,
            native_position: ToastPosition::BottomRight,
            size: ToastSize::Standard,
            card_preset: ToastCardPreset::Full,
            text_wrap: ToastTextWrap::Wrap,
            text_size: ToastTextSize::Normal,
            text_style: ToastTextStyle::Standard,
            duration_secs: DEFAULT_TOAST_DURATION_SECS,
            pause_on_hover: true,
            categories: NotificationCategories::default(),
            other: BTreeMap::new(),
        }
    }
}

impl NotificationConfig {
    #[must_use]
    pub fn from_legacy_enabled(enabled: bool) -> Self {
        if enabled {
            Self::default()
        } else {
            Self {
                app_mode: AppNotificationMode::Off,
                in_app_enabled: false,
                native_background_enabled: false,
                os_context_menu_enabled: false,
                ..Self::default()
            }
        }
    }

    #[must_use]
    pub fn normalized(mut self) -> Self {
        if self.app_mode == AppNotificationMode::InApp && !self.in_app_enabled {
            self.app_mode = AppNotificationMode::Off;
        }
        self.in_app_enabled = self.app_mode == AppNotificationMode::InApp;
        if self.app_mode == AppNotificationMode::Os {
            self.native_background_enabled = true;
        }
        self.duration_secs = self
            .duration_secs
            .clamp(MIN_TOAST_DURATION_SECS, MAX_TOAST_DURATION_SECS);
        self
    }

    pub fn set_app_mode(&mut self, mode: AppNotificationMode) {
        self.app_mode = mode;
        self.in_app_enabled = mode == AppNotificationMode::InApp;
        if mode == AppNotificationMode::Os {
            self.native_background_enabled = true;
        }
    }

    #[must_use]
    pub const fn native_bg_locked(&self) -> bool {
        matches!(self.app_mode, AppNotificationMode::Os)
    }

    #[must_use]
    pub const fn any_enabled(&self) -> bool {
        !matches!(self.app_mode, AppNotificationMode::Off)
            || self.native_background_enabled
            || self.os_context_menu_enabled
    }

    #[must_use]
    pub const fn effective_duration_secs(&self, is_alert: bool) -> u8 {
        if is_alert && self.duration_secs < MIN_ALERT_TOAST_DURATION_SECS {
            MIN_ALERT_TOAST_DURATION_SECS
        } else {
            self.duration_secs
        }
    }

    #[must_use]
    pub const fn is_category_enabled(&self, category: NotificationCategory) -> bool {
        self.categories.is_enabled(category)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AppNotificationMode, DEFAULT_TOAST_DURATION_SECS, MAX_TOAST_DURATION_SECS,
        MIN_ALERT_TOAST_DURATION_SECS, MIN_TOAST_DURATION_SECS, NotificationCategory,
        NotificationConfig, ToastCardPreset, ToastPosition, ToastSize, ToastTextSize,
        ToastTextStyle, ToastTextWrap,
    };

    #[test]
    fn defaults_and_duration_clamping_match_v037_contract() {
        let def = NotificationConfig::default();
        assert_eq!(def.app_mode, AppNotificationMode::InApp);
        assert!(def.in_app_enabled);
        assert!(def.native_background_enabled);
        assert!(def.os_context_menu_enabled);
        assert!(def.os_context_menu_show_delta);
        assert_eq!(def.position, ToastPosition::BottomRight);
        assert_eq!(def.native_position, ToastPosition::BottomRight);
        assert_eq!(def.size, ToastSize::Standard);
        assert_eq!(def.card_preset, ToastCardPreset::Full);
        assert_eq!(def.text_wrap, ToastTextWrap::Wrap);
        assert_eq!(def.text_size, ToastTextSize::Normal);
        assert_eq!(def.text_style, ToastTextStyle::Standard);
        assert_eq!(def.duration_secs, DEFAULT_TOAST_DURATION_SECS);
        assert!(def.pause_on_hover);
        assert_eq!(NotificationCategory::ALL.len(), 6);
        assert_eq!(def.effective_duration_secs(false), 4);
        assert_eq!(
            def.effective_duration_secs(true),
            MIN_ALERT_TOAST_DURATION_SECS
        );

        let too_short = NotificationConfig {
            duration_secs: 0,
            ..NotificationConfig::default()
        }
        .normalized();
        assert_eq!(too_short.duration_secs, MIN_TOAST_DURATION_SECS);

        let too_long = NotificationConfig {
            duration_secs: 99,
            ..NotificationConfig::default()
        }
        .normalized();
        assert_eq!(too_long.duration_secs, MAX_TOAST_DURATION_SECS);
        assert_eq!(
            too_long.effective_duration_secs(true),
            MAX_TOAST_DURATION_SECS
        );
    }

    #[test]
    fn lenient_deserialization_and_category_toggles_work() {
        let raw = r#"{
            "position": "TOP_LEFT",
            "native_position": "TOP_CENTER",
            "size": "gigantic",
            "card_preset": "minimal",
            "text_wrap": "truncate",
            "text_size": "LARGE",
            "text_style": "unknown_style",
            "duration_secs": 10,
            "categories": { "clipboard": false }
        }"#;
        let mut parsed: NotificationConfig = serde_json::from_str(raw).unwrap();
        assert_eq!(parsed.position, ToastPosition::TopLeft);
        assert_eq!(parsed.native_position, ToastPosition::TopCenter);
        assert_eq!(parsed.size, ToastSize::Standard);
        assert_eq!(parsed.card_preset, ToastCardPreset::Minimal);
        assert_eq!(parsed.text_wrap, ToastTextWrap::Truncate);
        assert_eq!(parsed.text_size, ToastTextSize::Large);
        assert_eq!(parsed.text_style, ToastTextStyle::Standard);
        assert!(!parsed.is_category_enabled(NotificationCategory::Clipboard));
        assert!(parsed.is_category_enabled(NotificationCategory::Alerts));

        parsed.categories.toggle(NotificationCategory::Clipboard);
        assert!(parsed.is_category_enabled(NotificationCategory::Clipboard));
    }

    #[test]
    fn os_mode_locks_native_background_and_legacy_false_maps_to_off() {
        let mut cfg = NotificationConfig {
            native_background_enabled: false,
            ..NotificationConfig::default()
        };
        cfg.set_app_mode(AppNotificationMode::Os);
        assert!(cfg.native_background_enabled);
        assert!(cfg.native_bg_locked());
        assert!(!cfg.in_app_enabled);

        let legacy_off: NotificationConfig =
            serde_json::from_str(r#"{"in_app_enabled": false}"#).unwrap();
        let normalized = legacy_off.normalized();
        assert_eq!(normalized.app_mode, AppNotificationMode::Off);
        assert!(!normalized.in_app_enabled);
    }
}
