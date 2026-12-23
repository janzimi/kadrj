//! Viewport geometry, `ReservedSpace`, fit/width/manual zoom, cursor-anchored zooming,
//! pan clamping, and optional `AutoFit` window sizing.

pub const MIN_ZOOM_SCALE: f64 = 0.05;
pub const MAX_ZOOM_SCALE: f64 = 16.0;
pub const DEFAULT_ZOOM_STEP: f64 = 1.2;
const SCALE_EPSILON: f64 = 1e-6;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ReservedSpace {
    pub top: f64,
    pub bottom: f64,
    pub left: f64,
    pub right: f64,
}

impl ReservedSpace {
    #[must_use]
    pub const fn new(top: f64, bottom: f64, left: f64, right: f64) -> Self {
        Self {
            top,
            bottom,
            left,
            right,
        }
    }

    #[must_use]
    pub fn horizontal(self) -> f64 {
        self.left.max(0.0) + self.right.max(0.0)
    }

    #[must_use]
    pub fn vertical(self) -> f64 {
        self.top.max(0.0) + self.bottom.max(0.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewportSize {
    pub width: f64,
    pub height: f64,
}

impl ViewportSize {
    #[must_use]
    pub const fn new(width: f64, height: f64) -> Self {
        Self { width, height }
    }

    #[must_use]
    pub fn available(self, reserved: ReservedSpace) -> Self {
        Self {
            width: (self.width - reserved.horizontal()).max(1.0),
            height: (self.height - reserved.vertical()).max(1.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ZoomMode {
    #[default]
    FitWindow,
    FitWidth,
    Manual,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FitResult {
    pub scale: f64,
    pub display_width: f64,
    pub display_height: f64,
    pub pan_x: f64,
    pub pan_y: f64,
    pub can_pan: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImageFitter {
    content_width: f64,
    content_height: f64,
    mode: ZoomMode,
    manual_scale: f64,
    pan_x: f64,
    pan_y: f64,
    allow_upscale_on_fit: bool,
}

impl Default for ImageFitter {
    fn default() -> Self {
        Self {
            content_width: 1.0,
            content_height: 1.0,
            mode: ZoomMode::FitWindow,
            manual_scale: 1.0,
            pan_x: 0.0,
            pan_y: 0.0,
            allow_upscale_on_fit: false,
        }
    }
}

fn clamp_scale(scale: f64) -> f64 {
    if !scale.is_finite() || scale <= 0.0 {
        1.0
    } else {
        scale.clamp(MIN_ZOOM_SCALE, MAX_ZOOM_SCALE)
    }
}

impl ImageFitter {
    #[must_use]
    pub fn new(content_width: u32, content_height: u32) -> Self {
        Self {
            content_width: f64::from(content_width.max(1)),
            content_height: f64::from(content_height.max(1)),
            ..Self::default()
        }
    }

    pub fn set_content_size(&mut self, width: u32, height: u32) {
        self.content_width = f64::from(width.max(1));
        self.content_height = f64::from(height.max(1));
        self.mode = ZoomMode::FitWindow;
        self.manual_scale = 1.0;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
    }

    pub const fn set_allow_upscale_on_fit(&mut self, allow: bool) {
        self.allow_upscale_on_fit = allow;
    }

    #[must_use]
    pub const fn allow_upscale_on_fit(&self) -> bool {
        self.allow_upscale_on_fit
    }

    #[must_use]
    pub const fn manual_scale(&self) -> f64 {
        self.manual_scale
    }

    pub fn apply_default_zoom(
        &mut self,
        mode: ZoomMode,
        allow_upscale_on_fit: bool,
        viewport: ViewportSize,
        reserved: ReservedSpace,
    ) {
        self.allow_upscale_on_fit = allow_upscale_on_fit;
        match mode {
            ZoomMode::FitWindow => self.set_fit_window(),
            ZoomMode::FitWidth => self.set_fit_width(),
            ZoomMode::Manual => self.set_actual_size(viewport, reserved),
        }
    }

    pub fn restore_view_raw(&mut self, saved: &Self) {
        self.mode = saved.mode;
        self.manual_scale = clamp_scale(saved.manual_scale);
        self.pan_x = if saved.pan_x.is_finite() {
            saved.pan_x
        } else {
            0.0
        };
        self.pan_y = if saved.pan_y.is_finite() {
            saved.pan_y
        } else {
            0.0
        };
        self.allow_upscale_on_fit = saved.allow_upscale_on_fit;
    }

    pub fn restore_state(
        &mut self,
        mode: ZoomMode,
        manual_scale: f64,
        pan: (f64, f64),
        allow_upscale_on_fit: bool,
        viewport: ViewportSize,
        reserved: ReservedSpace,
    ) {
        self.mode = mode;
        self.manual_scale = clamp_scale(manual_scale);
        self.pan_x = if pan.0.is_finite() { pan.0 } else { 0.0 };
        self.pan_y = if pan.1.is_finite() { pan.1 } else { 0.0 };
        self.allow_upscale_on_fit = allow_upscale_on_fit;
        self.clamp_pan(viewport, reserved);
    }

    #[must_use]
    pub fn autofit_window_size(
        &self,
        reserved: ReservedSpace,
        work_area_logical: (u32, u32),
        min_window_logical: (u32, u32),
    ) -> (u32, u32) {
        compute_autofit_window_size(
            self.content_width.round() as u32,
            self.content_height.round() as u32,
            reserved,
            work_area_logical,
            min_window_logical,
        )
    }

    #[must_use]
    pub const fn mode(&self) -> ZoomMode {
        self.mode
    }

    #[must_use]
    pub const fn pan(&self) -> (f64, f64) {
        (self.pan_x, self.pan_y)
    }

    #[must_use]
    pub fn fit_window_scale(&self, viewport: ViewportSize, reserved: ReservedSpace) -> f64 {
        let avail = viewport.available(reserved);
        let raw = (avail.width / self.content_width).min(avail.height / self.content_height);
        let limited = if self.allow_upscale_on_fit {
            raw
        } else {
            raw.min(1.0)
        };
        clamp_scale(limited)
    }

    #[must_use]
    pub fn fit_width_scale(&self, viewport: ViewportSize, reserved: ReservedSpace) -> f64 {
        let avail = viewport.available(reserved);
        clamp_scale(avail.width / self.content_width)
    }

    #[must_use]
    pub fn effective_scale(&self, viewport: ViewportSize, reserved: ReservedSpace) -> f64 {
        match self.mode {
            ZoomMode::FitWindow => self.fit_window_scale(viewport, reserved),
            ZoomMode::FitWidth => self.fit_width_scale(viewport, reserved),
            ZoomMode::Manual => clamp_scale(self.manual_scale),
        }
    }

    #[must_use]
    pub fn zoom_percent(&self, viewport: ViewportSize, reserved: ReservedSpace) -> u32 {
        let pct = (self.effective_scale(viewport, reserved) * 100.0).round();
        (pct.clamp(1.0, 9999.0)) as u32
    }

    pub const fn set_fit_window(&mut self) {
        self.mode = ZoomMode::FitWindow;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
    }

    pub const fn set_fit_width(&mut self) {
        self.mode = ZoomMode::FitWidth;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
    }

    pub fn set_manual_scale(
        &mut self,
        scale: f64,
        viewport: ViewportSize,
        reserved: ReservedSpace,
    ) {
        self.mode = ZoomMode::Manual;
        self.manual_scale = clamp_scale(scale);
        self.clamp_pan(viewport, reserved);
    }

    pub fn set_actual_size(&mut self, viewport: ViewportSize, reserved: ReservedSpace) {
        self.set_manual_scale(1.0, viewport, reserved);
    }

    /// Zooms by `factor` while keeping the content point under `cursor` stationary.
    /// `cursor` is expressed in viewport coordinates with `(0, 0)` at the top-left of the available area.
    pub fn zoom_at_cursor(
        &mut self,
        factor: f64,
        cursor: (f64, f64),
        viewport: ViewportSize,
        reserved: ReservedSpace,
    ) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let avail = viewport.available(reserved);
        let old_scale = self.effective_scale(viewport, reserved);
        let new_scale = clamp_scale(old_scale * factor);
        if (new_scale - old_scale).abs() < SCALE_EPSILON {
            return;
        }

        let rel_x = cursor.0 - avail.width * 0.5;
        let rel_y = cursor.1 - avail.height * 0.5;
        let ratio = new_scale / old_scale;

        self.pan_x = rel_x - (rel_x - self.pan_x) * ratio;
        self.pan_y = rel_y - (rel_y - self.pan_y) * ratio;
        self.mode = ZoomMode::Manual;
        self.manual_scale = new_scale;
        self.clamp_pan(viewport, reserved);
    }

    pub fn pan_by(
        &mut self,
        delta_x: f64,
        delta_y: f64,
        viewport: ViewportSize,
        reserved: ReservedSpace,
    ) {
        if !delta_x.is_finite() || !delta_y.is_finite() {
            return;
        }
        let avail = viewport.available(reserved);
        let scale = self.effective_scale(viewport, reserved);
        let display_w = self.content_width * scale;
        let display_h = self.content_height * scale;
        if display_w <= avail.width + SCALE_EPSILON && display_h <= avail.height + SCALE_EPSILON {
            self.pan_x = 0.0;
            self.pan_y = 0.0;
            return;
        }
        self.pan_x += delta_x;
        self.pan_y += delta_y;
        self.clamp_pan(viewport, reserved);
    }

    pub fn clamp_pan(&mut self, viewport: ViewportSize, reserved: ReservedSpace) {
        let avail = viewport.available(reserved);
        let scale = self.effective_scale(viewport, reserved);
        let max_pan_x = ((self.content_width * scale - avail.width) * 0.5).max(0.0);
        let max_pan_y = ((self.content_height * scale - avail.height) * 0.5).max(0.0);

        self.pan_x = if max_pan_x <= SCALE_EPSILON {
            0.0
        } else {
            self.pan_x.clamp(-max_pan_x, max_pan_x)
        };
        self.pan_y = if max_pan_y <= SCALE_EPSILON {
            0.0
        } else {
            self.pan_y.clamp(-max_pan_y, max_pan_y)
        };
    }

    #[must_use]
    pub fn compute(&self, viewport: ViewportSize, reserved: ReservedSpace) -> FitResult {
        let avail = viewport.available(reserved);
        let scale = self.effective_scale(viewport, reserved);
        let display_width = self.content_width * scale;
        let display_height = self.content_height * scale;
        let max_pan_x = ((display_width - avail.width) * 0.5).max(0.0);
        let max_pan_y = ((display_height - avail.height) * 0.5).max(0.0);
        let pan_x = if max_pan_x <= SCALE_EPSILON {
            0.0
        } else {
            self.pan_x.clamp(-max_pan_x, max_pan_x)
        };
        let pan_y = if max_pan_y <= SCALE_EPSILON {
            0.0
        } else {
            self.pan_y.clamp(-max_pan_y, max_pan_y)
        };

        FitResult {
            scale,
            display_width,
            display_height,
            pan_x,
            pan_y,
            can_pan: max_pan_x > SCALE_EPSILON || max_pan_y > SCALE_EPSILON,
        }
    }
}

/// Computes target window logical dimensions for optional simple `AutoFit` mode.
#[must_use]
pub fn compute_autofit_window_size(
    content_width: u32,
    content_height: u32,
    reserved: ReservedSpace,
    work_area_logical: (u32, u32),
    min_window_logical: (u32, u32),
) -> (u32, u32) {
    let max_win_w = f64::from(work_area_logical.0.max(min_window_logical.0)).max(1.0);
    let max_win_h = f64::from(work_area_logical.1.max(min_window_logical.1)).max(1.0);
    let max_canvas_w = (max_win_w - reserved.horizontal()).max(1.0);
    let max_canvas_h = (max_win_h - reserved.vertical()).max(1.0);

    let img_w = f64::from(content_width.max(1));
    let img_h = f64::from(content_height.max(1));
    let scale = (max_canvas_w / img_w).min(max_canvas_h / img_h).min(1.0);

    let target_w = (img_w * scale + reserved.horizontal()).round() as u32;
    let target_h = (img_h * scale + reserved.vertical()).round() as u32;

    let clamped_w = target_w.clamp(
        min_window_logical.0,
        work_area_logical.0.max(min_window_logical.0),
    );
    let clamped_h = target_h.clamp(
        min_window_logical.1,
        work_area_logical.1.max(min_window_logical.1),
    );
    (clamped_w, clamped_h)
}

#[cfg(test)]
mod tests {
    use super::{ImageFitter, ReservedSpace, ViewportSize, ZoomMode, compute_autofit_window_size};

    #[test]
    fn fit_window_respects_reserved_space_and_does_not_upscale_small_images() {
        let viewport = ViewportSize::new(1000.0, 680.0);
        let reserved = ReservedSpace::new(36.0, 44.0, 128.0, 0.0);

        let large = ImageFitter::new(3840, 2160);
        let fit = large.compute(viewport, reserved);
        assert!((fit.display_width - 872.0).abs() < 1e-4);
        assert!(fit.display_height <= 600.0 + 1e-4);
        assert!(!fit.can_pan);

        let small = ImageFitter::new(320, 240);
        let small_fit = small.compute(viewport, reserved);
        assert!((small_fit.scale - 1.0).abs() < 1e-6);
        assert_eq!(small.zoom_percent(viewport, reserved), 100);
    }

    #[test]
    fn zoom_at_cursor_keeps_content_point_under_pointer() {
        let viewport = ViewportSize::new(800.0, 600.0);
        let reserved = ReservedSpace::default();
        let mut fitter = ImageFitter::new(1600, 1200);
        fitter.set_manual_scale(1.0, viewport, reserved);

        let cursor = (600.0, 200.0);
        let old_scale = fitter.effective_scale(viewport, reserved);
        let before_horiz = (cursor.0 - 400.0 - fitter.pan().0) / old_scale;
        let before_vert = (cursor.1 - 300.0 - fitter.pan().1) / old_scale;

        fitter.zoom_at_cursor(2.0, cursor, viewport, reserved);
        assert_eq!(fitter.mode(), ZoomMode::Manual);

        let new_scale = fitter.effective_scale(viewport, reserved);
        let after_horiz = (cursor.0 - 400.0 - fitter.pan().0) / new_scale;
        let after_vert = (cursor.1 - 300.0 - fitter.pan().1) / new_scale;

        assert!((before_horiz - after_horiz).abs() < 1e-6);
        assert!((before_vert - after_vert).abs() < 1e-6);
    }

    #[test]
    fn pan_is_blocked_when_image_fits_and_clamped_when_zoomed() {
        let viewport = ViewportSize::new(800.0, 600.0);
        let reserved = ReservedSpace::default();
        let mut fitter = ImageFitter::new(400, 300);

        fitter.pan_by(120.0, -80.0, viewport, reserved);
        assert_eq!(fitter.pan(), (0.0, 0.0));

        fitter.set_manual_scale(3.0, viewport, reserved);
        fitter.pan_by(5000.0, -5000.0, viewport, reserved);
        assert!((fitter.pan().0 - 200.0).abs() < 1e-6);
        assert!((fitter.pan().1 + 150.0).abs() < 1e-6);
    }

    #[test]
    fn autofit_window_size_scales_down_large_media_and_enforces_minimums() {
        let reserved = ReservedSpace::new(36.0, 44.0, 0.0, 0.0);
        let large = compute_autofit_window_size(3840, 2160, reserved, (1920, 1040), (320, 240));
        assert!(large.0 <= 1920);
        assert!(large.1 <= 1040);

        let tiny = compute_autofit_window_size(64, 64, reserved, (1920, 1040), (320, 240));
        assert_eq!(tiny, (320, 240));
    }

    #[test]
    fn fullscreen_upscale_and_restore_view_preserves_windowed_zoom() {
        let windowed = ViewportSize::new(1000.0, 700.0);
        let fullscreen = ViewportSize::new(1920.0, 1080.0);
        let reserved = ReservedSpace::default();

        let mut fitter = ImageFitter::new(400, 300);
        fitter.apply_default_zoom(ZoomMode::FitWindow, false, windowed, reserved);
        assert_eq!(fitter.zoom_percent(windowed, reserved), 100);

        let saved = fitter;
        fitter.apply_default_zoom(ZoomMode::FitWindow, true, fullscreen, reserved);
        assert_eq!(fitter.zoom_percent(fullscreen, reserved), 360);

        fitter.restore_view_raw(&saved);
        fitter.clamp_pan(windowed, reserved);
        assert!(!fitter.allow_upscale_on_fit());
        assert_eq!(fitter.mode(), ZoomMode::FitWindow);
        assert_eq!(fitter.zoom_percent(windowed, reserved), 100);
    }
}
