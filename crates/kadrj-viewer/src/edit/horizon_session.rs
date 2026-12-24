//! Interactive horizon straightening session (`-45°..+45°`, `0.1°` step, horizon line tool).

use kadrj_resizer::horizon::{
    HORIZON_STEP_DEGREES, clamp_horizon_degrees, inscribed_crop_dimensions,
    rotated_bounding_dimensions,
};

const MIN_LINE_LENGTH_PX: f64 = 2.0;

#[must_use]
pub fn snap_horizon_degrees(degrees: f32) -> f32 {
    let clamped = clamp_horizon_degrees(degrees);
    let snapped = (clamped * 10.0).round() / 10.0;
    if snapped.abs() < 1e-4 { 0.0 } else { snapped }
}

/// Computes the CW correction angle in `-45.0°..=+45.0°` from two points drawn along
/// a tilted horizontal or vertical reference edge in screen coordinates (`+x` right, `+y` down).
#[must_use]
pub fn angle_from_horizon_line(start: (f32, f32), end: (f32, f32)) -> Option<f32> {
    let delta_horiz = f64::from(end.0) - f64::from(start.0);
    let delta_vert = f64::from(end.1) - f64::from(start.1);
    if !delta_horiz.is_finite()
        || !delta_vert.is_finite()
        || delta_horiz.hypot(delta_vert) < MIN_LINE_LENGTH_PX
    {
        return None;
    }

    let raw_deg = if delta_horiz.abs() >= delta_vert.abs() {
        let (dh, dv) = if delta_horiz < 0.0 {
            (-delta_horiz, -delta_vert)
        } else {
            (delta_horiz, delta_vert)
        };
        -dv.atan2(dh).to_degrees()
    } else {
        let (dh, dv) = if delta_vert < 0.0 {
            (-delta_horiz, -delta_vert)
        } else {
            (delta_horiz, delta_vert)
        };
        dh.atan2(dv).to_degrees()
    };

    Some(snap_horizon_degrees(raw_deg as f32))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HorizonSession {
    degrees: f32,
    auto_crop: bool,
}

impl Default for HorizonSession {
    fn default() -> Self {
        Self {
            degrees: 0.0,
            auto_crop: true,
        }
    }
}

impl HorizonSession {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub const fn degrees(&self) -> f32 {
        self.degrees
    }

    #[must_use]
    pub const fn auto_crop(&self) -> bool {
        self.auto_crop
    }

    #[must_use]
    pub fn is_identity(&self) -> bool {
        self.degrees.abs() < 1e-4
    }

    pub fn set_degrees(&mut self, degrees: f32) {
        self.degrees = snap_horizon_degrees(degrees);
    }

    pub fn step(&mut self, steps: i32) {
        let next = self.degrees + (steps as f32) * HORIZON_STEP_DEGREES;
        self.set_degrees(next);
    }

    pub const fn set_auto_crop(&mut self, enabled: bool) {
        self.auto_crop = enabled;
    }

    pub fn apply_line(&mut self, start: (f32, f32), end: (f32, f32)) -> bool {
        let Some(delta) = angle_from_horizon_line(start, end) else {
            return false;
        };
        self.set_degrees(self.degrees + delta);
        true
    }

    pub const fn reset(&mut self) {
        self.degrees = 0.0;
        self.auto_crop = true;
    }

    #[must_use]
    pub fn output_dimensions(&self, frame_size: (u32, u32)) -> (u32, u32) {
        if self.auto_crop {
            inscribed_crop_dimensions(frame_size.0, frame_size.1, self.degrees)
        } else {
            rotated_bounding_dimensions(frame_size.0, frame_size.1, self.degrees)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{HorizonSession, angle_from_horizon_line};

    #[test]
    fn horizon_line_levels_horizontal_and_vertical_edges_regardless_of_direction() {
        assert_eq!(
            angle_from_horizon_line((0.0, 0.0), (100.0, 10.0)),
            Some(-5.7)
        );
        assert_eq!(
            angle_from_horizon_line((100.0, 10.0), (0.0, 0.0)),
            Some(-5.7)
        );
        assert_eq!(
            angle_from_horizon_line((0.0, 10.0), (100.0, 0.0)),
            Some(5.7)
        );
        assert_eq!(
            angle_from_horizon_line((0.0, 0.0), (10.0, 100.0)),
            Some(5.7)
        );
        assert_eq!(
            angle_from_horizon_line((10.0, 100.0), (0.0, 0.0)),
            Some(5.7)
        );
        assert_eq!(angle_from_horizon_line((5.0, 5.0), (5.5, 5.5)), None);
    }

    #[test]
    fn session_steps_snaps_and_computes_output_bounds() {
        let mut session = HorizonSession::new();
        assert!(session.is_identity());
        session.step(3);
        assert!((session.degrees() - 0.3).abs() < 1e-5);
        session.set_degrees(-0.0);
        assert!(!session.degrees().is_sign_negative());

        assert!(session.apply_line((0.0, 0.0), (100.0, 20.0)));
        let cropped = session.output_dimensions((1000, 600));
        assert!(cropped.0 < 1000 && cropped.1 < 600);

        session.set_auto_crop(false);
        let expanded = session.output_dimensions((1000, 600));
        assert!(expanded.0 > 1000 && expanded.1 > 600);
    }

    #[test]
    fn repeated_horizon_line_accumulates_refinement_angle() {
        let mut session = HorizonSession::new();
        assert!(session.apply_line((0.0, 0.0), (100.0, 10.0)));
        assert!((session.degrees() - (-5.7)).abs() < 1e-5);

        // Small follow-up correction on the already rotated preview refines the angle.
        assert!(session.apply_line((0.0, 2.0), (100.0, 0.0)));
        assert!((session.degrees() - (-4.6)).abs() < 1e-5);
    }
}
