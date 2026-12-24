//! Arbitrary-angle horizon straightening (`-45°..+45°`) with bicubic (Catmull-Rom)
//! resampling and automatic empty-corner cropping.

use image::{DynamicImage, RgbaImage};
use rayon::prelude::*;

pub const MIN_HORIZON_DEGREES: f32 = -45.0;
pub const MAX_HORIZON_DEGREES: f32 = 45.0;
pub const HORIZON_STEP_DEGREES: f32 = 0.1;
const ZERO_ANGLE_EPSILON: f32 = 1e-4;

#[must_use]
pub fn clamp_horizon_degrees(degrees: f32) -> f32 {
    if !degrees.is_finite() {
        return 0.0;
    }
    degrees.clamp(MIN_HORIZON_DEGREES, MAX_HORIZON_DEGREES)
}

#[must_use]
pub fn inscribed_crop_dimensions(width: u32, height: u32, degrees: f32) -> (u32, u32) {
    if width == 0 || height == 0 {
        return (width, height);
    }
    let clamped = clamp_horizon_degrees(degrees);
    if clamped.abs() < ZERO_ANGLE_EPSILON {
        return (width, height);
    }
    let rad = f64::from(clamped.abs()).to_radians();
    let (sin_a, cos_a) = rad.sin_cos();
    let w = f64::from(width);
    let h = f64::from(height);
    let scale_w = w / (w * cos_a + h * sin_a);
    let scale_h = h / (w * sin_a + h * cos_a);
    let scale = scale_w.min(scale_h).clamp(0.0, 1.0);
    let crop_w = ((w * scale).floor() as u32).clamp(1, width);
    let crop_h = ((h * scale).floor() as u32).clamp(1, height);
    (crop_w, crop_h)
}

#[must_use]
pub fn rotated_bounding_dimensions(width: u32, height: u32, degrees: f32) -> (u32, u32) {
    if width == 0 || height == 0 {
        return (width, height);
    }
    let clamped = clamp_horizon_degrees(degrees);
    if clamped.abs() < ZERO_ANGLE_EPSILON {
        return (width, height);
    }
    let rad = f64::from(clamped.abs()).to_radians();
    let (sin_a, cos_a) = rad.sin_cos();
    let w = f64::from(width);
    let h = f64::from(height);
    let out_w = ((w * cos_a + h * sin_a).ceil() as u32).max(1);
    let out_h = ((w * sin_a + h * cos_a).ceil() as u32).max(1);
    (out_w, out_h)
}

fn catmull_rom_weight(dist: f32) -> f32 {
    let x = dist.abs();
    if x < 1.0 {
        (1.5 * x - 2.5) * x * x + 1.0
    } else if x < 2.0 {
        ((-0.5 * x + 2.5) * x - 4.0) * x + 2.0
    } else {
        0.0
    }
}

fn fetch_rgba(raw: &[u8], width: i32, height: i32, x: i32, y: i32, clamp_edges: bool) -> [f32; 4] {
    let (px, py) = if clamp_edges {
        (x.clamp(0, width - 1), y.clamp(0, height - 1))
    } else if x < 0 || y < 0 || x >= width || y >= height {
        return [0.0; 4];
    } else {
        (x, y)
    };
    let idx = ((py as usize) * (width as usize) + (px as usize)) * 4;
    [
        f32::from(raw[idx]),
        f32::from(raw[idx + 1]),
        f32::from(raw[idx + 2]),
        f32::from(raw[idx + 3]),
    ]
}

fn sample_rgba_bicubic(
    raw: &[u8],
    width: i32,
    height: i32,
    orig_x: f32,
    orig_y: f32,
    clamp_edges: bool,
) -> [u8; 4] {
    if !clamp_edges
        && (orig_x < -0.5
            || orig_y < -0.5
            || orig_x > (width - 1) as f32 + 0.5
            || orig_y > (height - 1) as f32 + 0.5)
    {
        return [0, 0, 0, 0];
    }

    let base_x = orig_x.floor() as i32;
    let base_y = orig_y.floor() as i32;
    let frac_x = orig_x - base_x as f32;
    let frac_y = orig_y - base_y as f32;

    let wx = [
        catmull_rom_weight(frac_x + 1.0),
        catmull_rom_weight(frac_x),
        catmull_rom_weight(1.0 - frac_x),
        catmull_rom_weight(2.0 - frac_x),
    ];
    let wy = [
        catmull_rom_weight(frac_y + 1.0),
        catmull_rom_weight(frac_y),
        catmull_rom_weight(1.0 - frac_y),
        catmull_rom_weight(2.0 - frac_y),
    ];

    let mut acc_r = 0.0f32;
    let mut acc_g = 0.0f32;
    let mut acc_b = 0.0f32;
    let mut acc_a = 0.0f32;

    for (ky, &weight_y) in wy.iter().enumerate() {
        let sample_y = base_y + (ky as i32) - 1;
        for (kx, &weight_x) in wx.iter().enumerate() {
            let weight = weight_x * weight_y;
            let px = fetch_rgba(
                raw,
                width,
                height,
                base_x + (kx as i32) - 1,
                sample_y,
                clamp_edges,
            );
            let alpha_norm = px[3] / 255.0;
            acc_r += px[0] * alpha_norm * weight;
            acc_g += px[1] * alpha_norm * weight;
            acc_b += px[2] * alpha_norm * weight;
            acc_a += px[3] * weight;
        }
    }

    let out_a = acc_a.clamp(0.0, 255.0);
    if out_a <= 0.5 {
        return [0, 0, 0, 0];
    }
    let inv_alpha = 255.0 / out_a;
    [
        (acc_r * inv_alpha).clamp(0.0, 255.0).round() as u8,
        (acc_g * inv_alpha).clamp(0.0, 255.0).round() as u8,
        (acc_b * inv_alpha).clamp(0.0, 255.0).round() as u8,
        out_a.round() as u8,
    ]
}

#[must_use]
pub fn rotate_rgba_horizon(src: &RgbaImage, degrees: f32, auto_crop: bool) -> RgbaImage {
    let (src_w, src_h) = src.dimensions();
    if src_w == 0 || src_h == 0 {
        return src.clone();
    }
    let clamped = clamp_horizon_degrees(degrees);
    if clamped.abs() < ZERO_ANGLE_EPSILON {
        return src.clone();
    }

    let (out_w, out_h) = if auto_crop {
        inscribed_crop_dimensions(src_w, src_h, clamped)
    } else {
        rotated_bounding_dimensions(src_w, src_h, clamped)
    };

    let rad = f64::from(clamped).to_radians();
    let (sin_t, cos_t) = rad.sin_cos();
    let sin_f = sin_t as f32;
    let cos_f = cos_t as f32;

    let src_center = ((src_w - 1) as f32 * 0.5, (src_h - 1) as f32 * 0.5);
    let dst_center = ((out_w - 1) as f32 * 0.5, (out_h - 1) as f32 * 0.5);

    let raw_src = src.as_raw();
    let src_bounds = (src_w as i32, src_h as i32);
    let row_bytes = (out_w as usize) * 4;
    let mut out_raw = vec![0u8; row_bytes * (out_h as usize)];

    out_raw
        .par_chunks_mut(row_bytes)
        .enumerate()
        .for_each(|(row_idx, row_slice)| {
            let rel_y = row_idx as f32 - dst_center.1;
            for col_idx in 0..(out_w as usize) {
                let rel_x = col_idx as f32 - dst_center.0;
                // Inverse CW rotation maps output (rel_x, rel_y) back into source coordinates.
                let orig_x = rel_x * cos_f + rel_y * sin_f + src_center.0;
                let orig_y = -rel_x * sin_f + rel_y * cos_f + src_center.1;
                let px = sample_rgba_bicubic(
                    raw_src,
                    src_bounds.0,
                    src_bounds.1,
                    orig_x,
                    orig_y,
                    auto_crop,
                );
                let offset = col_idx * 4;
                row_slice[offset..offset + 4].copy_from_slice(&px);
            }
        });

    RgbaImage::from_raw(out_w, out_h, out_raw).unwrap_or_else(|| src.clone())
}

#[must_use]
pub fn rotate_horizon(img: &DynamicImage, degrees: f32, auto_crop: bool) -> DynamicImage {
    let clamped = clamp_horizon_degrees(degrees);
    if clamped.abs() < ZERO_ANGLE_EPSILON {
        return img.clone();
    }
    let rgba = img.to_rgba8();
    let rotated = rotate_rgba_horizon(&rgba, clamped, auto_crop);
    if auto_crop && !img.color().has_alpha() {
        DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(rotated).into_rgb8())
    } else {
        DynamicImage::ImageRgba8(rotated)
    }
}

#[cfg(test)]
mod tests {
    use image::{DynamicImage, Rgb, RgbImage, Rgba, RgbaImage};

    use super::{
        MAX_HORIZON_DEGREES, MIN_HORIZON_DEGREES, clamp_horizon_degrees, inscribed_crop_dimensions,
        rotate_horizon, rotate_rgba_horizon, rotated_bounding_dimensions,
    };

    #[test]
    fn clamp_horizon_degrees_handles_limits_and_non_finite() {
        assert!((clamp_horizon_degrees(f32::NAN) - 0.0).abs() < 1e-6);
        assert!((clamp_horizon_degrees(f32::INFINITY) - 0.0).abs() < 1e-6);
        assert!((clamp_horizon_degrees(-90.0) - MIN_HORIZON_DEGREES).abs() < 1e-6);
        assert!((clamp_horizon_degrees(90.0) - MAX_HORIZON_DEGREES).abs() < 1e-6);
        assert!((clamp_horizon_degrees(12.3) - 12.3).abs() < 1e-6);
    }

    #[test]
    fn auto_crop_produces_opaque_inscribed_frame_and_preserves_color() {
        let src = RgbaImage::from_pixel(200, 100, Rgba([40, 150, 220, 255]));
        for angle in [-45.0f32, -12.5, 5.2, 45.0] {
            let (exp_w, exp_h) = inscribed_crop_dimensions(200, 100, angle);
            let cropped = rotate_rgba_horizon(&src, angle, true);
            assert_eq!(cropped.dimensions(), (exp_w, exp_h));
            assert!(exp_w < 200 && exp_h < 100);
            for px in cropped.pixels() {
                assert_eq!(px.0[3], 255, "empty corner leaked at angle {angle}");
                assert!(px.0[0].abs_diff(40) <= 1);
                assert!(px.0[1].abs_diff(150) <= 1);
                assert!(px.0[2].abs_diff(220) <= 1);
            }
        }
    }

    #[test]
    fn clockwise_rotation_without_autocrop_expands_canvas_with_transparent_corners() {
        let mut src = RgbaImage::from_pixel(80, 40, Rgba([20, 20, 20, 255]));
        for y in 0..20 {
            for x in 40..80 {
                src.put_pixel(x, y, Rgba([240, 30, 30, 255]));
            }
        }
        let (exp_w, exp_h) = rotated_bounding_dimensions(80, 40, 30.0);
        let rotated = rotate_rgba_horizon(&src, 30.0, false);
        assert_eq!(rotated.dimensions(), (exp_w, exp_h));
        assert!(exp_w > 80 && exp_h > 40);
        assert_eq!(rotated.get_pixel(0, 0).0[3], 0);
        // Original top-right red block rotates clockwise downward-right.
        let sample = rotated.get_pixel(exp_w * 3 / 4, exp_h / 2).0;
        assert!(sample[0] > 180 && sample[3] == 255);
    }

    #[test]
    fn zero_angle_returns_exact_unchanged_image() {
        let src = DynamicImage::ImageRgb8(RgbImage::from_pixel(32, 24, Rgb([10, 80, 190])));
        let out = rotate_horizon(&src, 0.0, true);
        assert_eq!(out.to_rgb8(), src.to_rgb8());
    }
}
