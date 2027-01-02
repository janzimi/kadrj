//! Headless annotation model (`Pen`, `Highlighter`, `Eraser`), undo/redo history,
//! `Shift` straight-line snapping, and tiled antialiased RGBA compositing for images.

use crate::decode::RgbaFrame;

pub const DEFAULT_ANNOTATE_COLOR_HEX: &str = "#E11D48";
pub const HIGHLIGHTER_ALPHA: f32 = 0.38;
pub const ANNOTATE_MIN_POINT_DIST: f32 = 0.0025;
const STRAIGHT_SNAP_ANGLE_RAD: f32 = 5.0 * std::f32::consts::PI / 180.0;
const RASTER_BAND_ROWS: u32 = 256;

pub const ANNOTATE_COLOR_PRESETS: &[(&str, [u8; 3])] = &[
    ("#E11D48", [0xE1, 0x1D, 0x48]),
    ("#F59E0B", [0xF5, 0x9E, 0x0B]),
    ("#16A34A", [0x16, 0xA3, 0x4A]),
    ("#2563EB", [0x25, 0x63, 0xEB]),
    ("#111827", [0x11, 0x18, 0x27]),
    ("#FFFFFF", [0xFF, 0xFF, 0xFF]),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnnotateTool {
    #[default]
    Pen,
    Highlighter,
    Eraser,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrokeStyle {
    Pen,
    Highlighter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnnotateThickness {
    Thin,
    #[default]
    Medium,
    Thick,
}

impl AnnotateThickness {
    #[must_use]
    pub const fn stroke_width_ratio(self, style: StrokeStyle) -> f32 {
        match (style, self) {
            (StrokeStyle::Pen, Self::Thin) => 0.0028,
            (StrokeStyle::Pen, Self::Medium) => 0.0052,
            (StrokeStyle::Pen, Self::Thick) => 0.0095,
            (StrokeStyle::Highlighter, Self::Thin) => 0.014,
            (StrokeStyle::Highlighter, Self::Medium) => 0.024,
            (StrokeStyle::Highlighter, Self::Thick) => 0.038,
        }
    }

    #[must_use]
    pub const fn eraser_radius_ratio(self) -> f32 {
        match self {
            Self::Thin => 0.016,
            Self::Medium => 0.026,
            Self::Thick => 0.040,
        }
    }
}

#[must_use]
pub fn normalize_annotate_color(raw: &str) -> (String, [u8; 3]) {
    let clean = raw.trim().trim_start_matches('#');
    if clean.len() == 6
        && clean.bytes().all(|byte| byte.is_ascii_hexdigit())
        && let (Ok(red), Ok(green), Ok(blue)) = (
            u8::from_str_radix(&clean[0..2], 16),
            u8::from_str_radix(&clean[2..4], 16),
            u8::from_str_radix(&clean[4..6], 16),
        )
    {
        return (
            format!("#{}", clean.to_ascii_uppercase()),
            [red, green, blue],
        );
    }
    (
        DEFAULT_ANNOTATE_COLOR_HEX.to_string(),
        ANNOTATE_COLOR_PRESETS[0].1,
    )
}

#[derive(Debug, Clone, PartialEq)]
pub struct AnnotationStroke {
    pub page_index: usize,
    pub style: StrokeStyle,
    pub color_rgb: [u8; 3],
    pub width_ratio: f32,
    pub points: Vec<(f32, f32)>,
}

impl AnnotationStroke {
    #[must_use]
    pub const fn alpha(&self) -> f32 {
        match self.style {
            StrokeStyle::Pen => 1.0,
            StrokeStyle::Highlighter => HIGHLIGHTER_ALPHA,
        }
    }

    #[must_use]
    pub fn hit_test(&self, pt: (f32, f32), radius_norm: f32) -> bool {
        let hit_radius = (radius_norm + self.width_ratio * 0.5).max(0.004);
        let limit_sq = hit_radius * hit_radius;
        if self.points.is_empty() {
            return false;
        }
        if self.points.len() == 1 {
            let p0 = self.points[0];
            let horiz = pt.0 - p0.0;
            let vert = pt.1 - p0.1;
            return horiz * horiz + vert * vert <= limit_sq;
        }
        self.points
            .windows(2)
            .any(|seg| point_to_segment_dist_sq(pt, seg[0], seg[1]) <= limit_sq)
    }
}

fn point_to_segment_dist_sq(pt: (f32, f32), from: (f32, f32), to: (f32, f32)) -> f32 {
    let seg_x = to.0 - from.0;
    let seg_y = to.1 - from.1;
    let len_sq = seg_x * seg_x + seg_y * seg_y;
    if len_sq <= 1e-10 {
        let dx = pt.0 - from.0;
        let dy = pt.1 - from.1;
        return dx * dx + dy * dy;
    }
    let proj = ((pt.0 - from.0) * seg_x + (pt.1 - from.1) * seg_y) / len_sq;
    let clamped = proj.clamp(0.0, 1.0);
    let near_x = from.0 + clamped * seg_x;
    let near_y = from.1 + clamped * seg_y;
    let dx = pt.0 - near_x;
    let dy = pt.1 - near_y;
    dx * dx + dy * dy
}

#[must_use]
pub fn snap_straight_endpoint(start: (f32, f32), current: (f32, f32), aspect: f32) -> (f32, f32) {
    let target_x = current.0.clamp(0.0, 1.0);
    let target_y = current.1.clamp(0.0, 1.0);
    let safe_aspect = if aspect.is_finite() && aspect > 0.01 {
        aspect
    } else {
        1.0
    };
    let vis_x = (target_x - start.0) * safe_aspect;
    let vis_y = target_y - start.1;
    if vis_x.hypot(vis_y) < 1e-5 {
        return (target_x, target_y);
    }
    let abs_x = vis_x.abs();
    let abs_y = vis_y.abs();
    if abs_y.atan2(abs_x) <= STRAIGHT_SNAP_ANGLE_RAD {
        (target_x, start.1.clamp(0.0, 1.0))
    } else if abs_x.atan2(abs_y) <= STRAIGHT_SNAP_ANGLE_RAD {
        (start.0.clamp(0.0, 1.0), target_y)
    } else {
        (target_x, target_y)
    }
}

#[derive(Debug, Clone)]
enum AnnotationCmd {
    Add(AnnotationStroke),
    RemoveBatch(Vec<(usize, AnnotationStroke)>),
}

#[derive(Debug, Clone)]
pub struct AnnotationSession {
    strokes: Vec<AnnotationStroke>,
    active: Option<AnnotationStroke>,
    undo_stack: Vec<AnnotationCmd>,
    redo_stack: Vec<AnnotationCmd>,
    erased_batch: Vec<(usize, AnnotationStroke)>,
    saved_undo_depth: Option<usize>,
}

impl Default for AnnotationSession {
    fn default() -> Self {
        Self {
            strokes: Vec::new(),
            active: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            erased_batch: Vec::new(),
            saved_undo_depth: Some(0),
        }
    }
}

impl AnnotationSession {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.strokes.clear();
        self.active = None;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.erased_batch.clear();
        self.saved_undo_depth = Some(0);
    }

    #[must_use]
    pub const fn has_strokes(&self) -> bool {
        !self.strokes.is_empty() || self.active.is_some()
    }

    #[must_use]
    pub fn is_dirty(&self) -> bool {
        if self.active.is_some() || !self.erased_batch.is_empty() {
            return true;
        }
        match self.saved_undo_depth {
            Some(depth) => depth != self.undo_stack.len(),
            None => true,
        }
    }

    pub const fn mark_saved(&mut self) {
        self.saved_undo_depth = Some(self.undo_stack.len());
    }

    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    #[must_use]
    pub fn strokes(&self) -> &[AnnotationStroke] {
        &self.strokes
    }

    #[must_use]
    pub const fn active_stroke(&self) -> Option<&AnnotationStroke> {
        self.active.as_ref()
    }

    #[must_use]
    pub fn strokes_for_page(&self, page_index: usize) -> Vec<AnnotationStroke> {
        self.strokes
            .iter()
            .filter(|stroke| stroke.page_index == page_index)
            .cloned()
            .collect()
    }

    fn push_cmd(&mut self, cmd: AnnotationCmd) {
        self.redo_stack.clear();
        if self
            .saved_undo_depth
            .is_some_and(|saved| saved > self.undo_stack.len())
        {
            self.saved_undo_depth = None;
        }
        self.undo_stack.push(cmd);
    }

    pub fn begin_stroke(
        &mut self,
        page_index: usize,
        style: StrokeStyle,
        color_rgb: [u8; 3],
        thickness: AnnotateThickness,
        start: (f32, f32),
    ) {
        let clamped = (start.0.clamp(0.0, 1.0), start.1.clamp(0.0, 1.0));
        self.active = Some(AnnotationStroke {
            page_index,
            style,
            color_rgb,
            width_ratio: thickness.stroke_width_ratio(style),
            points: vec![clamped],
        });
    }

    pub fn update_stroke(&mut self, pt: (f32, f32), straight: bool, aspect: f32) -> bool {
        let Some(stroke) = self.active.as_mut() else {
            return false;
        };
        let clamped = (pt.0.clamp(0.0, 1.0), pt.1.clamp(0.0, 1.0));
        if straight {
            let start = stroke.points[0];
            let end = snap_straight_endpoint(start, clamped, aspect);
            if stroke.points.len() == 1 {
                stroke.points.push(end);
            } else {
                stroke.points.truncate(2);
                stroke.points[1] = end;
            }
            return true;
        }
        let far_enough = stroke.points.last().is_none_or(|&(last_x, last_y)| {
            (clamped.0 - last_x).hypot(clamped.1 - last_y) >= ANNOTATE_MIN_POINT_DIST
        });
        if far_enough {
            stroke.points.push(clamped);
            true
        } else {
            false
        }
    }

    pub fn finish_stroke(&mut self) -> bool {
        let Some(stroke) = self.active.take() else {
            return false;
        };
        if stroke.points.is_empty() {
            return false;
        }
        self.strokes.push(stroke.clone());
        self.push_cmd(AnnotationCmd::Add(stroke));
        true
    }

    pub fn erase_at(&mut self, page_index: usize, pt: (f32, f32), radius_norm: f32) -> bool {
        let mut erased_any = false;
        let mut idx = self.strokes.len();
        while idx > 0 {
            idx -= 1;
            let hit = self.strokes[idx].page_index == page_index
                && self.strokes[idx].hit_test(pt, radius_norm);
            if hit {
                let removed = self.strokes.remove(idx);
                self.erased_batch.push((idx, removed));
                erased_any = true;
            }
        }
        erased_any
    }

    pub fn finish_erase(&mut self) -> bool {
        if self.erased_batch.is_empty() {
            return false;
        }
        let batch = std::mem::take(&mut self.erased_batch);
        self.push_cmd(AnnotationCmd::RemoveBatch(batch));
        true
    }

    pub fn clear_all(&mut self) -> bool {
        self.active = None;
        let _ = self.finish_erase();
        if self.strokes.is_empty() {
            return false;
        }
        let mut batch = Vec::with_capacity(self.strokes.len());
        while let Some(stroke) = self.strokes.pop() {
            batch.push((self.strokes.len(), stroke));
        }
        self.push_cmd(AnnotationCmd::RemoveBatch(batch));
        true
    }

    pub fn undo(&mut self) -> bool {
        self.active = None;
        let _ = self.finish_erase();
        let Some(cmd) = self.undo_stack.pop() else {
            return false;
        };
        match &cmd {
            AnnotationCmd::Add(_) => {
                let _ = self.strokes.pop();
            }
            AnnotationCmd::RemoveBatch(items) => {
                for (idx, stroke) in items.iter().rev() {
                    let pos = (*idx).min(self.strokes.len());
                    self.strokes.insert(pos, stroke.clone());
                }
            }
        }
        self.redo_stack.push(cmd);
        true
    }

    pub fn redo(&mut self) -> bool {
        self.active = None;
        let _ = self.finish_erase();
        let Some(cmd) = self.redo_stack.pop() else {
            return false;
        };
        match &cmd {
            AnnotationCmd::Add(stroke) => {
                self.strokes.push(stroke.clone());
            }
            AnnotationCmd::RemoveBatch(items) => {
                for (idx, _) in items {
                    if *idx < self.strokes.len() {
                        let _ = self.strokes.remove(*idx);
                    }
                }
            }
        }
        self.undo_stack.push(cmd);
        true
    }
}

#[derive(Clone, Copy)]
struct BandArea {
    left: u32,
    right: u32,
    top: u32,
    bottom: u32,
}

fn stroke_pixel_bbox(pts: &[(f32, f32)], radius: f32, width: u32, height: u32) -> Option<BandArea> {
    if pts.is_empty() || width == 0 || height == 0 {
        return None;
    }
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for &(px, py) in pts {
        min_x = min_x.min(px);
        min_y = min_y.min(py);
        max_x = max_x.max(px);
        max_y = max_y.max(py);
    }
    let pad = radius + 1.5;
    let left = (min_x - pad).floor().max(0.0) as u32;
    let top = (min_y - pad).floor().max(0.0) as u32;
    let right = ((max_x + pad).ceil().max(0.0) as u32).min(width);
    let bottom = ((max_y + pad).ceil().max(0.0) as u32).min(height);
    (right > left && bottom > top).then_some(BandArea {
        left,
        right,
        top,
        bottom,
    })
}

fn rasterize_segment_into_band(
    cov: &mut [u8],
    area: BandArea,
    from: (f32, f32),
    to: (f32, f32),
    radius: f32,
) {
    let pad = radius + 1.0;
    let seg_left = ((from.0.min(to.0) - pad).floor().max(0.0) as u32).max(area.left);
    let seg_right = ((from.0.max(to.0) + pad).ceil().max(0.0) as u32).min(area.right);
    let seg_top = ((from.1.min(to.1) - pad).floor().max(0.0) as u32).max(area.top);
    let seg_bottom = ((from.1.max(to.1) + pad).ceil().max(0.0) as u32).min(area.bottom);
    if seg_right <= seg_left || seg_bottom <= seg_top {
        return;
    }
    let band_w = (area.right - area.left) as usize;
    let outer = radius + 0.5;
    let outer_sq = outer * outer;
    for row in seg_top..seg_bottom {
        let local_row = (row - area.top) as usize;
        let sample_y = row as f32 + 0.5;
        for col in seg_left..seg_right {
            let sample_x = col as f32 + 0.5;
            let dist_sq = point_to_segment_dist_sq((sample_x, sample_y), from, to);
            if dist_sq >= outer_sq {
                continue;
            }
            let alpha = (outer - dist_sq.sqrt()).clamp(0.0, 1.0);
            let cov_u8 = (alpha * 255.0).round() as u8;
            let slot = &mut cov[local_row * band_w + (col - area.left) as usize];
            if cov_u8 > *slot {
                *slot = cov_u8;
            }
        }
    }
}

fn blend_band_onto_rgba(
    pixels: &mut [u8],
    img_w: u32,
    area: BandArea,
    cov: &[u8],
    color_rgb: [u8; 3],
    base_alpha: f32,
) {
    let band_w = (area.right - area.left) as usize;
    let stride = img_w as usize;
    let src = [
        f32::from(color_rgb[0]),
        f32::from(color_rgb[1]),
        f32::from(color_rgb[2]),
    ];
    for row in area.top..area.bottom {
        let local_row = (row - area.top) as usize;
        let row_off = (row as usize) * stride;
        for col in area.left..area.right {
            let cov_u8 = cov[local_row * band_w + (col - area.left) as usize];
            if cov_u8 == 0 {
                continue;
            }
            let src_a = base_alpha * (f32::from(cov_u8) / 255.0);
            if src_a <= 1e-4 {
                continue;
            }
            let idx = (row_off + col as usize) * 4;
            let dst_a = f32::from(pixels[idx + 3]) / 255.0;
            let dst_w = dst_a * (1.0 - src_a);
            let out_a = src_a + dst_w;
            if out_a <= 1e-4 {
                continue;
            }
            for ch in 0..3 {
                let blended = (src[ch] * src_a + f32::from(pixels[idx + ch]) * dst_w) / out_a;
                pixels[idx + ch] = blended.round().clamp(0.0, 255.0) as u8;
            }
            pixels[idx + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
}

#[must_use]
pub fn composite_annotations_on_rgba(base: &RgbaFrame, strokes: &[AnnotationStroke]) -> RgbaFrame {
    if strokes.is_empty() || base.width == 0 || base.height == 0 {
        return base.clone();
    }
    let width = base.width;
    let height = base.height;
    let min_side = (width.min(height) as f32).max(1.0);
    let mut pixels = base.to_pixels_vec();
    let mut cov = Vec::new();

    for stroke in strokes {
        if stroke.points.is_empty() {
            continue;
        }
        let radius = (stroke.width_ratio * min_side * 0.5).max(0.75);
        let px_pts: Vec<(f32, f32)> = stroke
            .points
            .iter()
            .map(|&(u, v)| {
                (
                    u.clamp(0.0, 1.0) * width as f32,
                    v.clamp(0.0, 1.0) * height as f32,
                )
            })
            .collect();
        let Some(bbox) = stroke_pixel_bbox(&px_pts, radius, width, height) else {
            continue;
        };
        let band_w = (bbox.right - bbox.left) as usize;
        let mut band_top = bbox.top;
        while band_top < bbox.bottom {
            let band_bottom = (band_top + RASTER_BAND_ROWS).min(bbox.bottom);
            let area = BandArea {
                left: bbox.left,
                right: bbox.right,
                top: band_top,
                bottom: band_bottom,
            };
            let needed = band_w * (band_bottom - band_top) as usize;
            cov.clear();
            cov.resize(needed, 0);
            if px_pts.len() == 1 {
                rasterize_segment_into_band(&mut cov, area, px_pts[0], px_pts[0], radius);
            } else {
                for seg in px_pts.windows(2) {
                    rasterize_segment_into_band(&mut cov, area, seg[0], seg[1], radius);
                }
            }
            blend_band_onto_rgba(
                &mut pixels,
                width,
                area,
                &cov,
                stroke.color_rgb,
                stroke.alpha(),
            );
            band_top = band_bottom;
        }
    }
    RgbaFrame::new(width, height, pixels).unwrap_or_else(|_| base.clone())
}

#[cfg(test)]
mod tests {
    use crate::decode::RgbaFrame;

    use super::{
        AnnotateThickness, AnnotationSession, AnnotationStroke, DEFAULT_ANNOTATE_COLOR_HEX,
        HIGHLIGHTER_ALPHA, StrokeStyle, composite_annotations_on_rgba, normalize_annotate_color,
        snap_straight_endpoint,
    };

    #[test]
    fn straight_line_snaps_near_axes_and_preserves_diagonals() {
        let horiz = snap_straight_endpoint((0.1, 0.5), (0.8, 0.51), 1.5);
        assert!((horiz.0 - 0.8).abs() < 1e-5);
        assert!((horiz.1 - 0.5).abs() < 1e-5);

        let vert = snap_straight_endpoint((0.4, 0.1), (0.41, 0.9), 1.0);
        assert!((vert.0 - 0.4).abs() < 1e-5);
        assert!((vert.1 - 0.9).abs() < 1e-5);

        let diag = snap_straight_endpoint((0.1, 0.1), (0.6, 0.6), 1.0);
        assert!((diag.0 - 0.6).abs() < 1e-5);
        assert!((diag.1 - 0.6).abs() < 1e-5);

        let (hex, rgb) = normalize_annotate_color("2563eb");
        assert_eq!(hex, "#2563EB");
        assert_eq!(rgb, [0x25, 0x63, 0xEB]);
        assert_eq!(
            normalize_annotate_color("bad").0,
            DEFAULT_ANNOTATE_COLOR_HEX
        );
    }

    #[test]
    fn session_tracks_undo_redo_dirty_eraser_and_clear() {
        let mut session = AnnotationSession::new();
        assert!(!session.has_strokes());
        assert!(!session.is_dirty());

        session.begin_stroke(
            0,
            StrokeStyle::Pen,
            [225, 29, 72],
            AnnotateThickness::Medium,
            (0.1, 0.2),
        );
        assert!(session.update_stroke((0.5, 0.2), true, 1.0));
        assert!(session.finish_stroke());
        assert!(session.is_dirty());
        assert_eq!(session.strokes().len(), 1);

        session.mark_saved();
        assert!(!session.is_dirty());

        session.begin_stroke(
            0,
            StrokeStyle::Highlighter,
            [245, 158, 11],
            AnnotateThickness::Thick,
            (0.1, 0.7),
        );
        assert!(session.update_stroke((0.8, 0.7), false, 1.0));
        assert!(session.finish_stroke());
        assert_eq!(session.strokes().len(), 2);
        assert!(session.is_dirty());

        assert!(session.erase_at(0, (0.3, 0.2), 0.02));
        assert!(session.erase_at(0, (0.4, 0.7), 0.02));
        assert!(session.finish_erase());
        assert_eq!(session.strokes().len(), 0);

        assert!(session.undo());
        assert_eq!(session.strokes().len(), 2);
        assert!(session.undo());
        assert_eq!(session.strokes().len(), 1);
        assert!(!session.is_dirty());
        assert!(session.redo());
        assert_eq!(session.strokes().len(), 2);

        assert!(session.clear_all());
        assert_eq!(session.strokes().len(), 0);
        assert!(session.undo());
        assert_eq!(session.strokes().len(), 2);
    }

    #[test]
    fn compositing_renders_opaque_pen_and_uniform_highlighter_across_bands() {
        let base = RgbaFrame::new(100, 300, vec![255u8; 100 * 300 * 4]).unwrap();
        let strokes = vec![
            AnnotationStroke {
                page_index: 0,
                style: StrokeStyle::Highlighter,
                color_rgb: [0xF5, 0x9E, 0x0B],
                width_ratio: 0.08,
                points: vec![(0.2, 0.5), (0.5, 0.5), (0.8, 0.5)],
            },
            AnnotationStroke {
                page_index: 0,
                style: StrokeStyle::Pen,
                color_rgb: [0xE1, 0x1D, 0x48],
                width_ratio: 0.04,
                points: vec![(0.5, 0.1), (0.5, 0.95)],
            },
        ];
        let out = composite_annotations_on_rgba(&base, &strokes);
        let px = |x: usize, y: usize| -> [u8; 4] {
            let off = (y * 100 + x) * 4;
            [
                out.pixels[off],
                out.pixels[off + 1],
                out.pixels[off + 2],
                out.pixels[off + 3],
            ]
        };

        assert_eq!(px(0, 0), [255, 255, 255, 255]);
        let expected_blue =
            (255.0 * (1.0 - HIGHLIGHTER_ALPHA) + 11.0 * HIGHLIGHTER_ALPHA).round() as i32;
        let seg_px = px(35, 150);
        let seg_px_right = px(65, 150);
        assert_eq!(seg_px, seg_px_right);
        assert!((i32::from(seg_px[2]) - expected_blue).abs() <= 1);

        assert_eq!(px(50, 255), [0xE1, 0x1D, 0x48, 255]);
        assert_eq!(px(50, 257), [0xE1, 0x1D, 0x48, 255]);
    }
}
