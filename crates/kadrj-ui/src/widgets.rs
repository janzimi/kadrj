//! Reusable Iced widgets styled via `ThemePalette` and `UiTokens`.

pub mod controls;
pub mod overlays;
pub mod surface;

use crate::palette::ThemePalette;
use crate::tokens::UiTokens;

pub use controls::{
    ButtonTone, SegmentedOption, ThemePreviewMode, action_button, icon_button, numeric_stepper,
    segmented_control, split_button, theme_preview_card, toggle_switch,
};
pub use overlays::{ToastTone, modal_dialog, toast_card};
pub use surface::{
    card, divider, nav_item, section_card, setting_row, setting_row_item, settings_group,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UiTheme {
    pub palette: ThemePalette,
    pub tokens: UiTokens,
}

impl UiTheme {
    #[must_use]
    pub const fn new(palette: ThemePalette, tokens: UiTokens) -> Self {
        Self { palette, tokens }
    }
}
