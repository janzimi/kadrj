//! `LIGHT`, `DARK`, and `GRAY` (graphite) palettes with `OKLCH` accent auto-contrast (`WCAG >= 4.5:1`),
//! opaque hover/pressed shifts, and background/overlay tinting.

use iced::Color;

use crate::oklch::{Oklch, Srgb, WCAG_AA_NORMAL, WCAG_UI_COMPONENT, contrast_ratio};

const ON_ACCENT_LIGHT: Srgb = Srgb::WHITE;
const ON_ACCENT_DARK: Srgb = Srgb::from_rgb8(17, 19, 24);
const ACCENT_HOVER_DL: f32 = 0.045;
const ACCENT_PRESSED_DL: f32 = 0.090;
const NEUTRAL_HOVER_DL: f32 = 0.025;
const NEUTRAL_PRESSED_DL: f32 = 0.050;
const LIGHTNESS_SEARCH_STEPS: u16 = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeVariant {
    Light,
    #[default]
    Dark,
    Gray,
}

impl ThemeVariant {
    #[must_use]
    pub const fn is_light(self) -> bool {
        matches!(self, Self::Light)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AccentPreset {
    pub id: &'static str,
    pub hex: &'static str,
    pub color: Srgb,
}

pub const DEFAULT_ACCENT: Srgb = Srgb::from_rgb8(45, 114, 232);

pub const ACCENT_PRESETS: &[AccentPreset] = &[
    AccentPreset {
        id: "blue",
        hex: "#2D72E8",
        color: Srgb::from_rgb8(45, 114, 232),
    },
    AccentPreset {
        id: "indigo",
        hex: "#5B5CE6",
        color: Srgb::from_rgb8(91, 92, 230),
    },
    AccentPreset {
        id: "teal",
        hex: "#0D9488",
        color: Srgb::from_rgb8(13, 148, 136),
    },
    AccentPreset {
        id: "green",
        hex: "#1E9E52",
        color: Srgb::from_rgb8(30, 158, 82),
    },
    AccentPreset {
        id: "amber",
        hex: "#D97706",
        color: Srgb::from_rgb8(217, 119, 6),
    },
    AccentPreset {
        id: "rose",
        hex: "#E11D48",
        color: Srgb::from_rgb8(225, 29, 72),
    },
    AccentPreset {
        id: "slate",
        hex: "#64748B",
        color: Srgb::from_rgb8(100, 116, 139),
    },
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RawPalette {
    pub canvas: Srgb,
    pub surface: Srgb,
    pub surface_raised: Srgb,
    pub surface_sunken: Srgb,
    pub border: Srgb,
    pub border_strong: Srgb,
    pub text_primary: Srgb,
    pub text_secondary: Srgb,
    pub text_muted: Srgb,
    pub danger: Srgb,
    pub warning: Srgb,
    pub success: Srgb,
    pub overlay_surface: Srgb,
    pub overlay_border: Srgb,
    pub overlay_text: Srgb,
    pub overlay_text_muted: Srgb,
}

pub const LIGHT: RawPalette = RawPalette {
    canvas: Srgb::from_rgb8(245, 245, 245),
    surface: Srgb::from_rgb8(255, 255, 255),
    surface_raised: Srgb::from_rgb8(250, 250, 250),
    surface_sunken: Srgb::from_rgb8(236, 236, 236),
    border: Srgb::from_rgb8(226, 226, 226),
    border_strong: Srgb::from_rgb8(196, 196, 196),
    text_primary: Srgb::from_rgb8(26, 26, 26),
    text_secondary: Srgb::from_rgb8(72, 72, 72),
    text_muted: Srgb::from_rgb8(92, 92, 92),
    danger: Srgb::from_rgb8(180, 32, 32),
    warning: Srgb::from_rgb8(146, 82, 0),
    success: Srgb::from_rgb8(22, 108, 46),
    overlay_surface: Srgb::from_rgb8(32, 32, 32),
    overlay_border: Srgb::from_rgb8(62, 62, 62),
    overlay_text: Srgb::from_rgb8(245, 245, 245),
    overlay_text_muted: Srgb::from_rgb8(182, 182, 182),
};

pub const DARK: RawPalette = RawPalette {
    canvas: Srgb::from_rgb8(28, 28, 28),
    surface: Srgb::from_rgb8(39, 39, 39),
    surface_raised: Srgb::from_rgb8(47, 47, 47),
    surface_sunken: Srgb::from_rgb8(22, 22, 22),
    border: Srgb::from_rgb8(56, 56, 56),
    border_strong: Srgb::from_rgb8(78, 78, 78),
    text_primary: Srgb::from_rgb8(243, 243, 243),
    text_secondary: Srgb::from_rgb8(194, 194, 194),
    text_muted: Srgb::from_rgb8(162, 162, 162),
    danger: Srgb::from_rgb8(248, 134, 134),
    warning: Srgb::from_rgb8(238, 184, 88),
    success: Srgb::from_rgb8(102, 210, 130),
    overlay_surface: Srgb::from_rgb8(30, 30, 30),
    overlay_border: Srgb::from_rgb8(60, 60, 60),
    overlay_text: Srgb::from_rgb8(245, 245, 245),
    overlay_text_muted: Srgb::from_rgb8(182, 182, 182),
};

pub const GRAY: RawPalette = RawPalette {
    canvas: Srgb::from_rgb8(40, 42, 46),
    surface: Srgb::from_rgb8(49, 51, 56),
    surface_raised: Srgb::from_rgb8(58, 61, 67),
    surface_sunken: Srgb::from_rgb8(33, 35, 39),
    border: Srgb::from_rgb8(72, 75, 82),
    border_strong: Srgb::from_rgb8(96, 100, 110),
    text_primary: Srgb::from_rgb8(243, 244, 246),
    text_secondary: Srgb::from_rgb8(202, 206, 214),
    text_muted: Srgb::from_rgb8(176, 180, 188),
    danger: Srgb::from_rgb8(250, 152, 152),
    warning: Srgb::from_rgb8(242, 194, 102),
    success: Srgb::from_rgb8(118, 220, 146),
    overlay_surface: Srgb::from_rgb8(34, 36, 40),
    overlay_border: Srgb::from_rgb8(66, 69, 76),
    overlay_text: Srgb::from_rgb8(245, 245, 245),
    overlay_text_muted: Srgb::from_rgb8(186, 190, 198),
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemePalette {
    pub variant: ThemeVariant,
    pub canvas: Srgb,
    pub surface: Srgb,
    pub surface_raised: Srgb,
    pub surface_sunken: Srgb,
    pub surface_hover: Srgb,
    pub surface_pressed: Srgb,
    pub border: Srgb,
    pub border_strong: Srgb,
    pub text_primary: Srgb,
    pub text_secondary: Srgb,
    pub text_muted: Srgb,
    pub accent: Srgb,
    pub accent_hover: Srgb,
    pub accent_pressed: Srgb,
    pub accent_text: Srgb,
    pub accent_fg: Srgb,
    pub danger: Srgb,
    pub warning: Srgb,
    pub success: Srgb,
    pub overlay_surface: Srgb,
    pub overlay_border: Srgb,
    pub overlay_text: Srgb,
    pub overlay_text_muted: Srgb,
    pub overlay_info: Srgb,
    pub overlay_success: Srgb,
    pub overlay_warning: Srgb,
    pub overlay_danger: Srgb,
    pub shadow_color: Srgb,
    pub scrim_alpha: f32,
    pub toast_shadow_alpha: f32,
    pub dialog_shadow_alpha: f32,
}

#[must_use]
pub const fn raw_palette(variant: ThemeVariant) -> RawPalette {
    match variant {
        ThemeVariant::Light => LIGHT,
        ThemeVariant::Dark => DARK,
        ThemeVariant::Gray => GRAY,
    }
}

#[must_use]
pub fn best_text_on_accent(accent: Srgb) -> (Srgb, f32) {
    let contrast_light = contrast_ratio(accent, ON_ACCENT_LIGHT);
    let contrast_dark = contrast_ratio(accent, ON_ACCENT_DARK);
    if contrast_light >= contrast_dark {
        (ON_ACCENT_LIGHT, contrast_light)
    } else {
        (ON_ACCENT_DARK, contrast_dark)
    }
}

fn tint_surface(
    base: Srgb,
    accent_lch: Oklch,
    tint_percent: u8,
    max_chroma: f32,
    lightness_nudge: f32,
) -> Srgb {
    if tint_percent == 0 || accent_lch.chroma < 0.01 {
        return base;
    }
    let factor = f32::from(tint_percent.min(100)) / 100.0;
    let base_lch = base.to_oklch();
    let adjusted_l = (base_lch.lightness + lightness_nudge * factor).clamp(0.05, 0.985);
    let chroma = (base_lch.chroma + max_chroma * factor).min(accent_lch.chroma.min(0.045));
    Oklch::new(adjusted_l, chroma, accent_lch.hue_deg).to_srgb_gamut_mapped()
}

fn shift_surface_lightness(base: Srgb, delta_l: f32) -> Srgb {
    let lch = base.to_oklch();
    Oklch::new(
        (lch.lightness + delta_l).clamp(0.05, 0.985),
        lch.chroma,
        lch.hue_deg,
    )
    .to_srgb_gamut_mapped()
}

fn derive_accent_states(accent: Srgb, accent_text: Srgb) -> (Srgb, Srgb) {
    let lch = accent.to_oklch();
    let prefer_darken = accent_text == ON_ACCENT_LIGHT;

    let darken = || {
        (
            Oklch::new(
                (lch.lightness - ACCENT_HOVER_DL).clamp(0.0, 1.0),
                lch.chroma,
                lch.hue_deg,
            )
            .to_srgb_gamut_mapped(),
            Oklch::new(
                (lch.lightness - ACCENT_PRESSED_DL).clamp(0.0, 1.0),
                lch.chroma,
                lch.hue_deg,
            )
            .to_srgb_gamut_mapped(),
        )
    };
    let lighten = || {
        let hover_l = if lch.lightness < 0.18 {
            (lch.lightness + ACCENT_HOVER_DL).max(0.22)
        } else {
            (lch.lightness + ACCENT_HOVER_DL).min(1.0)
        };
        let pressed_l = if lch.lightness < 0.18 {
            (hover_l + ACCENT_HOVER_DL).max(0.28)
        } else {
            (lch.lightness + ACCENT_PRESSED_DL).min(1.0)
        };
        (
            Oklch::new(hover_l, lch.chroma, lch.hue_deg).to_srgb_gamut_mapped(),
            Oklch::new(pressed_l, lch.chroma, lch.hue_deg).to_srgb_gamut_mapped(),
        )
    };

    if prefer_darken {
        if lch.lightness >= 0.18 {
            darken()
        } else {
            lighten()
        }
    } else if lch.lightness <= 0.88 {
        lighten()
    } else {
        darken()
    }
}

fn accent_states_meet_wcag(
    accent: Srgb,
    hover: Srgb,
    pressed: Srgb,
    accent_text: Srgb,
    surfaces: &[Srgb],
) -> bool {
    if hover.to_rgb8() == accent.to_rgb8() || pressed.to_rgb8() == hover.to_rgb8() {
        return false;
    }
    for state in [accent, hover, pressed] {
        if contrast_ratio(state, accent_text) < WCAG_AA_NORMAL {
            return false;
        }
        if surfaces
            .iter()
            .any(|surf| contrast_ratio(state, *surf) < WCAG_UI_COMPONENT)
        {
            return false;
        }
    }
    true
}

fn adjust_accent_fill(
    user_accent: Srgb,
    surfaces: &[Srgb],
    variant: ThemeVariant,
) -> (Srgb, Srgb, Srgb, Srgb) {
    let (direct_text, _) = best_text_on_accent(user_accent);
    let (direct_hover, direct_pressed) = derive_accent_states(user_accent, direct_text);
    if accent_states_meet_wcag(
        user_accent,
        direct_hover,
        direct_pressed,
        direct_text,
        surfaces,
    ) {
        return (user_accent, direct_hover, direct_pressed, direct_text);
    }

    let source = user_accent.to_oklch();
    let mut best_match: Option<(f32, Srgb, Srgb, Srgb, Srgb)> = None;

    for step in 0..=LIGHTNESS_SEARCH_STEPS {
        let cand_l = f32::from(step) / f32::from(LIGHTNESS_SEARCH_STEPS);
        let candidate = Oklch::new(cand_l, source.chroma, source.hue_deg).to_srgb_gamut_mapped();
        let (text_color, _) = best_text_on_accent(candidate);
        let (hover, pressed) = derive_accent_states(candidate, text_color);
        if !accent_states_meet_wcag(candidate, hover, pressed, text_color, surfaces) {
            continue;
        }

        let distance = (cand_l - source.lightness).abs();
        let bias = if variant.is_light() {
            cand_l * 1e-4
        } else {
            (1.0 - cand_l) * 1e-4
        };
        let score = distance + bias;
        if best_match.is_none_or(|(best_score, _, _, _, _)| score < best_score) {
            best_match = Some((score, candidate, hover, pressed, text_color));
        }
    }

    if let Some((_, fill, hover, pressed, text)) = best_match {
        (fill, hover, pressed, text)
    } else if variant.is_light() {
        let (hover, pressed) = derive_accent_states(ON_ACCENT_DARK, ON_ACCENT_LIGHT);
        (ON_ACCENT_DARK, hover, pressed, ON_ACCENT_LIGHT)
    } else {
        let (hover, pressed) = derive_accent_states(ON_ACCENT_LIGHT, ON_ACCENT_DARK);
        (ON_ACCENT_LIGHT, hover, pressed, ON_ACCENT_DARK)
    }
}

fn adjust_accent_fg(user_accent: Srgb, surfaces: &[Srgb], variant: ThemeVariant) -> Srgb {
    if surfaces
        .iter()
        .all(|surf| contrast_ratio(user_accent, *surf) >= WCAG_AA_NORMAL)
    {
        return user_accent;
    }

    let source = user_accent.to_oklch();
    let mut best_match: Option<(f32, Srgb)> = None;

    for step in 0..=LIGHTNESS_SEARCH_STEPS {
        let cand_l = f32::from(step) / f32::from(LIGHTNESS_SEARCH_STEPS);
        let candidate = Oklch::new(cand_l, source.chroma, source.hue_deg).to_srgb_gamut_mapped();
        let all_pass = surfaces
            .iter()
            .all(|surf| contrast_ratio(candidate, *surf) >= WCAG_AA_NORMAL);
        if !all_pass {
            continue;
        }

        let distance = (cand_l - source.lightness).abs();
        let bias = if variant.is_light() {
            cand_l * 1e-4
        } else {
            (1.0 - cand_l) * 1e-4
        };
        let score = distance + bias;
        if best_match.is_none_or(|(best_score, _)| score < best_score) {
            best_match = Some((score, candidate));
        }
    }

    best_match.map_or(
        if variant.is_light() {
            ON_ACCENT_DARK
        } else {
            ON_ACCENT_LIGHT
        },
        |(_, color)| color,
    )
}

impl ThemePalette {
    #[must_use]
    pub fn build(variant: ThemeVariant, user_accent: Srgb, tint_percent: u8) -> Self {
        let raw = raw_palette(variant);
        let accent_lch = user_accent.to_oklch();
        let clamped_tint = tint_percent.min(100);

        let (canvas, surface, surface_raised, surface_sunken) = if variant.is_light() {
            (
                tint_surface(raw.canvas, accent_lch, clamped_tint, 0.022, -0.008),
                tint_surface(raw.surface, accent_lch, clamped_tint, 0.012, -0.014),
                tint_surface(raw.surface_raised, accent_lch, clamped_tint, 0.015, -0.010),
                tint_surface(raw.surface_sunken, accent_lch, clamped_tint, 0.024, -0.006),
            )
        } else {
            (
                tint_surface(raw.canvas, accent_lch, clamped_tint, 0.024, 0.0),
                tint_surface(raw.surface, accent_lch, clamped_tint, 0.020, 0.0),
                tint_surface(raw.surface_raised, accent_lch, clamped_tint, 0.022, 0.0),
                tint_surface(raw.surface_sunken, accent_lch, clamped_tint, 0.020, 0.0),
            )
        };

        let border = tint_surface(raw.border, accent_lch, clamped_tint, 0.018, 0.0);
        let border_strong = tint_surface(raw.border_strong, accent_lch, clamped_tint, 0.020, 0.0);
        let overlay_surface =
            tint_surface(raw.overlay_surface, accent_lch, clamped_tint, 0.022, 0.0);
        let overlay_border = tint_surface(raw.overlay_border, accent_lch, clamped_tint, 0.020, 0.0);

        let (surface_hover, surface_pressed) = if variant.is_light() {
            (
                shift_surface_lightness(surface, -NEUTRAL_HOVER_DL),
                shift_surface_lightness(surface, -NEUTRAL_PRESSED_DL),
            )
        } else {
            (
                shift_surface_lightness(surface, NEUTRAL_HOVER_DL),
                shift_surface_lightness(surface, NEUTRAL_PRESSED_DL),
            )
        };

        let (accent, accent_hover, accent_pressed, accent_text) =
            adjust_accent_fill(user_accent, &[surface, surface_sunken], variant);

        let all_surfaces = [
            canvas,
            surface,
            surface_raised,
            surface_sunken,
            surface_hover,
            surface_pressed,
        ];
        let accent_fg = adjust_accent_fg(user_accent, &all_surfaces, variant);
        let overlay_info = adjust_accent_fg(user_accent, &[overlay_surface], ThemeVariant::Dark);

        let (scrim_alpha, toast_shadow_alpha, dialog_shadow_alpha) = if variant.is_light() {
            (0.36, 0.24, 0.30)
        } else {
            (0.52, 0.34, 0.46)
        };

        Self {
            variant,
            canvas,
            surface,
            surface_raised,
            surface_sunken,
            surface_hover,
            surface_pressed,
            border,
            border_strong,
            text_primary: raw.text_primary,
            text_secondary: raw.text_secondary,
            text_muted: raw.text_muted,
            accent,
            accent_hover,
            accent_pressed,
            accent_text,
            accent_fg,
            danger: raw.danger,
            warning: raw.warning,
            success: raw.success,
            overlay_surface,
            overlay_border,
            overlay_text: raw.overlay_text,
            overlay_text_muted: raw.overlay_text_muted,
            overlay_info,
            overlay_success: DARK.success,
            overlay_warning: DARK.warning,
            overlay_danger: DARK.danger,
            shadow_color: Srgb::BLACK,
            scrim_alpha,
            toast_shadow_alpha,
            dialog_shadow_alpha,
        }
    }

    #[must_use]
    pub fn from_hex(variant: ThemeVariant, accent_hex: Option<&str>, tint_percent: u8) -> Self {
        let accent = accent_hex
            .and_then(Srgb::from_hex)
            .unwrap_or(DEFAULT_ACCENT);
        Self::build(variant, accent, tint_percent)
    }

    #[must_use]
    pub fn to_iced_palette(self) -> iced::theme::Palette {
        iced::theme::Palette {
            background: self.canvas.to_iced(),
            text: self.text_primary.to_iced(),
            primary: self.accent.to_iced(),
            success: self.success.to_iced(),
            warning: self.warning.to_iced(),
            danger: self.danger.to_iced(),
        }
    }

    #[must_use]
    pub fn iced_color(color: Srgb) -> Color {
        color.to_iced()
    }
}

#[cfg(test)]
mod tests {
    use crate::oklch::{Srgb, WCAG_AA_NORMAL, WCAG_UI_COMPONENT, contrast_ratio};

    use super::{ACCENT_PRESETS, DEFAULT_ACCENT, ThemePalette, ThemeVariant};

    const ALL_VARIANTS: [ThemeVariant; 3] =
        [ThemeVariant::Light, ThemeVariant::Dark, ThemeVariant::Gray];

    fn assert_surface_text_wcag(palette: &ThemePalette, label: &str) {
        let surfaces = [
            ("canvas", palette.canvas),
            ("surface", palette.surface),
            ("surface_raised", palette.surface_raised),
            ("surface_sunken", palette.surface_sunken),
            ("surface_hover", palette.surface_hover),
            ("surface_pressed", palette.surface_pressed),
        ];

        for (surf_name, surf_color) in surfaces {
            for (text_name, text_color) in [
                ("text_primary", palette.text_primary),
                ("text_secondary", palette.text_secondary),
                ("text_muted", palette.text_muted),
                ("accent_fg", palette.accent_fg),
                ("danger", palette.danger),
                ("warning", palette.warning),
                ("success", palette.success),
            ] {
                let ratio = contrast_ratio(text_color, surf_color);
                assert!(
                    ratio >= WCAG_AA_NORMAL,
                    "{label}: {text_name} on {surf_name} has contrast {ratio:.2} (< {WCAG_AA_NORMAL})"
                );
            }
        }

        for (item_name, item_color) in [
            ("overlay_text", palette.overlay_text),
            ("overlay_text_muted", palette.overlay_text_muted),
            ("overlay_info", palette.overlay_info),
            ("overlay_success", palette.overlay_success),
            ("overlay_warning", palette.overlay_warning),
            ("overlay_danger", palette.overlay_danger),
        ] {
            let ratio = contrast_ratio(item_color, palette.overlay_surface);
            assert!(
                ratio >= WCAG_AA_NORMAL,
                "{label}: {item_name} on overlay_surface has contrast {ratio:.2}"
            );
        }
    }

    fn assert_accent_states_wcag(palette: &ThemePalette, label: &str) {
        for (state_name, state_color) in [
            ("accent", palette.accent),
            ("accent_hover", palette.accent_hover),
            ("accent_pressed", palette.accent_pressed),
        ] {
            let text_ratio = contrast_ratio(state_color, palette.accent_text);
            assert!(
                text_ratio >= WCAG_AA_NORMAL,
                "{label}: {state_name} vs accent_text contrast {text_ratio:.2}"
            );
            for (surf_name, surf_color) in [
                ("surface", palette.surface),
                ("surface_sunken", palette.surface_sunken),
            ] {
                let surf_ratio = contrast_ratio(state_color, surf_color);
                assert!(
                    surf_ratio >= WCAG_UI_COMPONENT,
                    "{label}: {state_name} vs {surf_name} contrast {surf_ratio:.2}"
                );
            }
        }
    }

    #[test]
    fn all_base_palettes_and_tinted_surfaces_meet_wcag_aa() {
        for variant in ALL_VARIANTS {
            for preset in ACCENT_PRESETS {
                for tint in [0u8, 50, 100] {
                    let palette = ThemePalette::build(variant, preset.color, tint);
                    let label = format!("{variant:?}/{}/tint={tint}", preset.id);
                    assert_surface_text_wcag(&palette, &label);
                    assert_accent_states_wcag(&palette, &label);
                }
            }
        }
    }

    #[test]
    fn extreme_user_accents_always_auto_adjust_to_wcag_aa() {
        let extreme_colors = [
            ("pure_black", Srgb::from_rgb8(0, 0, 0)),
            ("pure_white", Srgb::from_rgb8(255, 255, 255)),
            ("pure_red", Srgb::from_rgb8(255, 0, 0)),
            ("pure_green", Srgb::from_rgb8(0, 255, 0)),
            ("pure_blue", Srgb::from_rgb8(0, 0, 255)),
            ("pure_yellow", Srgb::from_rgb8(255, 255, 0)),
            ("pure_cyan", Srgb::from_rgb8(0, 255, 255)),
            ("pure_magenta", Srgb::from_rgb8(255, 0, 255)),
            ("mid_gray", Srgb::from_rgb8(128, 128, 128)),
            ("near_white", Srgb::from_rgb8(245, 245, 240)),
            ("near_black", Srgb::from_rgb8(12, 12, 14)),
        ];

        for variant in ALL_VARIANTS {
            for (name, color) in extreme_colors {
                for tint in [0u8, 100] {
                    let palette = ThemePalette::build(variant, color, tint);
                    let label = format!("{variant:?}/{name}/tint={tint}");
                    assert_surface_text_wcag(&palette, &label);
                    assert_accent_states_wcag(&palette, &label);
                }
            }
        }
    }

    #[test]
    fn hover_and_pressed_shift_monotonically_with_opaque_alpha() {
        for variant in ALL_VARIANTS {
            let palette = ThemePalette::build(variant, DEFAULT_ACCENT, 40);
            assert!((palette.accent_hover.to_iced().a - 1.0).abs() < f32::EPSILON);
            assert!((palette.accent_pressed.to_iced().a - 1.0).abs() < f32::EPSILON);
            assert_ne!(palette.accent.to_rgb8(), palette.accent_hover.to_rgb8());
            assert_ne!(
                palette.accent_hover.to_rgb8(),
                palette.accent_pressed.to_rgb8()
            );

            let base_l = palette.accent.to_oklch().lightness;
            let hover_l = palette.accent_hover.to_oklch().lightness;
            let pressed_l = palette.accent_pressed.to_oklch().lightness;
            let step1 = hover_l - base_l;
            let step2 = pressed_l - hover_l;
            assert!(
                step1 * step2 > 0.0,
                "{variant:?}: expected monotonic lightness shift, got {base_l:.3} -> {hover_l:.3} -> {pressed_l:.3}"
            );
        }
    }

    #[test]
    fn tint_modifies_canvas_and_overlay_without_breaking_neutral_zero_tint() {
        for variant in ALL_VARIANTS {
            let plain = ThemePalette::build(variant, DEFAULT_ACCENT, 0);
            let tinted = ThemePalette::build(variant, DEFAULT_ACCENT, 80);

            assert_ne!(plain.canvas.to_rgb8(), tinted.canvas.to_rgb8());
            assert_ne!(
                plain.overlay_surface.to_rgb8(),
                tinted.overlay_surface.to_rgb8()
            );
        }
    }
}