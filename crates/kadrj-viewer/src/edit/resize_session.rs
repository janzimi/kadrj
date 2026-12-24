//! Interactive exact-resize session (`px / mm / %`, aspect lock, presets, and no-upscale).

use super::{DEFAULT_PRINT_DPI, MM_PER_INCH};

pub const MAX_RESIZE_DIM: u32 = 32_768;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ResizeUnits {
    #[default]
    Pixels,
    Millimeters,
    Percent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ResizePresetAxis {
    #[default]
    Width,
    Height,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResizePreset {
    Px800,
    Px1024,
    Px1280,
    Px1600,
    Px1920,
    Px2560,
    Mm100,
    Mm130,
    Mm150,
    Mm180,
    Mm210,
    Mm297,
    Percent75,
    Percent50,
    Percent25,
}

impl ResizePreset {
    pub const PX_PRESETS: &'static [Self] = &[
        Self::Px800,
        Self::Px1024,
        Self::Px1280,
        Self::Px1600,
        Self::Px1920,
        Self::Px2560,
    ];

    pub const MM_PRESETS: &'static [Self] = &[
        Self::Mm100,
        Self::Mm130,
        Self::Mm150,
        Self::Mm180,
        Self::Mm210,
        Self::Mm297,
    ];

    pub const PERCENT_PRESETS: &'static [Self] =
        &[Self::Percent75, Self::Percent50, Self::Percent25];

    pub const BAR_QUICK_PX: &'static [Self] =
        &[Self::Px1024, Self::Px1600, Self::Px1920, Self::Percent50];

    pub const BAR_QUICK_MM: &'static [Self] =
        &[Self::Mm100, Self::Mm150, Self::Mm210, Self::Percent50];

    #[must_use]
    pub const fn px_value(self) -> Option<u32> {
        match self {
            Self::Px800 => Some(800),
            Self::Px1024 => Some(1024),
            Self::Px1280 => Some(1280),
            Self::Px1600 => Some(1600),
            Self::Px1920 => Some(1920),
            Self::Px2560 => Some(2560),
            _ => None,
        }
    }

    #[must_use]
    pub const fn mm_value(self) -> Option<f64> {
        match self {
            Self::Mm100 => Some(100.0),
            Self::Mm130 => Some(130.0),
            Self::Mm150 => Some(150.0),
            Self::Mm180 => Some(180.0),
            Self::Mm210 => Some(210.0),
            Self::Mm297 => Some(297.0),
            _ => None,
        }
    }

    #[must_use]
    pub const fn percent_value(self) -> Option<f64> {
        match self {
            Self::Percent75 => Some(75.0),
            Self::Percent50 => Some(50.0),
            Self::Percent25 => Some(25.0),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResizeSession {
    source_size: (u32, u32),
    target_px: (u32, u32),
    units: ResizeUnits,
    preset_axis: ResizePresetAxis,
    lock_aspect: bool,
    no_upscale: bool,
    dpi: f64,
}

fn proportional_other(primary: u32, src_primary: u32, src_other: u32) -> u32 {
    let scaled = f64::from(primary) * f64::from(src_other.max(1)) / f64::from(src_primary.max(1));
    (scaled.round() as u32).clamp(1, MAX_RESIZE_DIM)
}

impl ResizeSession {
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        let safe = (
            width.clamp(1, MAX_RESIZE_DIM),
            height.clamp(1, MAX_RESIZE_DIM),
        );
        Self {
            source_size: safe,
            target_px: safe,
            units: ResizeUnits::Pixels,
            preset_axis: ResizePresetAxis::Width,
            lock_aspect: true,
            no_upscale: true,
            dpi: DEFAULT_PRINT_DPI,
        }
    }

    #[must_use]
    pub const fn source_size(&self) -> (u32, u32) {
        self.source_size
    }

    #[must_use]
    pub const fn units(&self) -> ResizeUnits {
        self.units
    }

    #[must_use]
    pub const fn preset_axis(&self) -> ResizePresetAxis {
        self.preset_axis
    }

    pub const fn set_preset_axis(&mut self, axis: ResizePresetAxis) {
        self.preset_axis = axis;
    }

    #[must_use]
    pub const fn lock_aspect(&self) -> bool {
        self.lock_aspect
    }

    #[must_use]
    pub const fn no_upscale(&self) -> bool {
        self.no_upscale
    }

    pub const fn set_units(&mut self, units: ResizeUnits) {
        self.units = units;
    }

    pub fn set_lock_aspect(&mut self, locked: bool) {
        self.lock_aspect = locked;
        if locked {
            self.target_px.1 =
                proportional_other(self.target_px.0, self.source_size.0, self.source_size.1);
        }
    }

    pub const fn set_no_upscale(&mut self, enabled: bool) {
        self.no_upscale = enabled;
    }

    pub fn set_width_px(&mut self, width: u32) {
        let clamped_w = width.clamp(1, MAX_RESIZE_DIM);
        self.target_px.0 = clamped_w;
        if self.lock_aspect {
            self.target_px.1 =
                proportional_other(clamped_w, self.source_size.0, self.source_size.1);
        }
    }

    pub fn set_height_px(&mut self, height: u32) {
        let clamped_h = height.clamp(1, MAX_RESIZE_DIM);
        self.target_px.1 = clamped_h;
        if self.lock_aspect {
            self.target_px.0 =
                proportional_other(clamped_h, self.source_size.1, self.source_size.0);
        }
    }

    pub fn set_width_mm(&mut self, mm: f64) {
        if mm.is_finite() && mm > 0.0 {
            let px = (mm * self.dpi / MM_PER_INCH).round().max(1.0) as u32;
            self.set_width_px(px);
        }
    }

    pub fn set_height_mm(&mut self, mm: f64) {
        if mm.is_finite() && mm > 0.0 {
            let px = (mm * self.dpi / MM_PER_INCH).round().max(1.0) as u32;
            self.set_height_px(px);
        }
    }

    pub fn set_width_percent(&mut self, pct: f64) {
        if pct.is_finite() && pct > 0.0 {
            let px = (f64::from(self.source_size.0) * pct / 100.0)
                .round()
                .max(1.0) as u32;
            self.set_width_px(px);
        }
    }

    pub fn set_height_percent(&mut self, pct: f64) {
        if pct.is_finite() && pct > 0.0 {
            let px = (f64::from(self.source_size.1) * pct / 100.0)
                .round()
                .max(1.0) as u32;
            self.set_height_px(px);
        }
    }

    #[must_use]
    pub fn is_preset_available(&self, preset: ResizePreset) -> bool {
        if !self.no_upscale {
            return true;
        }
        let source_side = match self.preset_axis {
            ResizePresetAxis::Width => self.source_size.0,
            ResizePresetAxis::Height => self.source_size.1,
        };
        if let Some(px) = preset.px_value() {
            return px <= source_side;
        }
        if let Some(mm) = preset.mm_value() {
            let target_px = (mm * self.dpi / MM_PER_INCH).round().max(1.0) as u32;
            return target_px <= source_side;
        }
        true
    }

    pub fn apply_preset(&mut self, preset: ResizePreset) {
        self.lock_aspect = true;
        if let Some(px) = preset.px_value() {
            match self.preset_axis {
                ResizePresetAxis::Width => self.set_width_px(px),
                ResizePresetAxis::Height => self.set_height_px(px),
            }
        } else if let Some(mm) = preset.mm_value() {
            match self.preset_axis {
                ResizePresetAxis::Width => self.set_width_mm(mm),
                ResizePresetAxis::Height => self.set_height_mm(mm),
            }
        } else if let Some(pct) = preset.percent_value() {
            self.set_width_percent(pct);
        }
    }

    #[must_use]
    pub fn effective_dimensions(&self) -> (u32, u32) {
        let (raw_w, raw_h) = self.target_px;
        if !self.no_upscale {
            return (raw_w, raw_h);
        }
        if self.lock_aspect {
            if raw_w <= self.source_size.0 && raw_h <= self.source_size.1 {
                return (raw_w, raw_h);
            }
            return self.source_size;
        }
        (raw_w.min(self.source_size.0), raw_h.min(self.source_size.1))
    }

    #[must_use]
    pub fn display_values(&self) -> (f64, f64) {
        let (eff_w, eff_h) = self.effective_dimensions();
        match self.units {
            ResizeUnits::Pixels => (f64::from(eff_w), f64::from(eff_h)),
            ResizeUnits::Millimeters => (
                f64::from(eff_w) * MM_PER_INCH / self.dpi,
                f64::from(eff_h) * MM_PER_INCH / self.dpi,
            ),
            ResizeUnits::Percent => (
                f64::from(eff_w) * 100.0 / f64::from(self.source_size.0),
                f64::from(eff_h) * 100.0 / f64::from(self.source_size.1),
            ),
        }
    }

    #[must_use]
    pub fn is_unchanged(&self) -> bool {
        self.effective_dimensions() == self.source_size
    }

    pub const fn reset(&mut self) {
        self.target_px = self.source_size;
        self.lock_aspect = true;
    }
}

#[cfg(test)]
mod tests {
    use super::{ResizePreset, ResizePresetAxis, ResizeSession, ResizeUnits};

    #[test]
    fn presets_respect_aspect_lock_and_no_upscale_toggle() {
        let mut small = ResizeSession::new(800, 600);
        assert!(small.is_preset_available(ResizePreset::Px800));
        assert!(!small.is_preset_available(ResizePreset::Px1920));
        assert!(!small.is_preset_available(ResizePreset::Mm100));
        assert!(small.is_preset_available(ResizePreset::Percent50));

        small.apply_preset(ResizePreset::Px1920);
        assert_eq!(small.effective_dimensions(), (800, 600));
        assert!(small.is_unchanged());

        small.set_no_upscale(false);
        assert!(small.is_preset_available(ResizePreset::Px1920));
        assert_eq!(small.effective_dimensions(), (1920, 1440));
        assert!(!small.is_unchanged());

        small.apply_preset(ResizePreset::Px2560);
        assert_eq!(small.effective_dimensions(), (2560, 1920));

        small.apply_preset(ResizePreset::Px1280);
        assert_eq!(small.effective_dimensions(), (1280, 960));

        small.apply_preset(ResizePreset::Percent75);
        assert_eq!(small.effective_dimensions(), (600, 450));
        small.apply_preset(ResizePreset::Percent50);
        assert_eq!(small.effective_dimensions(), (400, 300));
        small.apply_preset(ResizePreset::Percent25);
        assert_eq!(small.effective_dimensions(), (200, 150));
    }

    #[test]
    fn height_axis_and_mm_presets_scale_proportionally_and_gate_availability() {
        let mut session = ResizeSession::new(3000, 1500);
        session.set_preset_axis(ResizePresetAxis::Height);
        assert!(session.is_preset_available(ResizePreset::Px1280));
        assert!(!session.is_preset_available(ResizePreset::Px1600));
        assert!(session.is_preset_available(ResizePreset::Mm100));
        assert!(!session.is_preset_available(ResizePreset::Mm150));

        session.apply_preset(ResizePreset::Px1024);
        assert_eq!(session.effective_dimensions(), (2048, 1024));

        session.apply_preset(ResizePreset::Mm100);
        assert_eq!(session.effective_dimensions(), (2362, 1181));
    }

    #[test]
    fn units_and_unlocked_aspect_compute_exact_dimensions() {
        let mut session = ResizeSession::new(2000, 1000);
        session.set_units(ResizeUnits::Millimeters);
        session.set_width_mm(25.4);
        assert_eq!(session.effective_dimensions(), (300, 150));
        let (mm_w, mm_h) = session.display_values();
        assert!((mm_w - 25.4).abs() < 0.05 && (mm_h - 12.7).abs() < 0.05);

        session.set_lock_aspect(false);
        session.set_units(ResizeUnits::Percent);
        session.set_height_percent(40.0);
        assert_eq!(session.effective_dimensions(), (300, 400));
    }
}
