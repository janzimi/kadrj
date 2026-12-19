//! Lossless pixel-grid rotation (90-degree increments) and flipping.

use image::DynamicImage;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QuarterTurns {
    #[default]
    Deg0,
    Deg90,
    Deg180,
    Deg270,
}

impl QuarterTurns {
    #[must_use]
    pub const fn rotate_cw(self) -> Self {
        match self {
            Self::Deg0 => Self::Deg90,
            Self::Deg90 => Self::Deg180,
            Self::Deg180 => Self::Deg270,
            Self::Deg270 => Self::Deg0,
        }
    }

    #[must_use]
    pub const fn rotate_ccw(self) -> Self {
        match self {
            Self::Deg0 => Self::Deg270,
            Self::Deg90 => Self::Deg0,
            Self::Deg180 => Self::Deg90,
            Self::Deg270 => Self::Deg180,
        }
    }

    #[must_use]
    pub const fn is_identity(self) -> bool {
        matches!(self, Self::Deg0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ImageTransform {
    pub rotation: QuarterTurns,
    pub flip_horizontal: bool,
    pub flip_vertical: bool,
}

impl ImageTransform {
    #[must_use]
    pub const fn is_identity(self) -> bool {
        (self.rotation.is_identity() && !self.flip_horizontal && !self.flip_vertical)
            || (matches!(self.rotation, QuarterTurns::Deg180)
                && self.flip_horizontal
                && self.flip_vertical)
    }
}

#[must_use]
pub fn apply_transform(img: DynamicImage, transform: ImageTransform) -> DynamicImage {
    let (rotation, flip_h, flip_v) = if transform.flip_horizontal && transform.flip_vertical {
        (transform.rotation.rotate_cw().rotate_cw(), false, false)
    } else {
        (
            transform.rotation,
            transform.flip_horizontal,
            transform.flip_vertical,
        )
    };

    let mut out = match rotation {
        QuarterTurns::Deg0 => img,
        QuarterTurns::Deg90 => img.rotate90(),
        QuarterTurns::Deg180 => img.rotate180(),
        QuarterTurns::Deg270 => img.rotate270(),
    };
    if flip_h {
        out = out.fliph();
    }
    if flip_v {
        out = out.flipv();
    }
    out
}

#[cfg(test)]
mod tests {
    use image::{DynamicImage, Rgb, RgbImage};

    use super::{ImageTransform, QuarterTurns, apply_transform};

    #[test]
    fn quarter_turns_cycle_clockwise_and_counter_clockwise() {
        let start = QuarterTurns::Deg0;
        assert_eq!(start.rotate_cw(), QuarterTurns::Deg90);
        assert_eq!(start.rotate_cw().rotate_cw(), QuarterTurns::Deg180);
        assert_eq!(start.rotate_ccw(), QuarterTurns::Deg270);
        assert_eq!(start.rotate_ccw().rotate_cw(), QuarterTurns::Deg0);
    }

    #[test]
    fn apply_transform_rotates_and_flips_pixels_accurately() {
        let mut src = RgbImage::from_pixel(4, 2, Rgb([0, 0, 0]));
        src.put_pixel(0, 0, Rgb([255, 0, 0]));
        let img = DynamicImage::ImageRgb8(src);

        let rot90 = apply_transform(
            img.clone(),
            ImageTransform {
                rotation: QuarterTurns::Deg90,
                ..ImageTransform::default()
            },
        )
        .to_rgb8();
        assert_eq!(rot90.dimensions(), (2, 4));
        assert_eq!(rot90.get_pixel(1, 0).0, [255, 0, 0]);

        let flipped = apply_transform(
            img,
            ImageTransform {
                rotation: QuarterTurns::Deg0,
                flip_horizontal: true,
                flip_vertical: true,
            },
        )
        .to_rgb8();
        assert_eq!(flipped.dimensions(), (4, 2));
        assert_eq!(flipped.get_pixel(3, 1).0, [255, 0, 0]);

        let rot90_double_flip = ImageTransform {
            rotation: QuarterTurns::Deg90,
            flip_horizontal: true,
            flip_vertical: true,
        };
        let combined = apply_transform(
            DynamicImage::ImageRgb8(RgbImage::from_fn(4, 2, |x, y| {
                if x == 0 && y == 0 {
                    Rgb([255, 0, 0])
                } else {
                    Rgb([0, 0, 0])
                }
            })),
            rot90_double_flip,
        )
        .to_rgb8();
        assert_eq!(combined.dimensions(), (2, 4));
        assert_eq!(combined.get_pixel(0, 3).0, [255, 0, 0]);

        assert!(
            ImageTransform {
                rotation: QuarterTurns::Deg180,
                flip_horizontal: true,
                flip_vertical: true,
            }
            .is_identity()
        );
    }
}
