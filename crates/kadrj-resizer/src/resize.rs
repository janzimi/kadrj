//! SIMD image resizing helpers built on `fast_image_resize`.

use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{
    FilterType as FirFilterType, PixelType, ResizeAlg, ResizeOptions, Resizer,
};
use image::imageops::FilterType;
use image::{DynamicImage, GrayImage, RgbImage, RgbaImage};

use crate::settings::ResizeMode;

#[must_use]
pub fn compute_target_dimensions(
    w: u32,
    h: u32,
    target_size: u32,
    mode: ResizeMode,
    no_upscale: bool,
) -> (u32, u32) {
    if w == 0 || h == 0 {
        return (w, h);
    }
    let target = target_size.max(1);
    match mode {
        ResizeMode::Width => {
            if w == target || (no_upscale && w < target) {
                return (w, h);
            }
            let new_h = (((f64::from(target) / f64::from(w)) * f64::from(h)).round() as u32).max(1);
            (target, new_h)
        }
        ResizeMode::Height => {
            if h == target || (no_upscale && h < target) {
                return (w, h);
            }
            let new_w = (((f64::from(target) / f64::from(h)) * f64::from(w)).round() as u32).max(1);
            (new_w, target)
        }
        ResizeMode::MaxSide => {
            let long_side = w.max(h);
            if long_side == target || (no_upscale && long_side < target) {
                return (w, h);
            }
            if w >= h {
                let new_h =
                    (((f64::from(target) / f64::from(w)) * f64::from(h)).round() as u32).max(1);
                (target, new_h)
            } else {
                let new_w =
                    (((f64::from(target) / f64::from(h)) * f64::from(w)).round() as u32).max(1);
                (new_w, target)
            }
        }
    }
}

#[must_use]
pub fn resize_rgb_fast(img: &RgbImage, dst_w: u32, dst_h: u32) -> RgbImage {
    let (src_w, src_h) = img.dimensions();
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 || (src_w == dst_w && src_h == dst_h) {
        return img.clone();
    }
    if let Ok(src) = ImageRef::new(src_w, src_h, img.as_raw(), PixelType::U8x3) {
        let mut dst = Image::new(dst_w, dst_h, PixelType::U8x3);
        let mut resizer = Resizer::new();
        if resizer.resize(&src, &mut dst, None).is_ok()
            && let Some(out) = RgbImage::from_raw(dst_w, dst_h, dst.into_vec())
        {
            return out;
        }
    }
    image::imageops::resize(img, dst_w, dst_h, FilterType::Lanczos3)
}

#[must_use]
pub fn resize_rgba_fast(img: &RgbaImage, dst_w: u32, dst_h: u32) -> RgbaImage {
    let (src_w, src_h) = img.dimensions();
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 || (src_w == dst_w && src_h == dst_h) {
        return img.clone();
    }
    // fast_image_resize 6 applies mul_div_alpha automatically for U8x4 with default options.
    if let Ok(src) = ImageRef::new(src_w, src_h, img.as_raw(), PixelType::U8x4) {
        let mut dst = Image::new(dst_w, dst_h, PixelType::U8x4);
        let mut resizer = Resizer::new();
        if resizer.resize(&src, &mut dst, None).is_ok()
            && let Some(out) = RgbaImage::from_raw(dst_w, dst_h, dst.into_vec())
        {
            return out;
        }
    }
    image::imageops::resize(img, dst_w, dst_h, FilterType::Lanczos3)
}

#[must_use]
pub fn resize_rgba_raw(
    src_w: u32,
    src_h: u32,
    pixels: &[u8],
    dst_w: u32,
    dst_h: u32,
) -> Option<Vec<u8>> {
    let expected = (src_w as usize)
        .checked_mul(src_h as usize)
        .and_then(|count| count.checked_mul(4))?;
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 || pixels.len() < expected {
        return None;
    }
    if src_w == dst_w && src_h == dst_h {
        return Some(pixels[..expected].to_vec());
    }
    if let Ok(src) = ImageRef::new(src_w, src_h, &pixels[..expected], PixelType::U8x4) {
        let mut dst = Image::new(dst_w, dst_h, PixelType::U8x4);
        let mut resizer = Resizer::new();
        let options = ResizeOptions::new()
            .resize_alg(ResizeAlg::Convolution(FirFilterType::Box))
            .use_alpha(false);
        if resizer.resize(&src, &mut dst, Some(&options)).is_ok() {
            return Some(dst.into_vec());
        }
    }
    let img = RgbaImage::from_raw(src_w, src_h, pixels[..expected].to_vec())?;
    Some(image::imageops::resize(&img, dst_w, dst_h, FilterType::Triangle).into_raw())
}

#[must_use]
pub fn resize_gray_fast(img: &GrayImage, dst_w: u32, dst_h: u32) -> GrayImage {
    let (src_w, src_h) = img.dimensions();
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 || (src_w == dst_w && src_h == dst_h) {
        return img.clone();
    }
    if let Ok(src) = ImageRef::new(src_w, src_h, img.as_raw(), PixelType::U8) {
        let mut dst = Image::new(dst_w, dst_h, PixelType::U8);
        let mut resizer = Resizer::new();
        if resizer.resize(&src, &mut dst, None).is_ok()
            && let Some(out) = GrayImage::from_raw(dst_w, dst_h, dst.into_vec())
        {
            return out;
        }
    }
    image::imageops::resize(img, dst_w, dst_h, FilterType::Lanczos3)
}

#[must_use]
pub fn resize_to_target(
    img: DynamicImage,
    target_size: u32,
    mode: ResizeMode,
    no_upscale: bool,
) -> DynamicImage {
    let (w, h) = (img.width(), img.height());
    let (new_w, new_h) = compute_target_dimensions(w, h, target_size, mode, no_upscale);
    if new_w == w && new_h == h {
        return img;
    }
    if img.color().has_alpha() {
        let rgba = img.into_rgba8();
        DynamicImage::ImageRgba8(resize_rgba_fast(&rgba, new_w, new_h))
    } else {
        let rgb = img.into_rgb8();
        DynamicImage::ImageRgb8(resize_rgb_fast(&rgb, new_w, new_h))
    }
}

#[cfg(test)]
mod tests {
    use image::{GrayImage, Luma, Rgb, RgbImage, Rgba, RgbaImage};

    use crate::settings::ResizeMode;

    use super::{
        compute_target_dimensions, resize_gray_fast, resize_rgb_fast, resize_rgba_fast,
        resize_rgba_raw,
    };

    #[test]
    fn fast_resize_helpers_preserve_dimensions_and_colors() {
        let rgb = RgbImage::from_pixel(120, 60, Rgb([20, 140, 220]));
        let rgb_out = resize_rgb_fast(&rgb, 40, 20);
        assert_eq!(rgb_out.dimensions(), (40, 20));
        assert_eq!(rgb_out.get_pixel(20, 10).0, [20, 140, 220]);

        let rgba = RgbaImage::from_pixel(80, 80, Rgba([200, 50, 10, 128]));
        let alpha_out = resize_rgba_fast(&rgba, 32, 32);
        assert_eq!(alpha_out.dimensions(), (32, 32));
        let px = alpha_out.get_pixel(16, 16).0;
        assert!(px[0].abs_diff(200) <= 1);
        assert!(px[1].abs_diff(50) <= 1);
        assert!(px[2].abs_diff(10) <= 1);
        assert_eq!(px[3], 128);

        let gray = GrayImage::from_pixel(90, 45, Luma([180]));
        let gray_out = resize_gray_fast(&gray, 30, 15);
        assert_eq!(gray_out.dimensions(), (30, 15));
        assert_eq!(gray_out.get_pixel(15, 7).0, [180]);
    }

    #[test]
    fn resize_rgba_fast_avoids_dark_fringe_on_transparent_edges() {
        let mut rgba = RgbaImage::new(64, 32);
        for (x, _, px) in rgba.enumerate_pixels_mut() {
            *px = if x < 32 {
                Rgba([0, 0, 0, 0])
            } else {
                Rgba([255, 0, 0, 255])
            };
        }

        let resized = resize_rgba_fast(&rgba, 31, 16);
        let mut saw_partial = false;
        for px in resized.pixels() {
            if px[3] > 20 && px[3] < 235 {
                saw_partial = true;
                assert!(px[0] >= 240, "expected bright red edge, got {:?}", px.0);
                assert!(px[1] <= 10 && px[2] <= 10);
            }
        }
        assert!(saw_partial);
    }

    #[test]
    fn compute_target_dimensions_handles_width_max_side_and_upscale() {
        assert_eq!(
            compute_target_dimensions(400, 200, 200, ResizeMode::Width, true),
            (200, 100)
        );
        assert_eq!(
            compute_target_dimensions(400, 200, 1024, ResizeMode::Width, true),
            (400, 200)
        );
        assert_eq!(
            compute_target_dimensions(800, 400, 200, ResizeMode::Height, true),
            (400, 200)
        );
        assert_eq!(
            compute_target_dimensions(800, 400, 600, ResizeMode::Height, true),
            (800, 400)
        );
        assert_eq!(
            compute_target_dimensions(800, 400, 600, ResizeMode::Height, false),
            (1200, 600)
        );
        assert_eq!(
            compute_target_dimensions(400, 800, 500, ResizeMode::MaxSide, true),
            (250, 500)
        );
        assert_eq!(
            compute_target_dimensions(800, 400, 500, ResizeMode::MaxSide, true),
            (500, 250)
        );
        assert_eq!(
            compute_target_dimensions(400, 800, 1000, ResizeMode::MaxSide, false),
            (500, 1000)
        );
    }

    #[test]
    fn fast_resize_helpers_ignore_zero_dimensions() {
        let rgb = RgbImage::from_pixel(16, 12, Rgb([10, 20, 30]));
        assert_eq!(resize_rgb_fast(&rgb, 0, 12).dimensions(), (16, 12));

        let rgba = RgbaImage::from_pixel(16, 12, Rgba([10, 20, 30, 255]));
        assert_eq!(resize_rgba_fast(&rgba, 16, 0).dimensions(), (16, 12));

        let gray = GrayImage::from_pixel(16, 12, Luma([100]));
        assert_eq!(resize_gray_fast(&gray, 0, 0).dimensions(), (16, 12));
    }

    #[test]
    fn resize_rgba_raw_preserves_thin_document_strokes_and_rejects_bad_input() {
        let mut page = vec![255u8; 64 * 64 * 4];
        for x in 0..64 {
            let idx = (20 * 64 + x) * 4;
            page[idx] = 0;
            page[idx + 1] = 0;
            page[idx + 2] = 0;
            page[idx + 3] = 255;
        }
        let scaled = resize_rgba_raw(64, 64, &page, 16, 16).expect("SIMD downscale should succeed");
        assert_eq!(scaled.len(), 16 * 16 * 4);
        let saw_dark_stroke = scaled
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[0] < 220 && px[3] == 255);
        assert!(saw_dark_stroke);
        assert!(resize_rgba_raw(64, 64, &page[..16], 16, 16).is_none());
    }
}
