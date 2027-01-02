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
pub const MIN_SIDEBAR_WIDTH_PX: u16 = 120;
pub const MAX_SIDEBAR_WIDTH_PX: u16 = 240;
pub const DEFAULT_SIDEBAR_WIDTH_PX: u16 = 144;
pub const MIN_EDGE_NAV_SIZE_PX: u16 = 24;
pub const MAX_EDGE_NAV_SIZE_PX: u16 = 64;
pub const DEFAULT_EDGE_NAV_SIZE_PX: u16 = 36;
pub const MIN_FIXED_WINDOW_WIDTH: u32 = 320;
pub const MAX_FIXED_WINDOW_WIDTH: u32 = 7680;
pub const DEFAULT_FIXED_WINDOW_WIDTH: u32 = 1024;
pub const MIN_FIXED_WINDOW_HEIGHT: u32 = 240;
pub const MAX_FIXED_WINDOW_HEIGHT: u32 = 4320;
pub const DEFAULT_FIXED_WINDOW_HEIGHT: u32 = 680;
pub const MAX_FLOATING_AUTOHIDE_SECS: u16 = 60;
pub const DEFAULT_ANNOTATE_COLOR: &str = "#E11D48";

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
pub enum PdfModeSwitcherStyle {
    #[default]
    DropdownHover,
    DropdownClick,
    Expanded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PdfReadingMode {
    #[default]
    Paper,
    Sepia,
    Night,
}

impl PdfReadingMode {
    #[must_use]
    pub const fn cycle(self) -> Self {
        match self {
            Self::Paper => Self::Sepia,
            Self::Sepia => Self::Night,
            Self::Night => Self::Paper,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PdfTextSelectMode {
    #[default]
    AutoOnHover,
    ToggleTool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PdfHighlightColor {
    #[default]
    Auto,
    Subtle,
    Sky,
    Mint,
    Sand,
    Peach,
    Lavender,
}

impl PdfHighlightColor {
    pub const ALL: &'static [Self] = &[
        Self::Auto,
        Self::Subtle,
        Self::Sky,
        Self::Mint,
        Self::Sand,
        Self::Peach,
        Self::Lavender,
    ];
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
pub enum EditPanelPosition {
    #[default]
    Right,
    Bottom,
    Top,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeymapPreset {
    #[default]
    Kadrj,
    PicView,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilmstripThumbSize {
    Compact,
    #[default]
    Standard,
    Large,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarDefaultTab {
    #[default]
    Pages,
    Files,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarDocAutoOpen {
    Off,
    #[default]
    MultipageOnly,
    AllDocuments,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FullscreenClickNav {
    Off,
    #[default]
    ScreenHalves,
    LeftNextRightPrev,
    LeftNextOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeNavMode {
    Off,
    #[default]
    Hover,
    Always,
    FullscreenOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeNavIconStyle {
    #[default]
    Chevron,
    Arrow,
    Triangle,
    DoubleChevron,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiShadowLevel {
    Off,
    #[default]
    Subtle,
    Medium,
    Strong,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageDefaultZoom {
    #[default]
    FitDownscaleOnly,
    FitStretch,
    FitWidth,
    Actual100,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PdfDefaultZoom {
    #[default]
    FitWindow,
    FitWidth,
    Actual100,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowBehaviorMode {
    #[default]
    RememberLast,
    AutoFitImage,
    StartMaximized,
    FixedSize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileNavBoundaryMode {
    #[default]
    AllFiles,
    ImagesOnly,
    Off,
    Ask,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotateUnsavedBehavior {
    #[default]
    Ask,
    Save,
    SaveAs,
    Discard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotateToolPref {
    #[default]
    Pen,
    Highlighter,
    Eraser,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotateThicknessPref {
    Thin,
    #[default]
    Medium,
    Thick,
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
    pub window_behavior: WindowBehaviorMode,
    pub fixed_window_width: u32,
    pub fixed_window_height: u32,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub default_image_zoom: ImageDefaultZoom,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub default_pdf_zoom: PdfDefaultZoom,
    pub remember_file_state: bool,
    pub backup_original_to_trash: bool,
    pub confirm_delete_to_trash: bool,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub annotate_unsaved_behavior: AnnotateUnsavedBehavior,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub annotate_tool: AnnotateToolPref,
    pub annotate_color_hex: String,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub annotate_thickness: AnnotateThicknessPref,
    pub reset_zoom_on_window_shrink: bool,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub nav_boundary_images: FileNavBoundaryMode,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub nav_boundary_tiff: FileNavBoundaryMode,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub nav_boundary_pdf: FileNavBoundaryMode,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub backdrop: BackdropMode,
    pub taskbar_progress: bool,
    pub always_on_top: bool,
    pub linux_system_decorations: bool,
    pub single_instance: bool,
    pub title_template: String,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub pdf_view_mode: PdfViewMode,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub pdf_mode_switcher_style: PdfModeSwitcherStyle,
    pub pdf_cover_separate: bool,
    pub pdf_highlight_current_page: bool,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub pdf_current_page_color: PdfHighlightColor,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub pdf_reading_mode: PdfReadingMode,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub pdf_text_select_mode: PdfTextSelectMode,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub pdf_selection_color: PdfHighlightColor,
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
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub fullscreen_click_nav: FullscreenClickNav,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub edge_nav_mode: EdgeNavMode,
    pub edge_nav_backdrop: bool,
    pub edge_nav_shadow: bool,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub edge_nav_icon_style: EdgeNavIconStyle,
    pub edge_nav_size_px: u16,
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
            window_behavior: WindowBehaviorMode::RememberLast,
            fixed_window_width: DEFAULT_FIXED_WINDOW_WIDTH,
            fixed_window_height: DEFAULT_FIXED_WINDOW_HEIGHT,
            default_image_zoom: ImageDefaultZoom::FitDownscaleOnly,
            default_pdf_zoom: PdfDefaultZoom::FitWindow,
            remember_file_state: true,
            backup_original_to_trash: false,
            confirm_delete_to_trash: true,
            annotate_unsaved_behavior: AnnotateUnsavedBehavior::Ask,
            annotate_tool: AnnotateToolPref::Pen,
            annotate_color_hex: DEFAULT_ANNOTATE_COLOR.to_string(),
            annotate_thickness: AnnotateThicknessPref::Medium,
            reset_zoom_on_window_shrink: true,
            nav_boundary_images: FileNavBoundaryMode::ImagesOnly,
            nav_boundary_tiff: FileNavBoundaryMode::Ask,
            nav_boundary_pdf: FileNavBoundaryMode::Off,
            backdrop: BackdropMode::Auto,
            taskbar_progress: true,
            always_on_top: false,
            linux_system_decorations: false,
            single_instance: false,
            title_template: DEFAULT_TITLE_TEMPLATE.to_string(),
            pdf_view_mode: PdfViewMode::Single,
            pdf_mode_switcher_style: PdfModeSwitcherStyle::DropdownHover,
            pdf_cover_separate: true,
            pdf_highlight_current_page: true,
            pdf_current_page_color: PdfHighlightColor::Auto,
            pdf_reading_mode: PdfReadingMode::Paper,
            pdf_text_select_mode: PdfTextSelectMode::AutoOnHover,
            pdf_selection_color: PdfHighlightColor::Auto,
            slideshow_interval_secs: DEFAULT_SLIDESHOW_INTERVAL_SECS,
            slideshow_loop: true,
            wheel_image: WheelAction::Zoom,
            ctrl_wheel_image: WheelAction::Zoom,
            wheel_pdf: WheelAction::Navigate,
            ctrl_wheel_pdf: WheelAction::Zoom,
            fullscreen_click_nav: FullscreenClickNav::ScreenHalves,
            edge_nav_mode: EdgeNavMode::Hover,
            edge_nav_backdrop: true,
            edge_nav_shadow: true,
            edge_nav_icon_style: EdgeNavIconStyle::Chevron,
            edge_nav_size_px: DEFAULT_EDGE_NAV_SIZE_PX,
            other: BTreeMap::new(),
        }
    }
}

fn normalize_hex_color(raw: &str, fallback: &str) -> String {
    let clean = raw.trim().trim_start_matches('#');
    if clean.len() == 6 && clean.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        format!("#{}", clean.to_ascii_uppercase())
    } else {
        fallback.to_string()
    }
}

impl ViewerConfig {
    #[must_use]
    pub fn normalized(mut self) -> Self {
        self.title_template = self.title_template.trim().to_string();
        self.slideshow_interval_secs = self
            .slideshow_interval_secs
            .clamp(MIN_SLIDESHOW_INTERVAL_SECS, MAX_SLIDESHOW_INTERVAL_SECS);
        self.edge_nav_size_px = self
            .edge_nav_size_px
            .clamp(MIN_EDGE_NAV_SIZE_PX, MAX_EDGE_NAV_SIZE_PX);
        self.fixed_window_width = self
            .fixed_window_width
            .clamp(MIN_FIXED_WINDOW_WIDTH, MAX_FIXED_WINDOW_WIDTH);
        self.fixed_window_height = self
            .fixed_window_height
            .clamp(MIN_FIXED_WINDOW_HEIGHT, MAX_FIXED_WINDOW_HEIGHT);
        self.auto_fit_window = self.window_behavior == WindowBehaviorMode::AutoFitImage;
        self.annotate_color_hex =
            normalize_hex_color(&self.annotate_color_hex, DEFAULT_ANNOTATE_COLOR);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiLayoutConfig {
    pub show_left_filmstrip: bool,
    pub auto_open_multipage_sidebar: bool,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub sidebar_doc_auto_open: SidebarDocAutoOpen,
    pub sidebar_auto_open_on_edit: bool,
    pub sidebar_width_px: u16,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub sidebar_thumb_size: FilmstripThumbSize,
    pub sidebar_show_labels: bool,
    pub sidebar_auto_scroll: bool,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub sidebar_multipage_tab: SidebarDefaultTab,
    pub show_properties_panel: bool,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub bottom_bar_style: BottomBarStyle,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub panel_shadows: UiShadowLevel,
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
    pub floating_toolbar_rel: Option<(u16, u16)>,
    pub floating_toolbar_show_orient: bool,
    pub floating_toolbar_show_settings: bool,
    pub floating_toolbar_autohide_secs: u16,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub edit_panel_position: EditPanelPosition,
    pub keep_edit_mode_on_file_switch: bool,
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
            auto_open_multipage_sidebar: true,
            sidebar_doc_auto_open: SidebarDocAutoOpen::MultipageOnly,
            sidebar_auto_open_on_edit: true,
            sidebar_width_px: DEFAULT_SIDEBAR_WIDTH_PX,
            sidebar_thumb_size: FilmstripThumbSize::Standard,
            sidebar_show_labels: true,
            sidebar_auto_scroll: true,
            sidebar_multipage_tab: SidebarDefaultTab::Pages,
            show_properties_panel: false,
            bottom_bar_style: BottomBarStyle::Docked,
            panel_shadows: UiShadowLevel::Subtle,
            bottom_bar_blocks: default_bottom_bar_blocks(),
            bottom_bar_items: BTreeMap::new(),
            qat_actions: default_qat_actions(),
            show_top_pin: true,
            show_top_theme_toggle: true,
            show_top_accent_cycle: true,
            floating_toolbar_enabled: true,
            floating_toolbar_orientation: FloatingBarOrientation::Horizontal,
            floating_toolbar_position: None,
            floating_toolbar_rel: None,
            floating_toolbar_show_orient: true,
            floating_toolbar_show_settings: false,
            floating_toolbar_autohide_secs: 0,
            edit_panel_position: EditPanelPosition::Right,
            keep_edit_mode_on_file_switch: true,
            action_placements: BTreeMap::new(),
            action_order: Vec::new(),
            other: BTreeMap::new(),
        }
    }
}

impl UiLayoutConfig {
    #[must_use]
    pub fn normalized(mut self) -> Self {
        if !self.auto_open_multipage_sidebar
            && self.sidebar_doc_auto_open == SidebarDocAutoOpen::MultipageOnly
        {
            self.sidebar_doc_auto_open = SidebarDocAutoOpen::Off;
        }
        self.auto_open_multipage_sidebar = self.sidebar_doc_auto_open != SidebarDocAutoOpen::Off;
        self.floating_toolbar_autohide_secs = self
            .floating_toolbar_autohide_secs
            .min(MAX_FLOATING_AUTOHIDE_SECS);
        self.sidebar_width_px = self
            .sidebar_width_px
            .clamp(MIN_SIDEBAR_WIDTH_PX, MAX_SIDEBAR_WIDTH_PX);
        self.bottom_bar_blocks = normalize_bottom_bar_blocks(self.bottom_bar_blocks);
        self.qat_actions = normalize_unique_ids(self.qat_actions);
        self.action_order = normalize_unique_ids(self.action_order);
        self.floating_toolbar_rel = self
            .floating_toolbar_rel
            .map(|(rx, ry)| (rx.min(1000), ry.min(1000)));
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
        ActionPlacement, AnnotateThicknessPref, AnnotateToolPref, AnnotateUnsavedBehavior,
        BackdropMode, BottomBarBlockId, DEFAULT_ANNOTATE_COLOR, EdgeNavIconStyle, EdgeNavMode,
        EditPanelPosition, FileNavBoundaryMode, FilmstripThumbSize, FullscreenClickNav,
        ImageDefaultZoom, KeymapConfig, KeymapPreset, MAX_EDGE_NAV_SIZE_PX,
        MAX_FIXED_WINDOW_HEIGHT, MAX_FIXED_WINDOW_WIDTH, MAX_FLOATING_AUTOHIDE_SECS,
        MAX_SIDEBAR_WIDTH_PX, MIN_EDGE_NAV_SIZE_PX, MIN_FIXED_WINDOW_HEIGHT,
        MIN_FIXED_WINDOW_WIDTH, MIN_SIDEBAR_WIDTH_PX, PdfDefaultZoom, PdfHighlightColor,
        PdfModeSwitcherStyle, PdfReadingMode, PdfTextSelectMode, PdfViewMode, SidebarDefaultTab,
        SidebarDocAutoOpen, UiLayoutConfig, UiShadowLevel, ViewerConfig, WheelAction,
        WindowBehaviorMode,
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
        assert_eq!(
            def.pdf_mode_switcher_style,
            PdfModeSwitcherStyle::DropdownHover
        );
        assert!(def.pdf_cover_separate);
        assert!(def.pdf_highlight_current_page);
        assert_eq!(def.pdf_current_page_color, PdfHighlightColor::Auto);
        assert_eq!(def.pdf_reading_mode, PdfReadingMode::Paper);
        assert_eq!(def.pdf_text_select_mode, PdfTextSelectMode::AutoOnHover);
        assert_eq!(def.pdf_selection_color, PdfHighlightColor::Auto);
        assert_eq!(PdfReadingMode::Paper.cycle(), PdfReadingMode::Sepia);
        assert_eq!(PdfReadingMode::Sepia.cycle(), PdfReadingMode::Night);
        assert_eq!(PdfReadingMode::Night.cycle(), PdfReadingMode::Paper);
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

        let small_nav = ViewerConfig {
            edge_nav_size_px: 8,
            ..ViewerConfig::default()
        }
        .normalized();
        assert_eq!(small_nav.edge_nav_size_px, MIN_EDGE_NAV_SIZE_PX);

        let big_nav = ViewerConfig {
            edge_nav_size_px: 120,
            ..ViewerConfig::default()
        }
        .normalized();
        assert_eq!(big_nav.edge_nav_size_px, MAX_EDGE_NAV_SIZE_PX);
        assert_eq!(def.fullscreen_click_nav, FullscreenClickNav::ScreenHalves);
        assert_eq!(def.edge_nav_mode, EdgeNavMode::Hover);
        assert_eq!(def.edge_nav_icon_style, EdgeNavIconStyle::Chevron);
        assert!(def.edge_nav_backdrop);
        assert!(def.edge_nav_shadow);
        assert_eq!(def.window_behavior, WindowBehaviorMode::RememberLast);
        assert_eq!(def.default_image_zoom, ImageDefaultZoom::FitDownscaleOnly);
        assert_eq!(def.default_pdf_zoom, PdfDefaultZoom::FitWindow);
        assert!(def.remember_file_state);
        assert!(!def.backup_original_to_trash);
        assert!(def.confirm_delete_to_trash);
        assert_eq!(def.annotate_unsaved_behavior, AnnotateUnsavedBehavior::Ask);
        assert_eq!(def.annotate_tool, AnnotateToolPref::Pen);
        assert_eq!(def.annotate_color_hex, DEFAULT_ANNOTATE_COLOR);
        assert_eq!(def.annotate_thickness, AnnotateThicknessPref::Medium);
        assert!(def.reset_zoom_on_window_shrink);
        assert_eq!(def.nav_boundary_images, FileNavBoundaryMode::ImagesOnly);
        assert_eq!(def.nav_boundary_tiff, FileNavBoundaryMode::Ask);
        assert_eq!(def.nav_boundary_pdf, FileNavBoundaryMode::Off);

        let fixed_clamped = ViewerConfig {
            window_behavior: WindowBehaviorMode::FixedSize,
            fixed_window_width: 100,
            fixed_window_height: 99_999,
            ..ViewerConfig::default()
        }
        .normalized();
        assert_eq!(fixed_clamped.fixed_window_width, MIN_FIXED_WINDOW_WIDTH);
        assert_eq!(fixed_clamped.fixed_window_height, MAX_FIXED_WINDOW_HEIGHT);
        assert!(!fixed_clamped.auto_fit_window);
        assert_eq!(MAX_FIXED_WINDOW_WIDTH, 7680);
        assert_eq!(MIN_FIXED_WINDOW_HEIGHT, 240);

        let color_norm = ViewerConfig {
            annotate_color_hex: " 2563eb ".to_string(),
            ..ViewerConfig::default()
        }
        .normalized();
        assert_eq!(color_norm.annotate_color_hex, "#2563EB");

        let bad_color = ViewerConfig {
            annotate_color_hex: "oops".to_string(),
            ..ViewerConfig::default()
        }
        .normalized();
        assert_eq!(bad_color.annotate_color_hex, DEFAULT_ANNOTATE_COLOR);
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
    fn sidebar_layout_clamps_width_and_applies_lenient_defaults() {
        let narrow = UiLayoutConfig {
            sidebar_width_px: 40,
            ..UiLayoutConfig::default()
        }
        .normalized();
        assert_eq!(narrow.sidebar_width_px, MIN_SIDEBAR_WIDTH_PX);

        let wide = UiLayoutConfig {
            sidebar_width_px: 500,
            ..UiLayoutConfig::default()
        }
        .normalized();
        assert_eq!(wide.sidebar_width_px, MAX_SIDEBAR_WIDTH_PX);

        let parsed: UiLayoutConfig =
            serde_json::from_str(r#"{"sidebar_thumb_size": "huge"}"#).unwrap();
        assert_eq!(parsed.sidebar_thumb_size, FilmstripThumbSize::Standard);
        assert_eq!(parsed.sidebar_multipage_tab, SidebarDefaultTab::Pages);
        assert_eq!(parsed.panel_shadows, UiShadowLevel::Subtle);

        let clamped_rel = UiLayoutConfig {
            floating_toolbar_rel: Some((1500, 500)),
            floating_toolbar_autohide_secs: 999,
            ..UiLayoutConfig::default()
        }
        .normalized();
        assert_eq!(clamped_rel.floating_toolbar_rel, Some((1000, 500)));
        assert_eq!(
            clamped_rel.floating_toolbar_autohide_secs,
            MAX_FLOATING_AUTOHIDE_SECS
        );
        assert!(clamped_rel.floating_toolbar_show_orient);
        assert!(!clamped_rel.floating_toolbar_show_settings);

        let legacy_off: UiLayoutConfig =
            serde_json::from_str(r#"{"auto_open_multipage_sidebar": false}"#).unwrap();
        let legacy_norm = legacy_off.normalized();
        assert_eq!(legacy_norm.sidebar_doc_auto_open, SidebarDocAutoOpen::Off);
        assert!(!legacy_norm.auto_open_multipage_sidebar);

        assert_eq!(
            UiLayoutConfig::default().edit_panel_position,
            EditPanelPosition::Right
        );
        assert!(UiLayoutConfig::default().sidebar_auto_open_on_edit);
        assert!(UiLayoutConfig::default().keep_edit_mode_on_file_switch);
        let top_cfg: UiLayoutConfig =
            serde_json::from_str(r#"{"edit_panel_position": "TOP"}"#).unwrap();
        assert_eq!(top_cfg.edit_panel_position, EditPanelPosition::Top);
        let bottom_cfg: UiLayoutConfig =
            serde_json::from_str(r#"{"edit_panel_position": "bottom"}"#).unwrap();
        assert_eq!(bottom_cfg.edit_panel_position, EditPanelPosition::Bottom);
        let invalid_cfg: UiLayoutConfig =
            serde_json::from_str(r#"{"edit_panel_position": "left"}"#).unwrap();
        assert_eq!(invalid_cfg.edit_panel_position, EditPanelPosition::Right);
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
