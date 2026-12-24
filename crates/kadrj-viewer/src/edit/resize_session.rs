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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResizePreset {
    Width800,
    Width1024,
    Width1280,
    Width1600,
    Width1920,
    Width2560,
    Percent75,
    Percent50,
    Percent25,
}

impl ResizePreset {
    pub const ALL: &'static [Self] = &[
        Self::Width800,
        Self::Width1024,
        Self::Width1280,
        Self::Width1600,
        Self::Width1920,
        Self::Width2560,
        Self::Percent75,
        Self::Percent50,
        Self::Percent25,
    ];

    pub const WIDTH_PRESETS: &'static [Self] = &[
        Self::Width800,
        Self::Width1024,
        Self::Width1280,
        Self::Width1600,
        Self::Width1920,
        Self::Width2560,
    ];

    pub const PERCENT_PRESETS: &'static [Self] =
        &[Self::Percent75, Self::Percent50, Self::Percent25];

    pub const BAR_QUICK: &'static [Self] = &[
        Self::Width1024,
        Self::Width1600,
        Self::Width1920,
        Self::Percent50,
    ];
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResizeSession {
    source_size: (u32, u32),
    target_px: (u32, u32),
    units: ResizeUnits,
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

    pub fn apply_preset(&mut self, preset: ResizePreset) {
        self.lock_aspect = true;
        match preset {
            ResizePreset::Width800 => self.set_width_px(800),
            ResizePreset::Width1024 => self.set_width_px(1024),
            ResizePreset::Width1280 => self.set_width_px(1280),
            ResizePreset::Width1600 => self.set_width_px(1600),
            ResizePreset::Width1920 => self.set_width_px(1920),
            ResizePreset::Width2560 => self.set_width_px(2560),
            ResizePreset::Percent75 => self.set_width_percent(75.0),
            ResizePreset::Percent50 => self.set_width_percent(50.0),
            ResizePreset::Percent25 => self.set_width_percent(25.0),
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
    use super::{ResizePreset, ResizeSession, ResizeUnits};

    #[test]
    fn presets_respect_aspect_lock_and_no_upscale_toggle() {
        assert_eq!(ResizePreset::ALL.len(), 9);
        let mut small = ResizeSession::new(800, 600);
        small.apply_preset(ResizePreset::Width1920);
        assert_eq!(small.effective_dimensions(), (800, 600));
        assert!(small.is_unchanged());

        small.set_no_upscale(false);
        assert_eq!(small.effective_dimensions(), (1920, 1440));
        assert!(!small.is_unchanged());

        small.apply_preset(ResizePreset::Width2560);
        assert_eq!(small.effective_dimensions(), (2560, 1920));

        small.apply_preset(ResizePreset::Width1280);
        assert_eq!(small.effective_dimensions(), (1280, 960));

        small.apply_preset(ResizePreset::Percent75);
        assert_eq!(small.effective_dimensions(), (600, 450));
        small.apply_preset(ResizePreset::Percent50);
        assert_eq!(small.effective_dimensions(), (400, 300));
        small.apply_preset(ResizePreset::Percent25);
        assert_eq!(small.effective_dimensions(), (200, 150));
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
