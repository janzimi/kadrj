//! Viewer, customizable UI layout, and keymap configuration schema (`v2`).

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::config::deserialize_lenient_enum;

pub const DEFAULT_TITLE_TEMPLATE: &str = "{resolution} · {size} · {zoom}";
pub const DEFAULT_SLIDESHOW_INTERVAL_SECS: u16 = 5;
pub const MIN_SLIDESHOW_INTERVAL_SECS: u16 = 1;
pub const MAX_SLIDESHOW_INTERVAL_SECS: u16 = 300;
pub const MAX_BINDINGS_PER_ACTION: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackdropMode {
    #[default]
    Auto,
    Checker,
    DarkGray,
    LightGray,
    Black,
    White,
    WindowBg,
}

impl BackdropMode {
    #[must_use]
    pub const fn cycle(self) -> Self {
        match self {
            Self::Auto => Self::Checker,
            Self::Checker => Self::DarkGray,
            Self::DarkGray => Self::LightGray,
            Self::LightGray => Self::Black,
            Self::Black => Self::White,
            Self::White => Self::WindowBg,
            Self::WindowBg => Self::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FallbackSortField {
    #[default]
    NaturalName,
    Modified,
    Size,
    Extension,
    Created,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PdfViewMode {
    #[default]
    Single,
    Continuous,
    Spread,
    ContinuousSpread,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WheelAction {
    #[default]
    Zoom,
    Navigate,
    Scroll,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BottomBarStyle {
    #[default]
    Docked,
    Capsule,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BottomBarBlockId {
    Zoom,
    Navigation,
    Actions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionPlacement {
    Right,
    More,
    Floating,
    #[default]
    Hidden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FloatingBarOrientation {
    #[default]
    Horizontal,
    Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeymapPreset {
    #[default]
    Kadrj,
    PicView,
}

fn deserialize_lenient_block_list<'de, D>(
    deserializer: D,
) -> Result<Vec<BottomBarBlockId>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = Vec::<Value>::deserialize(deserializer)?;
    let mut out = Vec::with_capacity(raw.len());
    for item in raw {
        let normalized = match item {
            Value::String(text) => Value::String(text.trim().to_ascii_lowercase()),
            other => other,
        };
        if let Ok(block) = BottomBarBlockId::deserialize(normalized) {
            out.push(block);
        }
    }
    Ok(out)
}

fn deserialize_lenient_enum_map<'de, D, T>(deserializer: D) -> Result<BTreeMap<String, T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    let raw = BTreeMap::<String, Value>::deserialize(deserializer)?;
    let mut out = BTreeMap::new();
    for (key, val) in raw {
        let trimmed_key = key.trim();
        if trimmed_key.is_empty() {
            continue;
        }
        let normalized = match val {
            Value::String(text) => Value::String(text.trim().to_ascii_lowercase()),
            other => other,
        };
        if let Ok(parsed) = T::deserialize(normalized) {
            out.insert(trimmed_key.to_string(), parsed);
        }
    }
    Ok(out)
}

fn default_bottom_bar_blocks() -> Vec<BottomBarBlockId> {
    vec![
        BottomBarBlockId::Zoom,
        BottomBarBlockId::Navigation,
        BottomBarBlockId::Actions,
    ]
}

fn default_qat_actions() -> Vec<String> {
    vec!["filmstrip".to_string(), "print".to_string()]
}

fn normalize_bottom_bar_blocks(blocks: Vec<BottomBarBlockId>) -> Vec<BottomBarBlockId> {
    let mut result = Vec::with_capacity(3);
    for block in blocks {
        if !result.contains(&block) {
            result.push(block);
        }
    }
    for required in [
        BottomBarBlockId::Zoom,
        BottomBarBlockId::Navigation,
        BottomBarBlockId::Actions,
    ] {
        if !result.contains(&required) {
            result.push(required);
        }
    }
    result
}

fn normalize_unique_ids(items: Vec<String>) -> Vec<String> {
    let mut out = Vec::with_capacity(items.len());
    for raw in items {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && !out.iter().any(|existing| existing == trimmed) {
            out.push(trimmed.to_string());
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewerConfig {
    pub loop_folder: bool,
    pub follow_file_manager_sort: bool,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub fallback_sort_field: FallbackSortField,
    pub fallback_sort_descending: bool,
    pub auto_fit_window: bool,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub backdrop: BackdropMode,
    pub taskbar_progress: bool,
    pub always_on_top: bool,
    pub linux_system_decorations: bool,
    pub single_instance: bool,
    pub title_template: String,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub pdf_view_mode: PdfViewMode,
    pub pdf_cover_separate: bool,
    pub slideshow_interval_secs: u16,
    pub slideshow_loop: bool,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub wheel_image: WheelAction,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub ctrl_wheel_image: WheelAction,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub wheel_pdf: WheelAction,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub ctrl_wheel_pdf: WheelAction,
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

impl Default for ViewerConfig {
    fn default() -> Self {
        Self {
            loop_folder: false,
            follow_file_manager_sort: true,
            fallback_sort_field: FallbackSortField::NaturalName,
            fallback_sort_descending: false,
            auto_fit_window: false,
            backdrop: BackdropMode::Auto,
            taskbar_progress: true,
            always_on_top: false,
            linux_system_decorations: false,
            single_instance: false,
            title_template: DEFAULT_TITLE_TEMPLATE.to_string(),
            pdf_view_mode: PdfViewMode::Single,
            pdf_cover_separate: true,
            slideshow_interval_secs: DEFAULT_SLIDESHOW_INTERVAL_SECS,
            slideshow_loop: true,
            wheel_image: WheelAction::Zoom,
            ctrl_wheel_image: WheelAction::Zoom,
            wheel_pdf: WheelAction::Navigate,
            ctrl_wheel_pdf: WheelAction::Zoom,
            other: BTreeMap::new(),
        }
    }
}

impl ViewerConfig {
    #[must_use]
    pub fn normalized(mut self) -> Self {
        self.title_template = self.title_template.trim().to_string();
        self.slideshow_interval_secs = self
            .slideshow_interval_secs
            .clamp(MIN_SLIDESHOW_INTERVAL_SECS, MAX_SLIDESHOW_INTERVAL_SECS);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiLayoutConfig {
    pub show_left_filmstrip: bool,
    pub show_properties_panel: bool,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub bottom_bar_style: BottomBarStyle,
    #[serde(deserialize_with = "deserialize_lenient_block_list")]
    pub bottom_bar_blocks: Vec<BottomBarBlockId>,
    pub bottom_bar_items: BTreeMap<String, Vec<String>>,
    pub qat_actions: Vec<String>,
    pub show_top_pin: bool,
    pub show_top_theme_toggle: bool,
    pub show_top_accent_cycle: bool,
    pub floating_toolbar_enabled: bool,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub floating_toolbar_orientation: FloatingBarOrientation,
    pub floating_toolbar_position: Option<(i32, i32)>,
    #[serde(deserialize_with = "deserialize_lenient_enum_map")]
    pub action_placements: BTreeMap<String, ActionPlacement>,
    pub action_order: Vec<String>,
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

impl Default for UiLayoutConfig {
    fn default() -> Self {
        Self {
            show_left_filmstrip: false,
            show_properties_panel: false,
            bottom_bar_style: BottomBarStyle::Docked,
            bottom_bar_blocks: default_bottom_bar_blocks(),
            bottom_bar_items: BTreeMap::new(),
            qat_actions: default_qat_actions(),
            show_top_pin: true,
            show_top_theme_toggle: true,
            show_top_accent_cycle: true,
            floating_toolbar_enabled: true,
            floating_toolbar_orientation: FloatingBarOrientation::Horizontal,
            floating_toolbar_position: None,
            action_placements: BTreeMap::new(),
            action_order: Vec::new(),
            other: BTreeMap::new(),
        }
    }
}

impl UiLayoutConfig {
    #[must_use]
    pub fn normalized(mut self) -> Self {
        self.bottom_bar_blocks = normalize_bottom_bar_blocks(self.bottom_bar_blocks);
        self.qat_actions = normalize_unique_ids(self.qat_actions);
        self.action_order = normalize_unique_ids(self.action_order);
        self.bottom_bar_items = self
            .bottom_bar_items
            .into_iter()
            .filter_map(|(key, values)| {
                let trimmed_key = key.trim().to_string();
                if trimmed_key.is_empty() {
                    return None;
                }
                let cleaned: Vec<String> = values
                    .into_iter()
                    .map(|val| val.trim().to_string())
                    .filter(|val| !val.is_empty())
                    .collect();
                Some((trimmed_key, cleaned))
            })
            .collect();
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeymapConfig {
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub preset: KeymapPreset,
    pub overrides: BTreeMap<String, Vec<String>>,
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

impl Default for KeymapConfig {
    fn default() -> Self {
        Self {
            preset: KeymapPreset::Kadrj,
            overrides: BTreeMap::new(),
            other: BTreeMap::new(),
        }
    }
}

impl KeymapConfig {
    #[must_use]
    pub fn normalized(mut self) -> Self {
        self.overrides = self
            .overrides
            .into_iter()
            .filter_map(|(action, bindings)| {
                let trimmed_action = action.trim().to_string();
                if trimmed_action.is_empty() {
                    return None;
                }
                let mut cleaned = normalize_unique_ids(bindings);
                cleaned.truncate(MAX_BINDINGS_PER_ACTION);
                Some((trimmed_action, cleaned))
            })
            .collect();
        self
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ActionPlacement, BackdropMode, BottomBarBlockId, KeymapConfig, KeymapPreset, PdfViewMode,
        UiLayoutConfig, ViewerConfig, WheelAction,
    };

    #[test]
    fn backdrop_cycle_visits_all_modes_and_returns_to_auto() {
        let mut mode = BackdropMode::Auto;
        let expected = [
            BackdropMode::Checker,
            BackdropMode::DarkGray,
            BackdropMode::LightGray,
            BackdropMode::Black,
            BackdropMode::White,
            BackdropMode::WindowBg,
            BackdropMode::Auto,
        ];
        for next in expected {
            mode = mode.cycle();
            assert_eq!(mode, next);
        }
    }

    #[test]
    fn viewer_config_defaults_and_clamping_match_v010_contract() {
        let def = ViewerConfig::default();
        assert_eq!(def.wheel_image, WheelAction::Zoom);
        assert_eq!(def.wheel_pdf, WheelAction::Navigate);
        assert_eq!(def.ctrl_wheel_pdf, WheelAction::Zoom);
        assert_eq!(def.backdrop, BackdropMode::Auto);
        assert_eq!(def.pdf_view_mode, PdfViewMode::Single);
        assert!(def.pdf_cover_separate);
        assert!(def.taskbar_progress);

        let clamped = ViewerConfig {
            slideshow_interval_secs: 999,
            title_template: "  {filename}  ".to_string(),
            ..ViewerConfig::default()
        }
        .normalized();
        assert_eq!(clamped.slideshow_interval_secs, 300);
        assert_eq!(clamped.title_template, "{filename}");

        let zero_interval = ViewerConfig {
            slideshow_interval_secs: 0,
            ..ViewerConfig::default()
        }
        .normalized();
        assert_eq!(zero_interval.slideshow_interval_secs, 1);
    }

    #[test]
    fn ui_layout_normalizes_blocks_qat_and_lenient_unknown_values() {
        let raw = r#"{
            "bottom_bar_blocks": ["actions", "future_block", "actions", "zoom"],
            "qat_actions": [" print ", "", "filmstrip", "print"],
            "action_placements": {
                "props": "RIGHT",
                "crop": "future_zone",
                "delete": "more"
            }
        }"#;
        let parsed: UiLayoutConfig = serde_json::from_str(raw).unwrap();
        let norm = parsed.normalized();

        assert_eq!(
            norm.bottom_bar_blocks,
            vec![
                BottomBarBlockId::Actions,
                BottomBarBlockId::Zoom,
                BottomBarBlockId::Navigation,
            ]
        );
        assert_eq!(norm.qat_actions, vec!["print", "filmstrip"]);
        assert_eq!(
            norm.action_placements.get("props"),
            Some(&ActionPlacement::Right)
        );
        assert_eq!(
            norm.action_placements.get("delete"),
            Some(&ActionPlacement::More)
        );
        assert!(!norm.action_placements.contains_key("crop"));
    }

    #[test]
    fn keymap_config_truncates_bindings_and_preserves_explicit_unbind() {
        let raw = r#"{
            "preset": "pic_view",
            "overrides": {
                "next_file": ["ArrowRight", "Space", "KeyD", "ArrowRight"],
                "delete_file": []
            }
        }"#;
        let parsed: KeymapConfig = serde_json::from_str(raw).unwrap();
        let norm = parsed.normalized();

        assert_eq!(norm.preset, KeymapPreset::PicView);
        assert_eq!(
            norm.overrides.get("next_file"),
            Some(&vec!["ArrowRight".to_string(), "Space".to_string()])
        );
        assert_eq!(norm.overrides.get("delete_file"), Some(&Vec::new()));
    }
}
