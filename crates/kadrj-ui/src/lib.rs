//! Pure Iced design system for KadrJ: palettes, `OKLCH` accents, tokens, icons, and base widgets.

pub mod icons;
pub mod oklch;
pub mod palette;
pub mod tokens;
pub mod widgets;

pub use icons::{IconName, icon};
pub use oklch::{Oklch, Srgb, WCAG_AA_NORMAL, WCAG_UI_COMPONENT, contrast_ratio};
pub use palette::{
    ACCENT_PRESETS, AccentPreset, DARK, DEFAULT_ACCENT, GRAY, LIGHT, RawPalette, ThemePalette,
    ThemeVariant, accent_from_hue, best_text_on_accent, raw_palette,
};
pub use tokens::{
    ControlMetrics, DEFAULT_UI_SCALE_PERCENT, ElevationTokens, FontTokens, MAX_UI_SCALE_PERCENT,
    MIN_UI_SCALE_PERCENT, MotionTokens, RadiusTokens, SpacingTokens, TypographyTokens, UiTokens,
    clamp_scale_percent,
};
pub use widgets::{
    ButtonTone, DropdownOption, ModalDialogSpec, SegmentedOption, SplitMenuItem, ThemePreviewMode,
    ToastAction, ToastCardData, ToastDelta, ToastFontSize, ToastFontStyle, ToastLayoutPreset,
    ToastSizeMode, ToastStyle, ToastTone, ToastWrapMode, TooltipPosition, UiTheme, action_button,
    card, custom_accent_swatch, divider, dropdown, hairline_h, hairline_v, hue_strip, icon_button,
    modal_dialog, modal_dialog_custom, nav_item, numeric_stepper, section_card, segmented_control,
    setting_row, setting_row_item, settings_group, split_button, split_dropdown_button, text_field,
    theme_preview_card, toast_card, toast_card_styled, toggle_switch, toolbar_separator, ui_slider,
    ui_tooltip,
};

pub const CRATE_NAME: &str = "kadrj-ui";

#[must_use]
pub fn default_window_size() -> iced::Size {
    iced::Size::new(1024.0, 680.0)
}

#[cfg(test)]
mod tests {
    use super::{CRATE_NAME, default_window_size};

    #[test]
    fn crate_name_and_window_size() {
        assert_eq!(CRATE_NAME, "kadrj-ui");
        let size = default_window_size();
        assert!((size.width - 1024.0).abs() < f32::EPSILON);
        assert!((size.height - 680.0).abs() < f32::EPSILON);
    }
}
