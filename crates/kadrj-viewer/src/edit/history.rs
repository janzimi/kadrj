//! Undo/redo editing stack (`Ctrl+Z` / `Ctrl+Y`) and deterministic `EXIF -> crop -> rotate` pipeline.

use image::{DynamicImage, RgbaImage};
use kadrj_resizer::crop::{CropRect, crop_image};
use kadrj_resizer::horizon::rotate_horizon;
use kadrj_resizer::resize::{resize_rgb_fast, resize_rgba_fast};
use kadrj_resizer::transform::{ImageTransform, QuarterTurns, apply_transform};

use crate::decode::RgbaFrame;

use super::{OrientedRect, transformed_dimensions};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EditOp {
    RotateCw,
    RotateCcw,
    Rotate180,
    FlipHorizontal,
    FlipVertical,
    Crop(CropRect),
    Horizon { degrees: f32, auto_crop: bool },
    Resize { width: u32, height: u32 },
}

impl EditOp {
    #[must_use]
    pub const fn is_quarter_rotation(self) -> bool {
        matches!(self, Self::RotateCw | Self::RotateCcw | Self::Rotate180)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HistoryEntry {
    pub op: EditOp,
    pub auto_persisted: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EditHistory {
    entries: Vec<HistoryEntry>,
    cursor: usize,
    saved_cursor: Option<usize>,
    revision: u64,
}

impl Default for EditHistory {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            cursor: 0,
            saved_cursor: Some(0),
            revision: 0,
        }
    }
}

impl EditHistory {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.cursor = 0;
        self.saved_cursor = Some(0);
        self.revision = self.revision.saturating_add(1);
    }

    #[must_use]
    pub const fn can_undo(&self) -> bool {
        self.cursor > 0
    }

    #[must_use]
    pub const fn can_redo(&self) -> bool {
        self.cursor < self.entries.len()
    }

    #[must_use]
    pub const fn is_dirty(&self) -> bool {
        match self.saved_cursor {
            Some(saved) => saved != self.cursor,
            None => true,
        }
    }

    #[must_use]
    pub const fn saved_cursor(&self) -> Option<usize> {
        self.saved_cursor
    }

    #[must_use]
    pub const fn cursor(&self) -> usize {
        self.cursor
    }

    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    #[must_use]
    pub fn active_ops(&self) -> Vec<EditOp> {
        self.entries[..self.cursor]
            .iter()
            .map(|entry| entry.op)
            .collect()
    }

    pub fn push(&mut self, op: EditOp, auto_persisted: bool) {
        if self.cursor < self.entries.len() {
            self.entries.truncate(self.cursor);
            if self.saved_cursor.is_some_and(|saved| saved > self.cursor) {
                self.saved_cursor = None;
            }
        }
        self.entries.push(HistoryEntry { op, auto_persisted });
        self.cursor += 1;
        self.revision = self.revision.saturating_add(1);
    }

    pub fn undo(&mut self) -> Option<HistoryEntry> {
        if self.cursor == 0 {
            return None;
        }
        self.cursor -= 1;
        self.revision = self.revision.saturating_add(1);
        Some(self.entries[self.cursor])
    }

    pub fn redo(&mut self) -> Option<HistoryEntry> {
        if self.cursor >= self.entries.len() {
            return None;
        }
        let entry = self.entries[self.cursor];
        self.cursor += 1;
        self.revision = self.revision.saturating_add(1);
        Some(entry)
    }

    pub const fn mark_saved(&mut self) {
        self.saved_cursor = Some(self.cursor);
    }

    pub const fn mark_saved_at(&mut self, revision: u64) -> bool {
        if self.revision == revision {
            self.saved_cursor = Some(self.cursor);
            true
        } else {
            false
        }
    }

    #[must_use]
    pub const fn is_undo_of_auto_persisted(&self, undone: HistoryEntry) -> bool {
        undone.auto_persisted
            && matches!(self.saved_cursor, Some(saved) if saved == self.cursor + 1)
    }

    #[must_use]
    pub const fn is_redo_of_auto_persisted(&self, redone: HistoryEntry) -> bool {
        redone.auto_persisted
            && matches!(self.saved_cursor, Some(saved) if saved + 1 == self.cursor)
    }
}

/// Composes a single quarter-turn or mirror op onto a normalized dihedral `ImageTransform`
/// (`flip_vertical` is folded into `rotation + flip_horizontal`).
#[must_use]
pub const fn compose_transform_op(current: ImageTransform, op: EditOp) -> Option<ImageTransform> {
    let (rot, flip_h) = if current.flip_vertical {
        (
            current.rotation.rotate_cw().rotate_cw(),
            !current.flip_horizontal,
        )
    } else {
        (current.rotation, current.flip_horizontal)
    };

    let (next_rot, next_flip_h) = match op {
        EditOp::RotateCw => (
            if flip_h {
                rot.rotate_ccw()
            } else {
                rot.rotate_cw()
            },
            flip_h,
        ),
        EditOp::RotateCcw => (
            if flip_h {
                rot.rotate_cw()
            } else {
                rot.rotate_ccw()
            },
            flip_h,
        ),
        EditOp::Rotate180 => (rot.rotate_cw().rotate_cw(), flip_h),
        EditOp::FlipHorizontal => (rot, !flip_h),
        EditOp::FlipVertical => (rot.rotate_cw().rotate_cw(), !flip_h),
        EditOp::Crop(_) | EditOp::Horizon { .. } | EditOp::Resize { .. } => return None,
    };
    Some(ImageTransform {
        rotation: next_rot,
        flip_horizontal: next_flip_h,
        flip_vertical: false,
    })
}

fn flush_crop_and_transform(
    mut img: DynamicImage,
    pending_crop: &mut Option<CropRect>,
    pending_tf: &mut ImageTransform,
) -> DynamicImage {
    if let Some(rect) = pending_crop.take()
        && let Some(cropped) = crop_image(&img, rect)
    {
        img = cropped;
    }
    if !pending_tf.is_identity() {
        img = apply_transform(img, *pending_tf);
        *pending_tf = ImageTransform::default();
    }
    img
}

fn resize_exact(img: DynamicImage, width: u32, height: u32) -> DynamicImage {
    let dst_w = width.max(1);
    let dst_h = height.max(1);
    if img.width() == dst_w && img.height() == dst_h {
        return img;
    }
    if img.color().has_alpha() {
        let rgba = img.into_rgba8();
        DynamicImage::ImageRgba8(resize_rgba_fast(&rgba, dst_w, dst_h))
    } else {
        let rgb = img.into_rgb8();
        DynamicImage::ImageRgb8(resize_rgb_fast(&rgb, dst_w, dst_h))
    }
}

/// Applies an editing sequence onto an EXIF-oriented source image while folding contiguous
/// crop/rotate/flip chains into strict `EXIF -> crop -> rotate` order.
#[must_use]
pub fn apply_edit_ops(base: &DynamicImage, ops: &[EditOp]) -> DynamicImage {
    if ops.is_empty() {
        return base.clone();
    }
    let mut img = base.clone();
    let mut pending_crop: Option<CropRect> = None;
    let mut pending_tf = ImageTransform::default();

    for &op in ops {
        if let Some(composed) = compose_transform_op(pending_tf, op) {
            pending_tf = composed;
            continue;
        }
        match op {
            EditOp::Crop(view_rect) => {
                let cur_src =
                    pending_crop.unwrap_or_else(|| CropRect::new(0, 0, img.width(), img.height()));
                let oriented = OrientedRect::from(view_rect);
                if let Some(local_src) =
                    oriented.to_source((cur_src.width, cur_src.height), pending_tf)
                {
                    pending_crop = Some(CropRect::new(
                        cur_src.x + local_src.x,
                        cur_src.y + local_src.y,
                        local_src.width,
                        local_src.height,
                    ));
                }
            }
            EditOp::Horizon { degrees, auto_crop } => {
                img = flush_crop_and_transform(img, &mut pending_crop, &mut pending_tf);
                img = rotate_horizon(&img, degrees, auto_crop);
            }
            EditOp::Resize { width, height } => {
                img = flush_crop_and_transform(img, &mut pending_crop, &mut pending_tf);
                img = resize_exact(img, width, height);
            }
            EditOp::RotateCw
            | EditOp::RotateCcw
            | EditOp::Rotate180
            | EditOp::FlipHorizontal
            | EditOp::FlipVertical => {}
        }
    }

    flush_crop_and_transform(img, &mut pending_crop, &mut pending_tf)
}

#[must_use]
pub fn rgba_frame_to_dynamic(frame: &RgbaFrame) -> Option<DynamicImage> {
    RgbaImage::from_raw(frame.width, frame.height, frame.to_pixels_vec())
        .map(DynamicImage::ImageRgba8)
}

#[must_use]
pub fn apply_edit_ops_rgba(base: &RgbaFrame, ops: &[EditOp]) -> RgbaFrame {
    if ops.is_empty() {
        return base.clone();
    }
    let Some(img) = rgba_frame_to_dynamic(base) else {
        return base.clone();
    };
    let result = apply_edit_ops(&img, ops);
    RgbaFrame::from_dynamic_image(&result)
}

#[must_use]
pub fn preview_dimensions_after_ops(base_size: (u32, u32), ops: &[EditOp]) -> (u32, u32) {
    let mut size = base_size;
    for &op in ops {
        match op {
            EditOp::RotateCw | EditOp::RotateCcw => size = (size.1, size.0),
            EditOp::Rotate180 | EditOp::FlipHorizontal | EditOp::FlipVertical => {}
            EditOp::Crop(rect) => {
                if let Some(clamped) = rect.clamp_to_bounds(size.0, size.1) {
                    size = (clamped.width, clamped.height);
                }
            }
            EditOp::Horizon { degrees, auto_crop } => {
                size = if auto_crop {
                    kadrj_resizer::horizon::inscribed_crop_dimensions(size.0, size.1, degrees)
                } else {
                    kadrj_resizer::horizon::rotated_bounding_dimensions(size.0, size.1, degrees)
                };
            }
            EditOp::Resize { width, height } => size = (width.max(1), height.max(1)),
        }
    }
    let _ = transformed_dimensions(
        size,
        ImageTransform {
            rotation: QuarterTurns::Deg0,
            ..ImageTransform::default()
        },
    );
    size
}

#[cfg(test)]
mod tests {
    use image::{DynamicImage, Rgb, RgbImage};
    use kadrj_resizer::crop::{CropRect, crop_image};
    use kadrj_resizer::transform::{ImageTransform, QuarterTurns, apply_transform};

    use super::{EditHistory, EditOp, apply_edit_ops, compose_transform_op};

    fn apply_naive_step(img: DynamicImage, op: EditOp) -> DynamicImage {
        match op {
            EditOp::RotateCw => apply_transform(
                img,
                ImageTransform {
                    rotation: QuarterTurns::Deg90,
                    ..ImageTransform::default()
                },
            ),
            EditOp::RotateCcw => apply_transform(
                img,
                ImageTransform {
                    rotation: QuarterTurns::Deg270,
                    ..ImageTransform::default()
                },
            ),
            EditOp::Rotate180 => apply_transform(
                img,
                ImageTransform {
                    rotation: QuarterTurns::Deg180,
                    ..ImageTransform::default()
                },
            ),
            EditOp::FlipHorizontal => apply_transform(
                img,
                ImageTransform {
                    flip_horizontal: true,
                    ..ImageTransform::default()
                },
            ),
            EditOp::FlipVertical => apply_transform(
                img,
                ImageTransform {
                    flip_vertical: true,
                    ..ImageTransform::default()
                },
            ),
            EditOp::Crop(rect) => crop_image(&img, rect).unwrap(),
            _ => img,
        }
    }

    #[test]
    fn folded_crop_and_dihedral_transforms_match_naive_sequential_execution() {
        let base = DynamicImage::ImageRgb8(RgbImage::from_fn(20, 14, |x, y| {
            Rgb([(x * 11) as u8, (y * 17) as u8, ((x + y) * 7) as u8])
        }));
        let sequence = [
            EditOp::RotateCw,
            EditOp::FlipHorizontal,
            EditOp::Crop(CropRect::new(2, 3, 9, 10)),
            EditOp::FlipVertical,
            EditOp::RotateCcw,
            EditOp::Crop(CropRect::new(1, 1, 6, 5)),
            EditOp::Rotate180,
        ];
        let mut expected = base.clone();
        for op in sequence {
            expected = apply_naive_step(expected, op);
        }
        let actual = apply_edit_ops(&base, &sequence);
        assert_eq!(actual.to_rgb8(), expected.to_rgb8());

        let mut tf = ImageTransform::default();
        for _ in 0..4 {
            tf = compose_transform_op(tf, EditOp::RotateCw).unwrap();
        }
        assert!(tf.is_identity());
    }

    #[test]
    fn history_tracks_undo_redo_dirty_and_auto_persisted_rotations() {
        let mut history = EditHistory::new();
        assert!(!history.is_dirty());
        assert!(!history.can_undo());

        history.push(EditOp::RotateCw, true);
        assert!(history.is_dirty());
        assert!(history.can_undo());
        let rev_after_rot = history.revision();
        assert!(history.mark_saved_at(rev_after_rot));
        assert!(!history.is_dirty());

        let undone = history.undo().unwrap();
        assert!(history.is_undo_of_auto_persisted(undone));
        assert!(history.is_dirty());
        assert!(!history.mark_saved_at(rev_after_rot));
        assert!(history.is_dirty());
        assert!(history.mark_saved_at(history.revision()));
        assert!(!history.is_dirty());

        let redone = history.redo().unwrap();
        assert!(history.is_redo_of_auto_persisted(redone));
        assert!(history.mark_saved_at(history.revision()));

        history.push(EditOp::FlipHorizontal, false);
        assert!(history.is_dirty());
        assert_eq!(history.active_ops().len(), 2);

        let _ = history.undo();
        assert!(!history.is_dirty());
        history.push(
            EditOp::Resize {
                width: 100,
                height: 80,
            },
            false,
        );
        assert!(!history.can_redo());
        assert!(history.is_dirty());
    }

    #[test]
    fn failed_auto_persist_stays_dirty_and_undo_does_not_trigger_disk_revert() {
        let mut history = EditHistory::new();
        history.push(EditOp::RotateCw, true);
        assert!(history.is_dirty());

        // Simulated write failure: mark_saved_at is never called.
        let undone = history.undo().unwrap();
        assert!(!history.is_undo_of_auto_persisted(undone));
        assert!(!history.is_dirty());
    }
}
