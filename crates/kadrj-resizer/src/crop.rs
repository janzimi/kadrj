//! Pixel-accurate rectangle cropping with bounds clamping.

use image::DynamicImage;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CropRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl CropRect {
    #[must_use]
    pub const fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    #[must_use]
    pub fn clamp_to_bounds(self, img_width: u32, img_height: u32) -> Option<Self> {
        if img_width == 0
            || img_height == 0
            || self.width == 0
            || self.height == 0
            || self.x >= img_width
            || self.y >= img_height
        {
            return None;
        }

        let max_width = img_width - self.x;
        let max_height = img_height - self.y;
        Some(Self {
            x: self.x,
            y: self.y,
            width: self.width.min(max_width),
            height: self.height.min(max_height),
        })
    }
}

#[must_use]
pub fn crop_image(img: &DynamicImage, rect: CropRect) -> Option<DynamicImage> {
    let clamped = rect.clamp_to_bounds(img.width(), img.height())?;
    Some(img.crop_imm(clamped.x, clamped.y, clamped.width, clamped.height))
}

#[cfg(test)]
mod tests {
    use image::{DynamicImage, Rgb, RgbImage};

    use super::{CropRect, crop_image};

    #[test]
    fn crop_image_extracts_exact_region_and_clamps_overflow() {
        let mut src = RgbImage::from_pixel(10, 8, Rgb([10, 20, 30]));
        src.put_pixel(3, 2, Rgb([250, 100, 50]));
        let img = DynamicImage::ImageRgb8(src);

        let cropped = crop_image(&img, CropRect::new(3, 2, 4, 3))
            .unwrap()
            .to_rgb8();
        assert_eq!(cropped.dimensions(), (4, 3));
        assert_eq!(cropped.get_pixel(0, 0).0, [250, 100, 50]);

        let clamped = crop_image(&img, CropRect::new(7, 5, 10, 10)).unwrap();
        assert_eq!((clamped.width(), clamped.height()), (3, 3));
    }

    #[test]
    fn crop_image_rejects_empty_or_out_of_bounds_rect() {
        let img = DynamicImage::ImageRgb8(RgbImage::new(10, 8));
        assert!(crop_image(&img, CropRect::new(0, 0, 0, 4)).is_none());
        assert!(crop_image(&img, CropRect::new(10, 0, 2, 2)).is_none());
        assert!(crop_image(&img, CropRect::new(0, 8, 2, 2)).is_none());
    }
}
