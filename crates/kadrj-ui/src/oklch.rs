//! Color math in `sRGB`, `Oklab`/`OKLCH`, gamut mapping, opaque surface mixing, and `WCAG 2.1` contrast.

use iced::Color;

pub const WCAG_AA_NORMAL: f32 = 4.5;
pub const WCAG_UI_COMPONENT: f32 = 3.0;
const GAMUT_EPSILON: f64 = 1e-5;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Srgb {
    pub red: f32,
    pub green: f32,
    pub blue: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Oklch {
    pub lightness: f32,
    pub chroma: f32,
    pub hue_deg: f32,
}

#[derive(Debug, Clone, Copy)]
struct LinearRgb {
    red: f64,
    green: f64,
    blue: f64,
}

impl LinearRgb {
    fn in_gamut(self) -> bool {
        let range = -GAMUT_EPSILON..=(1.0 + GAMUT_EPSILON);
        range.contains(&self.red) && range.contains(&self.green) && range.contains(&self.blue)
    }
}

fn srgb_channel_to_linear(channel: f64) -> f64 {
    let clamped = channel.clamp(0.0, 1.0);
    if clamped <= 0.04045 {
        clamped / 12.92
    } else {
        ((clamped + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_channel_to_srgb(channel: f64) -> f64 {
    let clamped = channel.clamp(0.0, 1.0);
    if clamped <= 0.003_130_8 {
        12.92 * clamped
    } else {
        1.055 * clamped.powf(1.0 / 2.4) - 0.055
    }
}

fn oklch_to_linear_rgb(lightness: f64, chroma: f64, hue_deg: f64) -> LinearRgb {
    let hue_rad = hue_deg.to_radians();
    let axis_rg = chroma * hue_rad.cos();
    let axis_by = chroma * hue_rad.sin();

    let long_root = lightness + 0.396_337_777_4 * axis_rg + 0.215_803_757_3 * axis_by;
    let med_root = lightness - 0.105_561_345_8 * axis_rg - 0.063_854_172_8 * axis_by;
    let short_root = lightness - 0.089_484_177_5 * axis_rg - 1.291_485_548_0 * axis_by;

    let long_cone = long_root * long_root * long_root;
    let med_cone = med_root * med_root * med_root;
    let short_cone = short_root * short_root * short_root;

    LinearRgb {
        red: 4.076_741_662_1 * long_cone - 3.307_711_591_3 * med_cone
            + 0.230_969_929_2 * short_cone,
        green: -1.268_438_004_6 * long_cone + 2.609_757_401_1 * med_cone
            - 0.341_319_396_5 * short_cone,
        blue: -0.004_196_086_3 * long_cone - 0.703_418_614_7 * med_cone
            + 1.707_614_701_0 * short_cone,
    }
}

impl Srgb {
    pub const BLACK: Self = Self::from_rgb8(0, 0, 0);
    pub const WHITE: Self = Self::from_rgb8(255, 255, 255);

    #[must_use]
    pub const fn new(red: f32, green: f32, blue: f32) -> Self {
        Self { red, green, blue }
    }

    #[must_use]
    pub const fn from_rgb8(red: u8, green: u8, blue: u8) -> Self {
        Self {
            red: red as f32 / 255.0,
            green: green as f32 / 255.0,
            blue: blue as f32 / 255.0,
        }
    }

    #[must_use]
    pub fn from_hex(hex: &str) -> Option<Self> {
        let digits = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
        if digits.len() != 6 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let red = u8::from_str_radix(&digits[0..2], 16).ok()?;
        let green = u8::from_str_radix(&digits[2..4], 16).ok()?;
        let blue = u8::from_str_radix(&digits[4..6], 16).ok()?;
        Some(Self::from_rgb8(red, green, blue))
    }

    #[must_use]
    pub fn to_rgb8(self) -> (u8, u8, u8) {
        let to_u8 = |val: f32| (val.clamp(0.0, 1.0) * 255.0).round() as u8;
        (to_u8(self.red), to_u8(self.green), to_u8(self.blue))
    }

    #[must_use]
    pub fn to_hex(self) -> String {
        let (red, green, blue) = self.to_rgb8();
        format!("#{red:02X}{green:02X}{blue:02X}")
    }

    #[must_use]
    pub fn to_iced(self) -> Color {
        Color::from_rgb(
            self.red.clamp(0.0, 1.0),
            self.green.clamp(0.0, 1.0),
            self.blue.clamp(0.0, 1.0),
        )
    }

    #[must_use]
    pub fn to_iced_alpha(self, alpha: f32) -> Color {
        Color::from_rgba(
            self.red.clamp(0.0, 1.0),
            self.green.clamp(0.0, 1.0),
            self.blue.clamp(0.0, 1.0),
            alpha.clamp(0.0, 1.0),
        )
    }

    #[must_use]
    pub fn to_oklch(self) -> Oklch {
        Oklch::from_srgb(self)
    }

    #[must_use]
    pub fn relative_luminance(self) -> f32 {
        let lin_red = srgb_channel_to_linear(f64::from(self.red));
        let lin_green = srgb_channel_to_linear(f64::from(self.green));
        let lin_blue = srgb_channel_to_linear(f64::from(self.blue));
        (0.2126 * lin_red + 0.7152 * lin_green + 0.0722 * lin_blue) as f32
    }

    #[must_use]
    pub fn mix_toward(self, surface: Self, amount: f32) -> Self {
        let ratio = f64::from(amount.clamp(0.0, 1.0));
        let keep = 1.0 - ratio;

        let mix_red = srgb_channel_to_linear(f64::from(self.red)) * keep
            + srgb_channel_to_linear(f64::from(surface.red)) * ratio;
        let mix_green = srgb_channel_to_linear(f64::from(self.green)) * keep
            + srgb_channel_to_linear(f64::from(surface.green)) * ratio;
        let mix_blue = srgb_channel_to_linear(f64::from(self.blue)) * keep
            + srgb_channel_to_linear(f64::from(surface.blue)) * ratio;

        Self::new(
            linear_channel_to_srgb(mix_red) as f32,
            linear_channel_to_srgb(mix_green) as f32,
            linear_channel_to_srgb(mix_blue) as f32,
        )
    }
}

impl Oklch {
    #[must_use]
    pub const fn new(lightness: f32, chroma: f32, hue_deg: f32) -> Self {
        Self {
            lightness,
            chroma,
            hue_deg,
        }
    }

    #[must_use]
    pub fn from_srgb(color: Srgb) -> Self {
        let lin_red = srgb_channel_to_linear(f64::from(color.red));
        let lin_green = srgb_channel_to_linear(f64::from(color.green));
        let lin_blue = srgb_channel_to_linear(f64::from(color.blue));

        let long_cone =
            0.412_221_470_8 * lin_red + 0.536_332_536_3 * lin_green + 0.051_445_992_9 * lin_blue;
        let med_cone =
            0.211_903_498_2 * lin_red + 0.680_699_545_1 * lin_green + 0.107_396_956_6 * lin_blue;
        let short_cone =
            0.088_302_461_9 * lin_red + 0.281_718_837_6 * lin_green + 0.629_978_700_5 * lin_blue;

        let long_root = long_cone.cbrt();
        let med_root = med_cone.cbrt();
        let short_root = short_cone.cbrt();

        let ok_lightness =
            0.210_454_255_3 * long_root + 0.793_617_785_0 * med_root - 0.004_072_046_8 * short_root;
        let axis_rg =
            1.977_998_495_1 * long_root - 2.428_592_205_0 * med_root + 0.450_593_709_9 * short_root;
        let axis_by =
            0.025_904_037_1 * long_root + 0.782_771_766_2 * med_root - 0.808_675_766_0 * short_root;

        let chroma = axis_rg.hypot(axis_by);
        let hue_deg = if chroma < 1e-6 {
            0.0
        } else {
            axis_by.atan2(axis_rg).to_degrees().rem_euclid(360.0)
        };

        Self {
            lightness: ok_lightness.clamp(0.0, 1.0) as f32,
            chroma: chroma.max(0.0) as f32,
            hue_deg: hue_deg as f32,
        }
    }

    #[must_use]
    pub fn in_gamut(self) -> bool {
        if !(0.0..=1.0).contains(&self.lightness) || self.chroma < 0.0 {
            return false;
        }
        let linear = oklch_to_linear_rgb(
            f64::from(self.lightness),
            f64::from(self.chroma),
            f64::from(self.hue_deg),
        );
        linear.in_gamut()
    }

    #[must_use]
    pub fn to_srgb_gamut_mapped(self) -> Srgb {
        let clamped_l = f64::from(self.lightness).clamp(0.0, 1.0);
        if clamped_l <= GAMUT_EPSILON {
            return Srgb::BLACK;
        }
        if clamped_l >= 1.0 - GAMUT_EPSILON {
            return Srgb::WHITE;
        }

        let target_chroma = f64::from(self.chroma).max(0.0);
        let hue_deg = f64::from(self.hue_deg).rem_euclid(360.0);
        let direct = oklch_to_linear_rgb(clamped_l, target_chroma, hue_deg);
        let mapped = if direct.in_gamut() {
            direct
        } else {
            let mut low_chroma = 0.0f64;
            let mut high_chroma = target_chroma;
            for _ in 0..24 {
                let mid_chroma = f64::midpoint(low_chroma, high_chroma);
                if oklch_to_linear_rgb(clamped_l, mid_chroma, hue_deg).in_gamut() {
                    low_chroma = mid_chroma;
                } else {
                    high_chroma = mid_chroma;
                }
            }
            oklch_to_linear_rgb(clamped_l, low_chroma, hue_deg)
        };

        Srgb::new(
            linear_channel_to_srgb(mapped.red) as f32,
            linear_channel_to_srgb(mapped.green) as f32,
            linear_channel_to_srgb(mapped.blue) as f32,
        )
    }
}

#[must_use]
pub fn contrast_ratio(first: Srgb, second: Srgb) -> f32 {
    let first_lum = first.relative_luminance();
    let second_lum = second.relative_luminance();
    let lighter = first_lum.max(second_lum);
    let darker = first_lum.min(second_lum);
    (lighter + 0.05) / (darker + 0.05)
}

#[cfg(test)]
mod tests {
    use super::{Oklch, Srgb, contrast_ratio};

    #[test]
    fn srgb_oklch_roundtrip_preserves_rgb8_channels() {
        let samples = [
            Srgb::BLACK,
            Srgb::WHITE,
            Srgb::from_rgb8(37, 99, 235),
            Srgb::from_rgb8(220, 38, 38),
            Srgb::from_rgb8(22, 163, 74),
            Srgb::from_rgb8(245, 158, 11),
            Srgb::from_rgb8(139, 92, 246),
            Srgb::from_rgb8(128, 128, 128),
        ];

        for original in samples {
            let oklch = Oklch::from_srgb(original);
            assert!(oklch.in_gamut(), "sample {original:?} should be in gamut");
            let restored = oklch.to_srgb_gamut_mapped();
            let (orig_r, orig_g, orig_b) = original.to_rgb8();
            let (rest_r, rest_g, rest_b) = restored.to_rgb8();
            assert!(orig_r.abs_diff(rest_r) <= 1);
            assert!(orig_g.abs_diff(rest_g) <= 1);
            assert!(orig_b.abs_diff(rest_b) <= 1);
        }
    }

    #[test]
    fn out_of_gamut_oklch_maps_cleanly_inside_srgb_and_preserves_lightness() {
        let hyper_saturated = Oklch::new(0.65, 0.45, 145.0);
        assert!(!hyper_saturated.in_gamut());

        let mapped = hyper_saturated.to_srgb_gamut_mapped();
        assert!((0.0..=1.0).contains(&mapped.red));
        assert!((0.0..=1.0).contains(&mapped.green));
        assert!((0.0..=1.0).contains(&mapped.blue));

        let mapped_oklch = mapped.to_oklch();
        assert!((mapped_oklch.lightness - 0.65).abs() < 0.01);
        assert!(mapped_oklch.in_gamut());
    }

    #[test]
    fn hex_parsing_and_wcag_contrast_match_known_values() {
        let accent = Srgb::from_hex("#2563EB").unwrap();
        assert_eq!(accent.to_hex(), "#2563EB");
        assert!(Srgb::from_hex("#XYZ123").is_none());
        assert!(Srgb::from_hex("#FFF").is_none());

        let max_contrast = contrast_ratio(Srgb::WHITE, Srgb::BLACK);
        assert!((max_contrast - 21.0).abs() < 0.01);
        assert!((contrast_ratio(accent, accent) - 1.0).abs() < 1e-4);
    }

    #[test]
    fn mix_toward_produces_opaque_iced_color() {
        let accent = Srgb::from_hex("#2563EB").unwrap();
        let surface = Srgb::from_hex("#1C1F24").unwrap();
        let hovered = accent.mix_toward(surface, 0.14);

        let iced_color = hovered.to_iced();
        assert!((iced_color.a - 1.0).abs() < f32::EPSILON);
        assert_ne!(hovered.to_rgb8(), accent.to_rgb8());
        assert_ne!(hovered.to_rgb8(), surface.to_rgb8());
    }
}
