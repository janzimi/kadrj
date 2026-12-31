//! PDF page metrics, paper format labels, and `RGBA` page rendering via PDFium.

use std::path::{Path, PathBuf};

use bytes::Bytes;
use kadrj_platform::PdfReadingMode;
use pdfium_render::prelude::{
    PdfColor, PdfDocument, PdfPageIndex, PdfRenderConfig, Pdfium, Pixels,
};

use crate::outline::{PdfOutlineItem, collect_document_outline, has_navigable_outline};
use crate::runtime::{
    PdfError, load_pdfium, map_open_error, parse_pdf_header_version, read_pdf_bytes,
};

pub const POINTS_PER_INCH: f32 = 72.0;
pub const SCREEN_BASE_DPI: f32 = 96.0;
pub const MIN_RENDER_DIM: u32 = 16;
pub const MAX_RENDER_DIM: u32 = 8192;
pub const MAX_REGION_DIM: u32 = 2048;
const MAX_REGION_FULL_SIDE: u32 = 4096;
pub const DEFAULT_THUMB_WIDTH: u32 = 128;
const MM_PER_INCH: f32 = 25.4;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PdfPageMetric {
    pub index: usize,
    pub width_pt: f32,
    pub height_pt: f32,
}

impl PdfPageMetric {
    #[must_use]
    pub fn sanitized(index: usize, width_pt: f32, height_pt: f32) -> Self {
        let width = if width_pt.is_finite() && width_pt > 1.0 {
            width_pt
        } else {
            595.0
        };
        let height = if height_pt.is_finite() && height_pt > 1.0 {
            height_pt
        } else {
            842.0
        };
        Self {
            index,
            width_pt: width,
            height_pt: height,
        }
    }

    #[must_use]
    pub fn logical_size_at_zoom(self, zoom: f32) -> (f32, f32) {
        let safe_zoom = if zoom.is_finite() && zoom > 0.01 {
            zoom
        } else {
            1.0
        };
        let factor = (SCREEN_BASE_DPI / POINTS_PER_INCH) * safe_zoom;
        (
            (self.width_pt * factor).max(1.0),
            (self.height_pt * factor).max(1.0),
        )
    }

    #[must_use]
    pub fn render_width_for_zoom(self, zoom: f32, dpi_scale: f32) -> u32 {
        let scale = if dpi_scale.is_finite() && dpi_scale > 0.25 {
            dpi_scale
        } else {
            1.0
        };
        let (logical_w, _) = self.logical_size_at_zoom(zoom);
        let mut target_w = (logical_w * scale).round() as u32;
        target_w = target_w.clamp(MIN_RENDER_DIM, MAX_RENDER_DIM);

        let ratio = f64::from(self.height_pt) / f64::from(self.width_pt.max(1.0));
        let est_h = f64::from(target_w) * ratio;
        if est_h > f64::from(MAX_RENDER_DIM) {
            target_w = (f64::from(MAX_RENDER_DIM) / ratio).floor().max(1.0) as u32;
        }
        target_w.clamp(MIN_RENDER_DIM, MAX_RENDER_DIM)
    }

    #[must_use]
    pub fn paper_size_mm(self) -> (u32, u32) {
        let w_mm = ((self.width_pt * MM_PER_INCH) / POINTS_PER_INCH).round() as u32;
        let h_mm = ((self.height_pt * MM_PER_INCH) / POINTS_PER_INCH).round() as u32;
        (w_mm.max(1), h_mm.max(1))
    }

    #[must_use]
    pub fn paper_label(self) -> String {
        let (w_mm, h_mm) = self.paper_size_mm();
        let (short, long) = if w_mm <= h_mm {
            (w_mm, h_mm)
        } else {
            (h_mm, w_mm)
        };
        let near = |a: u32, b: u32| a.abs_diff(b) <= 3;

        let standard = if near(short, 210) && near(long, 297) {
            Some("A4")
        } else if near(short, 297) && near(long, 420) {
            Some("A3")
        } else if near(short, 148) && near(long, 210) {
            Some("A5")
        } else if near(short, 216) && near(long, 279) {
            Some("Letter")
        } else if near(short, 216) && near(long, 356) {
            Some("Legal")
        } else {
            None
        };

        match standard {
            Some(name) => format!("{name} ({w_mm} × {h_mm} mm)"),
            None => format!("{w_mm} × {h_mm} mm"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PdfDocumentInfo {
    pub path: PathBuf,
    pub pdf_version: Option<String>,
    pub page_count: usize,
    pub pages: Vec<PdfPageMetric>,
    pub outline: Vec<PdfOutlineItem>,
    pub file_size_bytes: u64,
}

impl PdfDocumentInfo {
    #[must_use]
    pub fn primary_paper_label(&self) -> Option<String> {
        self.pages.first().map(|page| page.paper_label())
    }

    #[must_use]
    pub fn has_outline(&self) -> bool {
        has_navigable_outline(&self.outline)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfRgbaPage {
    pub page_index: usize,
    pub width: u32,
    pub height: u32,
    pub pixels: Bytes,
}

impl PdfRgbaPage {
    #[must_use]
    pub fn estimated_bytes(&self) -> usize {
        self.pixels.len().max(1)
    }

    pub fn apply_reading_mode(&mut self, mode: PdfReadingMode) {
        if mode == PdfReadingMode::Paper {
            return;
        }
        let mut owned = Vec::from(std::mem::take(&mut self.pixels));
        apply_reading_mode_rgba(&mut owned, mode);
        self.pixels = Bytes::from(owned);
    }
}

pub fn pack_rgba_bitmap(
    page_index: usize,
    width: usize,
    height: usize,
    raw: Vec<u8>,
) -> Result<PdfRgbaPage, PdfError> {
    if width == 0 || height == 0 {
        return Err(PdfError::RenderFailed(
            "PDF bitmap rendered to zero dimensions".to_string(),
        ));
    }
    let width_u32 = u32::try_from(width)
        .map_err(|_| PdfError::RenderFailed("PDF bitmap width exceeds u32".to_string()))?;
    let height_u32 = u32::try_from(height)
        .map_err(|_| PdfError::RenderFailed("PDF bitmap height exceeds u32".to_string()))?;

    let row_bytes = width
        .checked_mul(4)
        .ok_or_else(|| PdfError::RenderFailed("PDF bitmap row size overflow".to_string()))?;
    if !raw.len().is_multiple_of(height) {
        return Err(PdfError::RenderFailed(
            "PDF bitmap buffer size is not divisible by height".to_string(),
        ));
    }
    let stride = raw.len() / height;
    if stride < row_bytes {
        return Err(PdfError::RenderFailed(
            "PDF bitmap stride is smaller than row width".to_string(),
        ));
    }

    let packed_len = row_bytes
        .checked_mul(height)
        .ok_or_else(|| PdfError::RenderFailed("PDF RGBA buffer size overflow".to_string()))?;
    let pixels = if stride == row_bytes {
        raw
    } else {
        let mut out = Vec::with_capacity(packed_len);
        for row_idx in 0..height {
            let start = row_idx * stride;
            out.extend_from_slice(&raw[start..start + row_bytes]);
        }
        out
    };

    Ok(PdfRgbaPage {
        page_index,
        width: width_u32,
        height: height_u32,
        pixels: Bytes::from(pixels),
    })
}

pub fn apply_reading_mode_rgba(pixels: &mut [u8], mode: PdfReadingMode) {
    match mode {
        PdfReadingMode::Paper => {}
        PdfReadingMode::Sepia => {
            for px in pixels.as_chunks_mut::<4>().0 {
                px[0] = (34 + (u16::from(px[0]) * 210 + 127) / 255) as u8;
                px[1] = (28 + (u16::from(px[1]) * 208 + 127) / 255) as u8;
                px[2] = (20 + (u16::from(px[2]) * 196 + 127) / 255) as u8;
            }
        }
        PdfReadingMode::Night => {
            for px in pixels.as_chunks_mut::<4>().0 {
                let red = i32::from(px[0]);
                let green = i32::from(px[1]);
                let blue = i32::from(px[2]);
                let delta = 255 - (red.max(green).max(blue) + red.min(green).min(blue));
                let inv_red = (red + delta).clamp(0, 255);
                let inv_green = (green + delta).clamp(0, 255);
                let inv_blue = (blue + delta).clamp(0, 255);
                px[0] = (30 + (inv_red * 194 + 127) / 255) as u8;
                px[1] = (31 + (inv_green * 195 + 127) / 255) as u8;
                px[2] = (34 + (inv_blue * 196 + 127) / 255) as u8;
            }
        }
    }
}

pub fn collect_document_info(
    document: &PdfDocument<'_>,
    path: &Path,
    bytes: &[u8],
) -> Result<PdfDocumentInfo, PdfError> {
    let page_count = usize::from(document.pages().len());
    if page_count == 0 {
        return Err(PdfError::InvalidDocument(
            "PDF contains no pages".to_string(),
        ));
    }

    let mut pages = Vec::with_capacity(page_count);
    for (index, page) in document.pages().iter().enumerate() {
        pages.push(PdfPageMetric::sanitized(
            index,
            page.width().value,
            page.height().value,
        ));
    }

    let outline = collect_document_outline(document);

    Ok(PdfDocumentInfo {
        path: path.to_path_buf(),
        pdf_version: parse_pdf_header_version(bytes),
        page_count,
        pages,
        outline,
        file_size_bytes: bytes.len() as u64,
    })
}

fn render_page_with_config(
    document: &PdfDocument<'_>,
    page_index: usize,
    config: &PdfRenderConfig,
) -> Result<PdfRgbaPage, PdfError> {
    let total = usize::from(document.pages().len());
    let index_u16 = PdfPageIndex::try_from(page_index).map_err(|_| PdfError::PageOutOfBounds {
        index: page_index,
        total,
    })?;
    let page = document
        .pages()
        .get(index_u16)
        .map_err(|_| PdfError::PageOutOfBounds {
            index: page_index,
            total,
        })?;

    let bitmap = page
        .render_with_config(config)
        .map_err(|err| PdfError::RenderFailed(format!("page {}: {err}", page_index + 1)))?;

    let width = usize::try_from(bitmap.width())
        .map_err(|_| PdfError::RenderFailed("invalid PDF bitmap width".to_string()))?;
    let height = usize::try_from(bitmap.height())
        .map_err(|_| PdfError::RenderFailed("invalid PDF bitmap height".to_string()))?;
    let raw = bitmap.as_rgba_bytes();

    pack_rgba_bitmap(page_index, width, height, raw)
}

pub fn render_page_rgba(
    document: &PdfDocument<'_>,
    page_index: usize,
    target_width: u32,
) -> Result<PdfRgbaPage, PdfError> {
    let clamped_w = target_width.clamp(MIN_RENDER_DIM, MAX_RENDER_DIM);
    // PdfRenderConfig::new() enables FPDF_REVERSE_BYTE_ORDER; bitmap buffer is already RGBA.
    let config = PdfRenderConfig::new()
        .set_target_width(clamped_w as Pixels)
        .set_maximum_height(MAX_RENDER_DIM as Pixels)
        .set_clear_color(PdfColor::WHITE);
    render_page_with_config(document, page_index, &config)
}

pub fn render_page_rgba_sized(
    document: &PdfDocument<'_>,
    page_index: usize,
    width: u32,
    height: u32,
) -> Result<PdfRgbaPage, PdfError> {
    let clamped_w = width.clamp(MIN_RENDER_DIM, MAX_RENDER_DIM);
    let clamped_h = height.clamp(MIN_RENDER_DIM, MAX_RENDER_DIM);
    // PdfRenderConfig::new() enables FPDF_REVERSE_BYTE_ORDER; bitmap buffer is already RGBA.
    let config = PdfRenderConfig::new()
        .set_fixed_size(clamped_w as Pixels, clamped_h as Pixels)
        .set_clear_color(PdfColor::WHITE);
    render_page_with_config(document, page_index, &config)
}

#[must_use]
pub fn compute_region_transform(
    page_width_pt: f32,
    page_height_pt: f32,
    region_uv: [f32; 4],
    out_width: u32,
    out_height: u32,
) -> (f32, f32, f32, f32) {
    let uv_left = region_uv[0].clamp(0.0, 1.0);
    let uv_top = region_uv[1].clamp(0.0, 1.0);
    let uv_right = region_uv[2].clamp(uv_left, 1.0);
    let uv_bottom = region_uv[3].clamp(uv_top, 1.0);
    let span_u = (uv_right - uv_left).max(1e-5);
    let span_v = (uv_bottom - uv_top).max(1e-5);
    let safe_w = page_width_pt.max(1.0);
    let safe_h = page_height_pt.max(1.0);
    let scale_x = (out_width as f32) / (span_u * safe_w);
    let scale_y = (out_height as f32) / (span_v * safe_h);
    let offset_x = -(uv_left * safe_w) * scale_x;
    let offset_y = -(uv_top * safe_h) * scale_y;
    (scale_x, scale_y, offset_x, offset_y)
}

pub fn crop_rgba_region(page: &PdfRgbaPage, region_uv: [f32; 4]) -> Result<PdfRgbaPage, PdfError> {
    let full_w = page.width as usize;
    let full_h = page.height as usize;
    if full_w == 0
        || full_h == 0
        || page.pixels.len() < full_w.saturating_mul(full_h).saturating_mul(4)
    {
        return Err(PdfError::RenderFailed(
            "PDF page buffer is too small for region crop".to_string(),
        ));
    }
    let uv_left = region_uv[0].clamp(0.0, 1.0);
    let uv_top = region_uv[1].clamp(0.0, 1.0);
    let uv_right = region_uv[2].clamp(uv_left, 1.0);
    let uv_bottom = region_uv[3].clamp(uv_top, 1.0);
    let x0 = ((uv_left * full_w as f32).floor() as usize).min(full_w - 1);
    let y0 = ((uv_top * full_h as f32).floor() as usize).min(full_h - 1);
    let x1 = ((uv_right * full_w as f32).ceil() as usize).clamp(x0 + 1, full_w);
    let y1 = ((uv_bottom * full_h as f32).ceil() as usize).clamp(y0 + 1, full_h);
    let crop_w = x1 - x0;
    let crop_h = y1 - y0;
    let src_row_bytes = full_w * 4;
    let dst_row_bytes = crop_w * 4;
    let mut pixels = Vec::with_capacity(dst_row_bytes * crop_h);
    for row_idx in y0..y1 {
        let start = row_idx * src_row_bytes + x0 * 4;
        pixels.extend_from_slice(&page.pixels[start..start + dst_row_bytes]);
    }
    let width = u32::try_from(crop_w)
        .map_err(|_| PdfError::RenderFailed("PDF crop width exceeds u32".to_string()))?;
    let height = u32::try_from(crop_h)
        .map_err(|_| PdfError::RenderFailed("PDF crop height exceeds u32".to_string()))?;
    Ok(PdfRgbaPage {
        page_index: page.page_index,
        width,
        height,
        pixels: Bytes::from(pixels),
    })
}

pub fn render_page_region_rgba(
    document: &PdfDocument<'_>,
    page_index: usize,
    region_uv: [f32; 4],
    out_width: u32,
    out_height: u32,
) -> Result<PdfRgbaPage, PdfError> {
    let total = usize::from(document.pages().len());
    let index_u16 = PdfPageIndex::try_from(page_index).map_err(|_| PdfError::PageOutOfBounds {
        index: page_index,
        total,
    })?;
    let page = document
        .pages()
        .get(index_u16)
        .map_err(|_| PdfError::PageOutOfBounds {
            index: page_index,
            total,
        })?;

    let target_w = out_width.clamp(MIN_RENDER_DIM, MAX_REGION_DIM);
    let target_h = out_height.clamp(MIN_RENDER_DIM, MAX_REGION_DIM);
    let uv_left = region_uv[0].clamp(0.0, 1.0);
    let uv_top = region_uv[1].clamp(0.0, 1.0);
    let uv_right = region_uv[2].clamp(uv_left, 1.0);
    let uv_bottom = region_uv[3].clamp(uv_top, 1.0);
    let span_u = (uv_right - uv_left).max(1e-5);
    let span_v = (uv_bottom - uv_top).max(1e-5);
    let desired_full_w = ((target_w as f32) / span_u)
        .round()
        .max(MIN_RENDER_DIM as f32);
    let desired_full_h = ((target_h as f32) / span_v)
        .round()
        .max(MIN_RENDER_DIM as f32);
    let cap = (MAX_REGION_FULL_SIDE as f32 / desired_full_w)
        .min(MAX_REGION_FULL_SIDE as f32 / desired_full_h)
        .min(1.0);
    let render_w =
        ((desired_full_w * cap).round() as u32).clamp(MIN_RENDER_DIM, MAX_REGION_FULL_SIDE);

    // PdfRenderConfig::new() enables FPDF_REVERSE_BYTE_ORDER and form/annotation rendering.
    let config = PdfRenderConfig::new()
        .set_target_width(render_w as Pixels)
        .set_maximum_height(MAX_REGION_FULL_SIDE as Pixels)
        .set_clear_color(PdfColor::WHITE);

    let bitmap = page
        .render_with_config(&config)
        .map_err(|err| PdfError::RenderFailed(format!("page {} region: {err}", page_index + 1)))?;

    let width = usize::try_from(bitmap.width())
        .map_err(|_| PdfError::RenderFailed("invalid PDF region bitmap width".to_string()))?;
    let height = usize::try_from(bitmap.height())
        .map_err(|_| PdfError::RenderFailed("invalid PDF region bitmap height".to_string()))?;
    let raw = bitmap.as_rgba_bytes();
    let full_page = pack_rgba_bitmap(page_index, width, height, raw)?;
    crop_rgba_region(&full_page, region_uv)
}

pub fn inspect_pdf_with_pdfium(pdfium: &Pdfium, path: &Path) -> Result<PdfDocumentInfo, PdfError> {
    let bytes = read_pdf_bytes(path)?;
    let document = pdfium
        .load_pdf_from_byte_slice(&bytes, None)
        .map_err(|err| map_open_error(&err))?;
    collect_document_info(&document, path, &bytes)
}

pub fn inspect_pdf_file(path: &Path) -> Result<PdfDocumentInfo, PdfError> {
    let pdfium = load_pdfium()?;
    inspect_pdf_with_pdfium(&pdfium, path)
}

#[cfg(test)]
mod tests {
    use bytes::Bytes;
    use kadrj_platform::PdfReadingMode;

    use super::{
        MAX_RENDER_DIM, PdfPageMetric, apply_reading_mode_rgba, compute_region_transform,
        crop_rgba_region, pack_rgba_bitmap,
    };

    #[test]
    fn page_metric_computes_paper_labels_and_capped_render_widths() {
        let a4 = PdfPageMetric::sanitized(0, 595.28, 841.89);
        assert_eq!(a4.paper_size_mm(), (210, 297));
        assert_eq!(a4.paper_label(), "A4 (210 × 297 mm)");

        let letter_landscape = PdfPageMetric::sanitized(1, 792.0, 612.0);
        assert_eq!(letter_landscape.paper_label(), "Letter (279 × 216 mm)");

        let tall = PdfPageMetric::sanitized(2, 100.0, 2000.0);
        let render_w = tall.render_width_for_zoom(2.0, 2.0);
        assert!(f64::from(render_w) * 20.0 <= f64::from(MAX_RENDER_DIM) + 1.0);
    }

    #[test]
    fn pack_rgba_bitmap_preserves_rgba_order_and_strips_stride_padding() {
        // 2x2 RGBA image with 4 extra padding bytes per row (stride = 12).
        let raw: Vec<u8> = vec![
            10, 20, 30, 255, 40, 50, 60, 255, 0, 0, 0, 0, 70, 80, 90, 255, 100, 110, 120, 255, 0,
            0, 0, 0,
        ];
        let page = pack_rgba_bitmap(0, 2, 2, raw).unwrap();
        assert_eq!((page.width, page.height), (2, 2));
        assert_eq!(
            page.pixels.as_ref(),
            vec![
                10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 100, 110, 120, 255
            ]
        );
    }

    #[test]
    fn region_transform_maps_region_corners_into_output_bitmap() {
        let (sx, sy, tx, ty) =
            compute_region_transform(600.0, 800.0, [0.25, 0.5, 0.75, 1.0], 900, 1200);
        let top_left_x = 0.25 * 600.0 * sx + tx;
        let top_left_y = 0.5 * 800.0 * sy + ty;
        let bottom_right_x = 0.75 * 600.0 * sx + tx;
        let bottom_right_y = 1.0 * 800.0 * sy + ty;
        assert!(top_left_x.abs() < 1e-3);
        assert!(top_left_y.abs() < 1e-3);
        assert!((bottom_right_x - 900.0).abs() < 1e-3);
        assert!((bottom_right_y - 1200.0).abs() < 1e-3);
    }

    #[test]
    fn crop_rgba_region_extracts_exact_subrect() {
        let page = super::PdfRgbaPage {
            page_index: 0,
            width: 4,
            height: 2,
            pixels: Bytes::from((0u8..32).collect::<Vec<u8>>()),
        };
        let cropped = crop_rgba_region(&page, [0.5, 0.5, 1.0, 1.0]).unwrap();
        assert_eq!((cropped.width, cropped.height), (2, 1));
        assert_eq!(cropped.pixels.as_ref(), &[24, 25, 26, 27, 28, 29, 30, 31]);
    }

    #[test]
    fn reading_mode_transforms_paper_sepia_and_night_preserving_hue() {
        let sample = vec![
            255, 255, 255, 255, // white paper
            0, 0, 0, 255, // black text
            255, 0, 0, 255, // pure red accent
        ];

        let mut paper = sample.clone();
        apply_reading_mode_rgba(&mut paper, PdfReadingMode::Paper);
        assert_eq!(paper, sample);

        let mut sepia = sample.clone();
        apply_reading_mode_rgba(&mut sepia, PdfReadingMode::Sepia);
        assert_eq!(&sepia[0..4], &[244, 236, 216, 255]);
        assert_eq!(&sepia[4..8], &[34, 28, 20, 255]);
        assert!(sepia[8] > sepia[9] && sepia[8] > sepia[10]);

        let mut night = sample;
        apply_reading_mode_rgba(&mut night, PdfReadingMode::Night);
        assert_eq!(&night[0..4], &[30, 31, 34, 255]);
        assert_eq!(&night[4..8], &[224, 226, 230, 255]);
        assert!(night[8] > 200 && night[9] < 40 && night[10] < 40);
    }
}
