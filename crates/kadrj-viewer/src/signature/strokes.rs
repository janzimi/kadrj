//! Reusable normalized freehand stroke buffer for signature drawing and canvas annotations.

pub const DEFAULT_STROKE_MIN_DIST: f32 = 0.004;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct StrokeBuffer {
    strokes: Vec<Vec<(f32, f32)>>,
}

impl StrokeBuffer {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            strokes: Vec::new(),
        }
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.strokes.is_empty()
    }

    #[must_use]
    pub const fn len(&self) -> usize {
        self.strokes.len()
    }

    #[must_use]
    pub fn as_slice(&self) -> &[Vec<(f32, f32)>] {
        &self.strokes
    }

    pub fn start_stroke(&mut self, norm_x: f32, norm_y: f32) {
        self.strokes
            .push(vec![(norm_x.clamp(0.0, 1.0), norm_y.clamp(0.0, 1.0))]);
    }

    pub fn push_point(&mut self, norm_x: f32, norm_y: f32, min_dist: f32) -> bool {
        let Some(stroke) = self.strokes.last_mut() else {
            return false;
        };
        let clamped_x = norm_x.clamp(0.0, 1.0);
        let clamped_y = norm_y.clamp(0.0, 1.0);
        let far_enough = stroke.last().is_none_or(|&(last_x, last_y)| {
            (clamped_x - last_x).hypot(clamped_y - last_y) >= min_dist
        });
        if far_enough {
            stroke.push((clamped_x, clamped_y));
            true
        } else {
            false
        }
    }

    pub fn undo(&mut self) -> bool {
        self.strokes.pop().is_some()
    }

    pub fn clear(&mut self) {
        self.strokes.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_STROKE_MIN_DIST, StrokeBuffer};

    #[test]
    fn stroke_buffer_filters_close_points_clamps_and_undoes() {
        let mut buf = StrokeBuffer::new();
        assert_eq!(buf.len(), 0);
        assert!(!buf.push_point(0.5, 0.5, DEFAULT_STROKE_MIN_DIST));

        buf.start_stroke(-0.2, 1.4);
        assert_eq!(buf.len(), 1);
        let first_pt = buf.as_slice()[0][0];
        assert!(first_pt.0.abs() < 1e-6);
        assert!((first_pt.1 - 1.0).abs() < 1e-6);

        assert!(!buf.push_point(0.001, 0.999, DEFAULT_STROKE_MIN_DIST));
        assert!(buf.push_point(0.25, 0.75, DEFAULT_STROKE_MIN_DIST));
        assert_eq!(buf.as_slice()[0].len(), 2);

        buf.start_stroke(0.5, 0.5);
        assert_eq!(buf.len(), 2);
        assert!(buf.undo());
        assert_eq!(buf.len(), 1);
        buf.clear();
        assert_eq!(buf.len(), 0);
        assert!(!buf.undo());
    }
}
