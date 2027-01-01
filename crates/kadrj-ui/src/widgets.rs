//! Reusable Iced widgets styled via `ThemePalette` and `UiTokens`.

pub mod button;
pub mod dropdown;
pub mod hue_strip;
pub mod overlays;
pub mod segmented;
pub mod slider;
pub mod split_button;
pub mod stepper;
pub mod surface;
pub mod text_field;
pub mod theme_preview;
pub mod toggle;

use crate::palette::ThemePalette;
use crate::tokens::UiTokens;

pub use button::{ButtonTone, action_button, icon_button};
pub use dropdown::{DropdownOption, dropdown};
pub use hue_strip::{custom_accent_swatch, hue_strip};
pub use overlays::{
    ModalDialogSpec, ToastAction, ToastCardData, ToastDelta, ToastFontSize, ToastFontStyle,
    ToastLayoutPreset, ToastSizeMode, ToastStyle, ToastTone, ToastWrapMode, TooltipPosition,
    modal_dialog, modal_dialog_custom, toast_card, toast_card_styled, ui_tooltip,
};
pub use segmented::{SegmentedOption, segmented_control};
pub use slider::ui_slider;
pub use split_button::{SplitMenuItem, split_button, split_dropdown_button};
pub use stepper::numeric_stepper;
pub use surface::{
    card, divider, hairline_h, hairline_v, nav_item, section_card, setting_row, setting_row_item,
    settings_group, toolbar_separator,
};
pub use text_field::text_field;
pub use theme_preview::{ThemePreviewMode, theme_preview_card};
pub use toggle::toggle_switch;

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
