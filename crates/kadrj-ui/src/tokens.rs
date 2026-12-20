//! Scalable design tokens (`80–150%`), typography, spacing, radii, control metrics,
//! elevation shadows, tabular numeric font defaults, and `reduced_motion`-aware timings.

use std::time::Duration;

use iced::font::{Family, Stretch, Style, Weight};
use iced::{Font, Padding};

pub const MIN_UI_SCALE_PERCENT: u16 = 80;
pub const MAX_UI_SCALE_PERCENT: u16 = 150;
pub const DEFAULT_UI_SCALE_PERCENT: u16 = 100;

const MENU_MOTION_MS: u64 = 80;
const FAST_MOTION_MS: u64 = 120;
const BASE_MOTION_MS: u64 = 180;
const EXIT_MOTION_MS: u64 = 120;
const TOAST_AUTO_DISMISS_MS: u64 = 4_000;

#[must_use]
pub fn clamp_scale_percent(scale_percent: u16) -> u16 {
    scale_percent.clamp(MIN_UI_SCALE_PERCENT, MAX_UI_SCALE_PERCENT)
}

fn scale_px(base: f32, factor: f32) -> f32 {
    (base * factor * 2.0).round() / 2.0
}

fn scale_px_whole(base: f32, factor: f32) -> f32 {
    (base * factor).round().max(1.0)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpacingTokens {
    pub xxs: f32,
    pub xs: f32,
    pub sm: f32,
    pub md: f32,
    pub lg: f32,
    pub xl: f32,
    pub xxl: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RadiusTokens {
    pub xs: f32,
    pub sm: f32,
    pub md: f32,
    pub lg: f32,
    pub pill: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TypographyTokens {
    pub display: f32,
    pub title: f32,
    pub section: f32,
    pub body: f32,
    pub caption: f32,
    pub micro: f32,
    pub line_height_tight: f32,
    pub line_height_normal: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ControlMetrics {
    pub height_sm: f32,
    pub height_md: f32,
    pub height_lg: f32,
    pub icon_sm: f32,
    pub icon_md: f32,
    pub icon_lg: f32,
    pub border_width: f32,
    pub focus_ring_width: f32,
    pub accent_bar_width: f32,
    pub toggle_width: f32,
    pub toggle_height: f32,
    pub toggle_padding: f32,
    pub card_padding: Padding,
    pub row_padding: Padding,
    pub content_max_width: f32,
    pub dialog_max_width: f32,
    pub toast_width: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ElevationTokens {
    pub toast_offset_y: f32,
    pub toast_blur: f32,
    pub dialog_offset_y: f32,
    pub dialog_blur: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MotionTokens {
    pub reduced: bool,
    pub menu: Duration,
    pub fast: Duration,
    pub base: Duration,
    pub exit: Duration,
    pub toast_dismiss: Duration,
}

impl MotionTokens {
    #[must_use]
    pub const fn new(reduced: bool) -> Self {
        if reduced {
            Self {
                reduced: true,
                menu: Duration::ZERO,
                fast: Duration::ZERO,
                base: Duration::ZERO,
                exit: Duration::ZERO,
                toast_dismiss: Duration::from_millis(TOAST_AUTO_DISMISS_MS),
            }
        } else {
            Self {
                reduced: false,
                menu: Duration::from_millis(MENU_MOTION_MS),
                fast: Duration::from_millis(FAST_MOTION_MS),
                base: Duration::from_millis(BASE_MOTION_MS),
                exit: Duration::from_millis(EXIT_MOTION_MS),
                toast_dismiss: Duration::from_millis(TOAST_AUTO_DISMISS_MS),
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FontTokens {
    pub regular: Font,
    pub medium: Font,
    pub semibold: Font,
    pub tabular: Font,
    pub mono: Font,
}

impl Default for FontTokens {
    fn default() -> Self {
        Self {
            regular: Font::DEFAULT,
            // Windows Segoe UI has no Weight::Medium (500) and falls back to CJK full-width Cyrillic.
            medium: Font::DEFAULT,
            semibold: Font {
                family: Family::SansSerif,
                weight: Weight::Semibold,
                stretch: Stretch::Normal,
                style: Style::Normal,
            },
            tabular: Font::DEFAULT,
            mono: Font::MONOSPACE,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UiTokens {
    pub scale_percent: u16,
    pub scale_factor: f32,
    pub spacing: SpacingTokens,
    pub radius: RadiusTokens,
    pub text: TypographyTokens,
    pub control: ControlMetrics,
    pub elevation: ElevationTokens,
    pub motion: MotionTokens,
    pub fonts: FontTokens,
}

impl UiTokens {
    #[must_use]
    pub fn new(scale_percent: u16, reduced_motion: bool) -> Self {
        let clamped_percent = clamp_scale_percent(scale_percent);
        let factor = f32::from(clamped_percent) / 100.0;

        let spacing = SpacingTokens {
            xxs: scale_px_whole(2.0, factor),
            xs: scale_px_whole(4.0, factor),
            sm: scale_px_whole(8.0, factor),
            md: scale_px_whole(12.0, factor),
            lg: scale_px_whole(16.0, factor),
            xl: scale_px_whole(24.0, factor),
            xxl: scale_px_whole(32.0, factor),
        };

        let radius = RadiusTokens {
            xs: scale_px_whole(4.0, factor),
            sm: scale_px_whole(6.0, factor),
            md: scale_px_whole(8.0, factor),
            lg: scale_px_whole(12.0, factor),
            pill: 999.0,
        };

        let text = TypographyTokens {
            display: scale_px(24.0, factor),
            title: scale_px(20.0, factor),
            section: scale_px(15.0, factor),
            body: scale_px(14.0, factor),
            caption: scale_px(12.0, factor),
            micro: scale_px(11.0, factor),
            line_height_tight: 1.2,
            line_height_normal: 1.4,
        };

        let control = ControlMetrics {
            height_sm: scale_px_whole(28.0, factor),
            height_md: scale_px_whole(32.0, factor),
            height_lg: scale_px_whole(38.0, factor),
            icon_sm: scale_px_whole(14.0, factor),
            icon_md: scale_px_whole(16.0, factor),
            icon_lg: scale_px_whole(20.0, factor),
            border_width: if factor >= 1.35 { 1.5 } else { 1.0 },
            focus_ring_width: scale_px_whole(2.0, factor),
            accent_bar_width: scale_px_whole(3.0, factor),
            toggle_width: scale_px_whole(44.0, factor),
            toggle_height: scale_px_whole(24.0, factor),
            toggle_padding: scale_px_whole(3.0, factor),
            card_padding: Padding::from([spacing.md, spacing.lg]),
            row_padding: Padding::from([spacing.md, spacing.lg]),
            content_max_width: scale_px_whole(760.0, factor),
            dialog_max_width: scale_px_whole(440.0, factor),
            toast_width: scale_px_whole(340.0, factor),
        };

        let elevation = ElevationTokens {
            toast_offset_y: scale_px_whole(6.0, factor),
            toast_blur: scale_px_whole(18.0, factor),
            dialog_offset_y: scale_px_whole(12.0, factor),
            dialog_blur: scale_px_whole(28.0, factor),
        };

        Self {
            scale_percent: clamped_percent,
            scale_factor: factor,
            spacing,
            radius,
            text,
            control,
            elevation,
            motion: MotionTokens::new(reduced_motion),
            fonts: FontTokens::default(),
        }
    }

    #[must_use]
    pub fn scaled(&self, base_px: f32) -> f32 {
        scale_px(base_px, self.scale_factor)
    }

    #[must_use]
    pub fn with_fonts(mut self, fonts: FontTokens) -> Self {
        self.fonts = fonts;
        self
    }
}

impl Default for UiTokens {
    fn default() -> Self {
        Self::new(DEFAULT_UI_SCALE_PERCENT, false)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{
        DEFAULT_UI_SCALE_PERCENT, MAX_UI_SCALE_PERCENT, MIN_UI_SCALE_PERCENT, MotionTokens,
        UiTokens, clamp_scale_percent,
    };

    #[test]
    fn scale_percent_clamps_to_supported_bounds() {
        assert_eq!(clamp_scale_percent(40), MIN_UI_SCALE_PERCENT);
        assert_eq!(clamp_scale_percent(100), DEFAULT_UI_SCALE_PERCENT);
        assert_eq!(clamp_scale_percent(220), MAX_UI_SCALE_PERCENT);

        let min_tokens = UiTokens::new(50, false);
        let std_tokens = UiTokens::new(100, false);
        let max_tokens = UiTokens::new(200, false);

        assert_eq!(min_tokens.scale_percent, MIN_UI_SCALE_PERCENT);
        assert_eq!(max_tokens.scale_percent, MAX_UI_SCALE_PERCENT);
        assert!(min_tokens.text.body < std_tokens.text.body);
        assert!(std_tokens.text.body < max_tokens.text.body);
        assert!(min_tokens.control.height_md < std_tokens.control.height_md);
        assert!(std_tokens.control.height_md < max_tokens.control.height_md);
    }

    #[test]
    fn reduced_motion_zeroes_ui_transition_durations() {
        let animated = MotionTokens::new(false);
        assert!(!animated.reduced);
        assert_eq!(animated.menu, Duration::from_millis(80));
        assert_eq!(animated.fast, Duration::from_millis(120));
        assert_eq!(animated.base, Duration::from_millis(180));
        assert_eq!(animated.exit, Duration::from_millis(120));

        let instant = MotionTokens::new(true);
        assert!(instant.reduced);
        assert_eq!(instant.menu, Duration::ZERO);
        assert_eq!(instant.fast, Duration::ZERO);
        assert_eq!(instant.base, Duration::ZERO);
        assert_eq!(instant.exit, Duration::ZERO);
        assert!(instant.toast_dismiss > Duration::ZERO);
    }

    #[test]
    fn spacing_and_typography_scales_are_strictly_monotonic() {
        let tokens = UiTokens::default();
        assert!(tokens.spacing.xxs < tokens.spacing.xs);
        assert!(tokens.spacing.xs < tokens.spacing.sm);
        assert!(tokens.spacing.sm < tokens.spacing.md);
        assert!(tokens.spacing.md < tokens.spacing.lg);
        assert!(tokens.spacing.lg < tokens.spacing.xl);
        assert!(tokens.spacing.xl < tokens.spacing.xxl);

        assert!(tokens.text.micro < tokens.text.caption);
        assert!(tokens.text.caption < tokens.text.body);
        assert!(tokens.text.body < tokens.text.section);
        assert!(tokens.text.section < tokens.text.title);
        assert!(tokens.text.title < tokens.text.display);
    }
}
