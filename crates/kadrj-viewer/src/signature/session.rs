//! Headless normalized placement, proportional corner-resize math, and cross-page position
//! transfer for visual PDF signatures (reusable for batch signing).

use kadrj_resizer::PdfStampPlacement;

pub const MIN_STAMP_WIDTH_RATIO: f32 = 0.04;
pub const MAX_STAMP_WIDTH_RATIO: f32 = 0.95;
pub const MIN_STAMP_HEIGHT_RATIO: f32 = 0.02;
pub const MAX_STAMP_HEIGHT_RATIO: f32 = 0.95;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchSignPageTarget {
    First,
    Last,
    PageNumber(usize),
}

impl BatchSignPageTarget {
    #[must_use]
    pub fn resolve_index(self, page_count: usize) -> usize {
        if page_count == 0 {
            return 0;
        }
        match self {
            Self::First => 0,
            Self::Last => page_count - 1,
            Self::PageNumber(one_based) => one_based.saturating_sub(1).min(page_count - 1),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignDragHandle {
    Move,
    NorthWest,
    NorthEast,
    SouthWest,
    SouthEast,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StampAspect {
    pub page_aspect: f32,
    pub image_aspect: f32,
}

impl StampAspect {
    #[must_use]
    pub fn new(page_width: f32, page_height: f32, image_width: u32, image_height: u32) -> Self {
        let page_aspect = if page_width.is_finite() && page_height.is_finite() && page_height > 1.0
        {
            (page_width / page_height).clamp(0.1, 10.0)
        } else {
            595.0 / 842.0
        };
        let image_aspect = if image_width > 0 && image_height > 0 {
            (image_width as f32 / image_height as f32).clamp(0.1, 10.0)
        } else {
            2.4
        };
        Self {
            page_aspect,
            image_aspect,
        }
    }

    #[must_use]
    pub fn height_for_width(self, width_ratio: f32) -> f32 {
        width_ratio * self.page_aspect / self.image_aspect
    }

    #[must_use]
    pub fn width_for_height(self, height_ratio: f32) -> f32 {
        height_ratio * self.image_aspect / self.page_aspect
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NormalizedStampRect {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl NormalizedStampRect {
    #[must_use]
    pub fn clamped_size(width_ratio: f32, aspect: StampAspect) -> (f32, f32) {
        let mut width = width_ratio.clamp(MIN_STAMP_WIDTH_RATIO, MAX_STAMP_WIDTH_RATIO);
        let mut height = aspect.height_for_width(width);
        if height > MAX_STAMP_HEIGHT_RATIO {
            height = MAX_STAMP_HEIGHT_RATIO;
            width = aspect
                .width_for_height(height)
                .clamp(MIN_STAMP_WIDTH_RATIO, MAX_STAMP_WIDTH_RATIO);
        } else if height < MIN_STAMP_HEIGHT_RATIO {
            height = MIN_STAMP_HEIGHT_RATIO;
            width = aspect
                .width_for_height(height)
                .clamp(MIN_STAMP_WIDTH_RATIO, MAX_STAMP_WIDTH_RATIO);
        }
        (width, height)
    }

    #[must_use]
    pub fn centered_at(
        center_u: f32,
        center_v: f32,
        width_ratio: f32,
        aspect: StampAspect,
    ) -> Self {
        let (width, height) = Self::clamped_size(width_ratio, aspect);
        let left = (center_u - width * 0.5).clamp(0.0, (1.0 - width).max(0.0));
        let top = (center_v - height * 0.5).clamp(0.0, (1.0 - height).max(0.0));
        Self {
            left,
            top,
            width,
            height,
        }
    }

    #[must_use]
    pub fn moved_by(self, delta_u: f32, delta_v: f32) -> Self {
        Self {
            left: (self.left + delta_u).clamp(0.0, (1.0 - self.width).max(0.0)),
            top: (self.top + delta_v).clamp(0.0, (1.0 - self.height).max(0.0)),
            width: self.width,
            height: self.height,
        }
    }

    #[must_use]
    pub fn resized_by_corner(
        self,
        handle: SignDragHandle,
        pointer_u: f32,
        pointer_v: f32,
        aspect: StampAspect,
    ) -> Self {
        let (anchor_u, anchor_v, grows_right, grows_down) = match handle {
            SignDragHandle::Move => return self,
            SignDragHandle::SouthEast => (self.left, self.top, true, true),
            SignDragHandle::SouthWest => (self.left + self.width, self.top, false, true),
            SignDragHandle::NorthEast => (self.left, self.top + self.height, true, false),
            SignDragHandle::NorthWest => {
                (self.left + self.width, self.top + self.height, false, false)
            }
        };
        let raw_w = if grows_right {
            pointer_u - anchor_u
        } else {
            anchor_u - pointer_u
        };
        let raw_h = if grows_down {
            pointer_v - anchor_v
        } else {
            anchor_v - pointer_v
        };
        let width_from_h = aspect.width_for_height(raw_h.max(MIN_STAMP_HEIGHT_RATIO));
        let horiz_limit = if grows_right {
            (1.0 - anchor_u).max(MIN_STAMP_WIDTH_RATIO)
        } else {
            anchor_u.max(MIN_STAMP_WIDTH_RATIO)
        };
        let vert_limit = if grows_down {
            (1.0 - anchor_v).max(MIN_STAMP_HEIGHT_RATIO)
        } else {
            anchor_v.max(MIN_STAMP_HEIGHT_RATIO)
        };
        let max_w = horiz_limit
            .min(aspect.width_for_height(vert_limit))
            .min(MAX_STAMP_WIDTH_RATIO);
        let desired_w = raw_w.max(width_from_h).clamp(MIN_STAMP_WIDTH_RATIO, max_w);
        let (width, height) = Self::clamped_size(desired_w, aspect);
        let left = if grows_right {
            anchor_u
        } else {
            (anchor_u - width).max(0.0)
        };
        let top = if grows_down {
            anchor_v
        } else {
            (anchor_v - height).max(0.0)
        };
        Self {
            left: left.clamp(0.0, (1.0 - width).max(0.0)),
            top: top.clamp(0.0, (1.0 - height).max(0.0)),
            width,
            height,
        }
    }

    #[must_use]
    pub fn transfer_to_page(self, target_aspect: StampAspect) -> Self {
        let center_u = self.left + self.width * 0.5;
        let center_v = self.top + self.height * 0.5;
        Self::centered_at(center_u, center_v, self.width, target_aspect)
    }

    #[must_use]
    pub fn transfer_preserving_physical_size(
        self,
        source_page_pt: (f32, f32),
        target_page_pt: (f32, f32),
    ) -> Self {
        let sanitize = |val: f32, fallback: f32| {
            if val.is_finite() && val > 1.0 {
                val
            } else {
                fallback
            }
        };
        let src_w = sanitize(source_page_pt.0, 595.0);
        let src_h = sanitize(source_page_pt.1, 842.0);
        let dst_w = sanitize(target_page_pt.0, 595.0);
        let dst_h = sanitize(target_page_pt.1, 842.0);

        let stamp_width_pt = (self.width * src_w).max(1.0);
        let stamp_height_pt = (self.height * src_h).max(1.0);
        let raw_w = stamp_width_pt / dst_w;
        let raw_h = stamp_height_pt / dst_h;

        let scale_down = (MAX_STAMP_WIDTH_RATIO / raw_w)
            .min(MAX_STAMP_HEIGHT_RATIO / raw_h)
            .min(1.0);
        let mut width = raw_w * scale_down;
        let mut height = raw_h * scale_down;

        let scale_up = (MIN_STAMP_WIDTH_RATIO / width)
            .max(MIN_STAMP_HEIGHT_RATIO / height)
            .max(1.0);
        if scale_up > 1.0 {
            let capped = scale_up
                .min(MAX_STAMP_WIDTH_RATIO / width)
                .min(MAX_STAMP_HEIGHT_RATIO / height);
            width *= capped;
            height *= capped;
        }
        width = width.clamp(MIN_STAMP_WIDTH_RATIO, MAX_STAMP_WIDTH_RATIO);
        height = height.clamp(MIN_STAMP_HEIGHT_RATIO, MAX_STAMP_HEIGHT_RATIO);

        let center_u = self.left + self.width * 0.5;
        let center_v = self.top + self.height * 0.5;
        let left = (center_u - width * 0.5).clamp(0.0, (1.0 - width).max(0.0));
        let top = (center_v - height * 0.5).clamp(0.0, (1.0 - height).max(0.0));
        Self {
            left,
            top,
            width,
            height,
        }
    }

    #[must_use]
    pub fn to_pdf_placement(self, page_index: usize) -> PdfStampPlacement {
        PdfStampPlacement {
            page_index,
            left_ratio: self.left,
            top_ratio: self.top,
            width_ratio: self.width,
            height_ratio: self.height,
        }
        .clamped()
    }
}

#[cfg(test)]
mod tests {
    use super::{BatchSignPageTarget, NormalizedStampRect, SignDragHandle, StampAspect};

    #[test]
    fn centered_placement_and_corner_resize_preserve_image_aspect_inside_bounds() {
        let aspect = StampAspect::new(595.0, 842.0, 900, 380);
        let rect = NormalizedStampRect::centered_at(0.95, 0.95, 0.30, aspect);
        assert!(rect.left + rect.width <= 1.0001);
        assert!(rect.top + rect.height <= 1.0001);
        let actual_ratio = (rect.width * aspect.page_aspect) / rect.height;
        assert!((actual_ratio - aspect.image_aspect).abs() < 1e-2);

        let grown = rect.resized_by_corner(SignDragHandle::NorthWest, 0.30, 0.70, aspect);
        assert!(grown.width > rect.width);
        let grown_ratio = (grown.width * aspect.page_aspect) / grown.height;
        assert!((grown_ratio - aspect.image_aspect).abs() < 1e-2);
    }

    #[test]
    fn transfer_to_landscape_page_keeps_stamp_proportions_and_bounds() {
        let portrait = StampAspect::new(595.0, 842.0, 900, 380);
        let landscape = StampAspect::new(842.0, 595.0, 900, 380);
        let orig = NormalizedStampRect::centered_at(0.75, 0.85, 0.30, portrait);
        let transferred = orig.transfer_to_page(landscape);
        assert!(transferred.left >= 0.0 && transferred.left + transferred.width <= 1.0001);
        assert!(transferred.top >= 0.0 && transferred.top + transferred.height <= 1.0001);
        let ratio = (transferred.width * landscape.page_aspect) / transferred.height;
        assert!((ratio - landscape.image_aspect).abs() < 1e-2);

        let moved = transferred.moved_by(-5.0, 5.0);
        assert!(moved.left.abs() < 1e-6);
        assert!((moved.top + moved.height - 1.0).abs() < 1e-5);
    }

    #[test]
    fn batch_page_target_resolves_and_clamps_to_document_bounds() {
        assert_eq!(BatchSignPageTarget::First.resolve_index(5), 0);
        assert_eq!(BatchSignPageTarget::Last.resolve_index(5), 4);
        assert_eq!(BatchSignPageTarget::PageNumber(1).resolve_index(5), 0);
        assert_eq!(BatchSignPageTarget::PageNumber(3).resolve_index(5), 2);
        assert_eq!(BatchSignPageTarget::PageNumber(0).resolve_index(5), 0);
        assert_eq!(BatchSignPageTarget::PageNumber(99).resolve_index(5), 4);
        assert_eq!(BatchSignPageTarget::Last.resolve_index(0), 0);
    }

    #[test]
    fn physical_size_transfer_preserves_points_across_orientations_and_clamps_tiny_pages() {
        let portrait = (595.0, 842.0);
        let landscape = (842.0, 595.0);
        let aspect = StampAspect::new(portrait.0, portrait.1, 900, 380);
        let orig = NormalizedStampRect::centered_at(0.75, 0.85, 0.30, aspect);
        let orig_width_pt = orig.width * portrait.0;
        let orig_height_pt = orig.height * portrait.1;

        let on_land = orig.transfer_preserving_physical_size(portrait, landscape);
        assert!((on_land.width * landscape.0 - orig_width_pt).abs() < 1e-2);
        assert!((on_land.height * landscape.1 - orig_height_pt).abs() < 1e-2);
        assert!(on_land.left >= 0.0 && on_land.left + on_land.width <= 1.0001);
        assert!(on_land.top >= 0.0 && on_land.top + on_land.height <= 1.0001);

        let tiny = (120.0, 160.0);
        let on_tiny = orig.transfer_preserving_physical_size(portrait, tiny);
        assert!(on_tiny.width <= 0.9501);
        assert!(on_tiny.height <= 0.9501);
        assert!(on_tiny.left >= 0.0 && on_tiny.left + on_tiny.width <= 1.0001);
        assert!(on_tiny.top >= 0.0 && on_tiny.top + on_tiny.height <= 1.0001);
        let tiny_aspect = (on_tiny.width * tiny.0) / (on_tiny.height * tiny.1);
        let orig_aspect = orig_width_pt / orig_height_pt;
        assert!((tiny_aspect - orig_aspect).abs() < 1e-2);
    }
}
