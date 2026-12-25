//! Interactive crop session state: aspect presets, `px / mm` units, and drag-from-origin math.

use super::OrientedRect;

pub const DEFAULT_PRINT_DPI: f64 = 300.0;
pub const MM_PER_INCH: f64 = 25.4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CropUnits {
    #[default]
    Pixels,
    Millimeters,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CropPreset {
    #[default]
    Free,
    Original,
    Ratio1x1,
    Ratio4x5,
    Ratio4x3,
    Ratio3x4,
    Ratio3x2,
    Ratio2x3,
    Ratio16x9,
    Ratio9x16,
    A4Portrait,
    A4Landscape,
}

impl CropPreset {
    pub const ALL: &'static [Self] = &[
        Self::Free,
        Self::Original,
        Self::Ratio1x1,
        Self::Ratio4x5,
        Self::Ratio4x3,
        Self::Ratio3x4,
        Self::Ratio3x2,
        Self::Ratio2x3,
        Self::Ratio16x9,
        Self::Ratio9x16,
        Self::A4Portrait,
        Self::A4Landscape,
    ];

    #[must_use]
    pub fn aspect_ratio(self, frame_size: (u32, u32)) -> Option<f64> {
        match self {
            Self::Free => None,
            Self::Original => Some(f64::from(frame_size.0.max(1)) / f64::from(frame_size.1.max(1))),
            Self::Ratio1x1 => Some(1.0),
            Self::Ratio4x5 => Some(4.0 / 5.0),
            Self::Ratio4x3 => Some(4.0 / 3.0),
            Self::Ratio3x4 => Some(3.0 / 4.0),
            Self::Ratio3x2 => Some(3.0 / 2.0),
            Self::Ratio2x3 => Some(2.0 / 3.0),
            Self::Ratio16x9 => Some(16.0 / 9.0),
            Self::Ratio9x16 => Some(9.0 / 16.0),
            Self::A4Portrait => Some(210.0 / 297.0),
            Self::A4Landscape => Some(297.0 / 210.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CropHandle {
    Move,
    North,
    South,
    West,
    East,
    NorthWest,
    NorthEast,
    SouthWest,
    SouthEast,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CropSession {
    frame_size: (u32, u32),
    rect: OrientedRect,
    preset: CropPreset,
    units: CropUnits,
    dpi: f64,
    drag_origin: Option<(CropHandle, OrientedRect)>,
}

fn fit_aspect_within(max_span: (u32, u32), ratio: f64) -> (u32, u32) {
    let max_w = f64::from(max_span.0.max(1));
    let max_h = f64::from(max_span.1.max(1));
    if max_w / max_h > ratio {
        let width = (max_h * ratio).round().clamp(1.0, max_w) as u32;
        (width, max_span.1.max(1))
    } else {
        let height = (max_w / ratio).round().clamp(1.0, max_h) as u32;
        (max_span.0.max(1), height)
    }
}

fn clamp_with_aspect(
    desired: (f64, f64),
    max_span: (u32, u32),
    ratio: f64,
    by_width: bool,
) -> (u32, u32) {
    let lim_w = f64::from(max_span.0.max(1));
    let lim_h = f64::from(max_span.1.max(1));
    let (mut width, mut height) = if by_width {
        let w = desired.0.clamp(1.0, lim_w);
        (w, w / ratio)
    } else {
        let h = desired.1.clamp(1.0, lim_h);
        (h * ratio, h)
    };
    if width > lim_w {
        width = lim_w;
        height = width / ratio;
    }
    if height > lim_h {
        height = lim_h;
        width = height * ratio;
    }
    (
        (width.round() as u32).clamp(1, max_span.0.max(1)),
        (height.round() as u32).clamp(1, max_span.1.max(1)),
    )
}

fn drag_free_rect(
    orig: OrientedRect,
    handle: CropHandle,
    delta: (i32, i32),
    frame: (u32, u32),
) -> OrientedRect {
    let mut left = i64::from(orig.x);
    let mut top = i64::from(orig.y);
    let mut right = i64::from(orig.x) + i64::from(orig.width);
    let mut bottom = i64::from(orig.y) + i64::from(orig.height);
    let max_right = i64::from(frame.0);
    let max_bottom = i64::from(frame.1);

    if matches!(
        handle,
        CropHandle::West | CropHandle::NorthWest | CropHandle::SouthWest
    ) {
        left = (left + i64::from(delta.0)).clamp(0, right - 1);
    }
    if matches!(
        handle,
        CropHandle::East | CropHandle::NorthEast | CropHandle::SouthEast
    ) {
        right = (right + i64::from(delta.0)).clamp(left + 1, max_right);
    }
    if matches!(
        handle,
        CropHandle::North | CropHandle::NorthWest | CropHandle::NorthEast
    ) {
        top = (top + i64::from(delta.1)).clamp(0, bottom - 1);
    }
    if matches!(
        handle,
        CropHandle::South | CropHandle::SouthWest | CropHandle::SouthEast
    ) {
        bottom = (bottom + i64::from(delta.1)).clamp(top + 1, max_bottom);
    }
    OrientedRect::new(
        left as u32,
        top as u32,
        (right - left) as u32,
        (bottom - top) as u32,
    )
}

fn drag_aspect_rect(
    orig: OrientedRect,
    handle: CropHandle,
    delta: (i32, i32),
    frame: (u32, u32),
    ratio: f64,
) -> OrientedRect {
    let orig_right = orig.x + orig.width;
    let orig_bottom = orig.y + orig.height;
    let center_horiz = f64::from(orig.x) + f64::from(orig.width) * 0.5;
    let center_vert = f64::from(orig.y) + f64::from(orig.height) * 0.5;

    match handle {
        CropHandle::West | CropHandle::East => {
            let from_left = handle == CropHandle::West;
            let max_w = if from_left {
                orig_right
            } else {
                frame.0 - orig.x
            };
            let raw_w = if from_left {
                f64::from(orig.width) - f64::from(delta.0)
            } else {
                f64::from(orig.width) + f64::from(delta.0)
            };
            let (width, height) = clamp_with_aspect((raw_w, 0.0), (max_w, frame.1), ratio, true);
            let left = if from_left {
                orig_right - width
            } else {
                orig.x
            };
            let top = (center_vert - f64::from(height) * 0.5)
                .round()
                .clamp(0.0, f64::from(frame.1 - height)) as u32;
            OrientedRect::new(left, top, width, height)
        }
        CropHandle::North | CropHandle::South => {
            let from_top = handle == CropHandle::North;
            let max_h = if from_top {
                orig_bottom
            } else {
                frame.1 - orig.y
            };
            let raw_h = if from_top {
                f64::from(orig.height) - f64::from(delta.1)
            } else {
                f64::from(orig.height) + f64::from(delta.1)
            };
            let (width, height) = clamp_with_aspect((0.0, raw_h), (frame.0, max_h), ratio, false);
            let top = if from_top {
                orig_bottom - height
            } else {
                orig.y
            };
            let left = (center_horiz - f64::from(width) * 0.5)
                .round()
                .clamp(0.0, f64::from(frame.0 - width)) as u32;
            OrientedRect::new(left, top, width, height)
        }
        _ => {
            let pin_right = matches!(handle, CropHandle::NorthWest | CropHandle::SouthWest);
            let pin_bottom = matches!(handle, CropHandle::NorthWest | CropHandle::NorthEast);
            let max_w = if pin_right {
                orig_right
            } else {
                frame.0 - orig.x
            };
            let max_h = if pin_bottom {
                orig_bottom
            } else {
                frame.1 - orig.y
            };
            let raw_w = if pin_right {
                f64::from(orig.width) - f64::from(delta.0)
            } else {
                f64::from(orig.width) + f64::from(delta.0)
            };
            let raw_h = if pin_bottom {
                f64::from(orig.height) - f64::from(delta.1)
            } else {
                f64::from(orig.height) + f64::from(delta.1)
            };
            let rel_horiz = ((raw_w / f64::from(orig.width.max(1))) - 1.0).abs();
            let rel_vert = ((raw_h / f64::from(orig.height.max(1))) - 1.0).abs();
            let (width, height) =
                clamp_with_aspect((raw_w, raw_h), (max_w, max_h), ratio, rel_horiz >= rel_vert);
            let left = if pin_right {
                orig_right - width
            } else {
                orig.x
            };
            let top = if pin_bottom {
                orig_bottom - height
            } else {
                orig.y
            };
            OrientedRect::new(left, top, width, height)
        }
    }
}

impl CropSession {
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        let safe = (width.max(1), height.max(1));
        Self {
            frame_size: safe,
            rect: OrientedRect::new(0, 0, safe.0, safe.1),
            preset: CropPreset::Free,
            units: CropUnits::Pixels,
            dpi: DEFAULT_PRINT_DPI,
            drag_origin: None,
        }
    }

    #[must_use]
    pub const fn frame_size(&self) -> (u32, u32) {
        self.frame_size
    }

    #[must_use]
    pub const fn rect(&self) -> OrientedRect {
        self.rect
    }

    #[must_use]
    pub const fn preset(&self) -> CropPreset {
        self.preset
    }

    #[must_use]
    pub const fn units(&self) -> CropUnits {
        self.units
    }

    pub const fn set_units(&mut self, units: CropUnits) {
        self.units = units;
    }

    #[must_use]
    pub const fn is_full_frame(&self) -> bool {
        self.rect.x == 0
            && self.rect.y == 0
            && self.rect.width == self.frame_size.0
            && self.rect.height == self.frame_size.1
    }

    #[must_use]
    pub fn dimensions_mm(&self) -> (f64, f64) {
        (
            f64::from(self.rect.width) * MM_PER_INCH / self.dpi,
            f64::from(self.rect.height) * MM_PER_INCH / self.dpi,
        )
    }

    pub fn set_preset(&mut self, preset: CropPreset) {
        self.preset = preset;
        self.drag_origin = None;
        if let Some(ratio) = preset.aspect_ratio(self.frame_size) {
            let (width, height) = fit_aspect_within(self.frame_size, ratio);
            self.set_dimensions_px(width, height);
        }
    }

    pub fn set_dimensions_px(&mut self, width: u32, height: u32) {
        let clamped_w = width.clamp(1, self.frame_size.0);
        let clamped_h = height.clamp(1, self.frame_size.1);
        let center_horiz = f64::from(self.rect.x) + f64::from(self.rect.width) * 0.5;
        let center_vert = f64::from(self.rect.y) + f64::from(self.rect.height) * 0.5;
        let left = (center_horiz - f64::from(clamped_w) * 0.5)
            .round()
            .clamp(0.0, f64::from(self.frame_size.0 - clamped_w)) as u32;
        let top = (center_vert - f64::from(clamped_h) * 0.5)
            .round()
            .clamp(0.0, f64::from(self.frame_size.1 - clamped_h)) as u32;
        self.rect = OrientedRect::new(left, top, clamped_w, clamped_h);
    }

    pub fn set_dimensions_mm(&mut self, width_mm: f64, height_mm: f64) {
        if !width_mm.is_finite() || !height_mm.is_finite() || width_mm <= 0.0 || height_mm <= 0.0 {
            return;
        }
        let width_px = (width_mm * self.dpi / MM_PER_INCH)
            .round()
            .clamp(1.0, f64::from(self.frame_size.0)) as u32;
        let height_px = (height_mm * self.dpi / MM_PER_INCH)
            .round()
            .clamp(1.0, f64::from(self.frame_size.1)) as u32;
        self.set_dimensions_px(width_px, height_px);
    }

    pub fn set_width_px(&mut self, width: u32) {
        if let Some(ratio) = self.preset.aspect_ratio(self.frame_size) {
            let (clamped_w, clamped_h) =
                clamp_with_aspect((f64::from(width), 0.0), self.frame_size, ratio, true);
            self.set_dimensions_px(clamped_w, clamped_h);
        } else {
            self.set_dimensions_px(width, self.rect.height);
        }
    }

    pub fn set_height_px(&mut self, height: u32) {
        if let Some(ratio) = self.preset.aspect_ratio(self.frame_size) {
            let (clamped_w, clamped_h) =
                clamp_with_aspect((0.0, f64::from(height)), self.frame_size, ratio, false);
            self.set_dimensions_px(clamped_w, clamped_h);
        } else {
            self.set_dimensions_px(self.rect.width, height);
        }
    }

    pub fn set_width_mm(&mut self, width_mm: f64) {
        if width_mm.is_finite() && width_mm > 0.0 {
            let width_px = (width_mm * self.dpi / MM_PER_INCH)
                .round()
                .clamp(1.0, f64::from(self.frame_size.0)) as u32;
            self.set_width_px(width_px);
        }
    }

    pub fn set_height_mm(&mut self, height_mm: f64) {
        if height_mm.is_finite() && height_mm > 0.0 {
            let height_px = (height_mm * self.dpi / MM_PER_INCH)
                .round()
                .clamp(1.0, f64::from(self.frame_size.1)) as u32;
            self.set_height_px(height_px);
        }
    }

    pub const fn begin_drag(&mut self, handle: CropHandle) {
        self.drag_origin = Some((handle, self.rect));
    }

    pub fn update_drag(&mut self, delta: (i32, i32)) {
        let Some((handle, orig)) = self.drag_origin else {
            return;
        };
        if handle == CropHandle::Move {
            let max_left = i64::from(self.frame_size.0 - orig.width);
            let max_top = i64::from(self.frame_size.1 - orig.height);
            let left = (i64::from(orig.x) + i64::from(delta.0)).clamp(0, max_left) as u32;
            let top = (i64::from(orig.y) + i64::from(delta.1)).clamp(0, max_top) as u32;
            self.rect = OrientedRect::new(left, top, orig.width, orig.height);
            return;
        }
        self.rect = match self.preset.aspect_ratio(self.frame_size) {
            Some(ratio) => drag_aspect_rect(orig, handle, delta, self.frame_size, ratio),
            None => drag_free_rect(orig, handle, delta, self.frame_size),
        };
    }

    pub const fn end_drag(&mut self) {
        self.drag_origin = None;
    }

    pub fn resize_frame(&mut self, new_size: (u32, u32)) {
        let safe = (new_size.0.max(1), new_size.1.max(1));
        if safe == self.frame_size {
            return;
        }
        let was_full = self.is_full_frame();
        let old = self.frame_size;
        self.frame_size = safe;
        self.drag_origin = None;

        if was_full {
            if let Some(ratio) = self.preset.aspect_ratio(safe) {
                let (width, height) = fit_aspect_within(safe, ratio);
                self.rect = OrientedRect::new(0, 0, safe.0, safe.1);
                self.set_dimensions_px(width, height);
            } else {
                self.rect = OrientedRect::new(0, 0, safe.0, safe.1);
            }
            return;
        }

        let factor_horiz = f64::from(safe.0) / f64::from(old.0.max(1));
        let factor_vert = f64::from(safe.1) / f64::from(old.1.max(1));
        let raw_w = (f64::from(self.rect.width) * factor_horiz).max(1.0);
        let raw_h = (f64::from(self.rect.height) * factor_vert).max(1.0);
        let (width, height) = if let Some(ratio) = self.preset.aspect_ratio(safe) {
            clamp_with_aspect((raw_w, raw_h), safe, ratio, true)
        } else {
            (
                (raw_w.round() as u32).clamp(1, safe.0),
                (raw_h.round() as u32).clamp(1, safe.1),
            )
        };
        let center_horiz =
            (f64::from(self.rect.x) + f64::from(self.rect.width) * 0.5) * factor_horiz;
        let center_vert =
            (f64::from(self.rect.y) + f64::from(self.rect.height) * 0.5) * factor_vert;
        let left = (center_horiz - f64::from(width) * 0.5)
            .round()
            .clamp(0.0, f64::from(safe.0 - width)) as u32;
        let top = (center_vert - f64::from(height) * 0.5)
            .round()
            .clamp(0.0, f64::from(safe.1 - height)) as u32;
        self.rect = OrientedRect::new(left, top, width, height);
    }

    pub const fn reset(&mut self) {
        self.preset = CropPreset::Free;
        self.drag_origin = None;
        self.rect = OrientedRect::new(0, 0, self.frame_size.0, self.frame_size.1);
    }
}

#[cfg(test)]
mod tests {
    use super::{CropHandle, CropPreset, CropSession, CropUnits, OrientedRect};

    #[test]
    fn presets_and_millimeter_conversions_clamp_within_frame() {
        let mut session = CropSession::new(2000, 1000);
        assert!(session.is_full_frame());

        session.set_preset(CropPreset::Ratio1x1);
        assert_eq!(session.rect(), OrientedRect::new(500, 0, 1000, 1000));

        session.set_preset(CropPreset::Ratio4x5);
        assert_eq!((session.rect().width, session.rect().height), (800, 1000));

        session.set_preset(CropPreset::Ratio3x4);
        assert_eq!((session.rect().width, session.rect().height), (750, 1000));

        session.set_preset(CropPreset::Ratio9x16);
        assert_eq!((session.rect().width, session.rect().height), (563, 1000));

        session.set_preset(CropPreset::A4Portrait);
        let a4 = session.rect();
        let ratio = f64::from(a4.width) / f64::from(a4.height);
        assert!((ratio - (210.0 / 297.0)).abs() < 0.005);

        session.set_units(CropUnits::Millimeters);
        session.set_dimensions_mm(25.4, 50.8);
        assert_eq!((session.rect().width, session.rect().height), (300, 600));
        let (mm_w, mm_h) = session.dimensions_mm();
        assert!((mm_w - 25.4).abs() < 0.05 && (mm_h - 50.8).abs() < 0.05);
    }

    #[test]
    fn drag_from_origin_moves_and_resizes_without_drift() {
        let mut session = CropSession::new(1000, 800);
        session.set_dimensions_px(400, 400);
        session.set_preset(CropPreset::Ratio1x1);
        session.set_dimensions_px(400, 400);
        let start = session.rect();

        session.begin_drag(CropHandle::Move);
        session.update_drag((1000, -1000));
        assert_eq!(session.rect(), OrientedRect::new(600, 0, 400, 400));
        session.update_drag((0, 0));
        assert_eq!(session.rect(), start);
        session.end_drag();

        session.begin_drag(CropHandle::SouthEast);
        session.update_drag((-100, -100));
        assert_eq!(
            session.rect(),
            OrientedRect::new(start.x, start.y, 300, 300)
        );
        session.end_drag();
    }

    #[test]
    fn manual_side_input_preserves_active_preset_aspect_ratio() {
        let mut session = CropSession::new(1600, 1200);
        session.set_preset(CropPreset::Ratio16x9);
        assert_eq!((session.rect().width, session.rect().height), (1600, 900));

        session.set_width_px(800);
        assert_eq!((session.rect().width, session.rect().height), (800, 450));

        session.set_height_px(900);
        assert_eq!((session.rect().width, session.rect().height), (1600, 900));

        session.set_preset(CropPreset::Ratio1x1);
        session.set_width_mm(25.4);
        assert_eq!((session.rect().width, session.rect().height), (300, 300));

        session.set_preset(CropPreset::Free);
        session.set_width_px(500);
        assert_eq!((session.rect().width, session.rect().height), (500, 300));
    }

    #[test]
    fn extreme_frames_and_invalid_mm_inputs_never_break_bounds() {
        let mut tiny = CropSession::new(1, 1);
        tiny.set_preset(CropPreset::Ratio16x9);
        tiny.begin_drag(CropHandle::NorthWest);
        tiny.update_drag((100, 100));
        tiny.end_drag();
        assert_eq!(tiny.rect(), OrientedRect::new(0, 0, 1, 1));

        let mut pano = CropSession::new(10_000, 10);
        pano.set_preset(CropPreset::Ratio1x1);
        assert_eq!((pano.rect().width, pano.rect().height), (10, 10));

        let before = pano.rect();
        pano.set_width_mm(f64::INFINITY);
        pano.set_height_mm(f64::NAN);
        pano.set_dimensions_mm(-5.0, 10.0);
        assert_eq!(pano.rect(), before);
        pano.set_width_mm(1e9);
        assert_eq!((pano.rect().width, pano.rect().height), (10, 10));
    }

    #[test]
    fn resize_frame_preserves_full_frame_or_scaled_crop_within_new_bounds() {
        let mut full = CropSession::new(1000, 800);
        full.resize_frame((800, 640));
        assert!(full.is_full_frame());
        assert_eq!(full.rect(), OrientedRect::new(0, 0, 800, 640));

        let mut square = CropSession::new(1000, 800);
        square.set_preset(CropPreset::Ratio1x1);
        square.set_width_px(400);
        square.resize_frame((500, 400));
        assert_eq!(square.frame_size(), (500, 400));
        assert_eq!((square.rect().width, square.rect().height), (200, 200));
        assert!(square.rect().x + square.rect().width <= 500);
        assert!(square.rect().y + square.rect().height <= 400);
    }
}
