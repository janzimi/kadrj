//! Headless image editing geometry and interactive sessions (`OrientedRect`, crop, horizon, resize).

pub mod compress_session;
pub mod crop_session;
pub mod history;
pub mod horizon_session;
pub mod pdf_compress_session;
pub mod pdf_export_session;
pub mod resize_session;
pub mod rotate_queue;
pub mod save;

use kadrj_resizer::crop::CropRect;
use kadrj_resizer::transform::{ImageTransform, QuarterTurns};

pub use compress_session::{
    CompressSession, CompressSourceInfo, MAX_COMPRESS_SIDE, format_bytes_compact,
    format_delta_label, format_delta_percent, format_quick_badge, output_format_label,
    output_to_resizer_format, resize_mode_to_resizer_mode, resizer_config_to_settings,
    resizer_format_to_output, resizer_mode_to_resize_mode,
};
pub use crop_session::{
    CropHandle, CropPreset, CropSession, CropUnits, DEFAULT_PRINT_DPI, MM_PER_INCH,
};
pub use history::{
    EditHistory, EditOp, HistoryEntry, apply_edit_ops, apply_edit_ops_rgba, compose_transform_op,
    rgba_frame_to_dynamic,
};
pub use horizon_session::{HorizonSession, angle_from_horizon_line};
pub use pdf_compress_session::{
    MAX_PDF_COMPRESS_DPI, MIN_PDF_COMPRESS_DPI, PDF_DPI_PRESETS, PdfCompressSession,
    PdfCompressSourceInfo, PdfQualityProfile, PdfSaveMode, TiffPdfExportOutcome,
    TiffPdfExportPreset, TiffPdfExportSession, export_tiff_to_compressed_pdf,
};
pub use pdf_export_session::{
    DEFAULT_PDF_EXPORT_DPI, DocExportKind, PDF_EXPORT_DPI_PRESETS, PdfExportOutcome,
    PdfExportRunConfig, PdfExportScope, PdfExportSession, PdfExportSizeMode, PdfExportTarget,
    consume_pdf_export_stream,
};
pub use resize_session::{
    MAX_RESIZE_DIM, ResizePreset, ResizePresetAxis, ResizeSession, ResizeUnits,
};
pub use rotate_queue::{
    ROTATE_DEBOUNCE, RotateCompleteOutcome, RotateFailOutcome, RotatePhase, RotateQueue,
    RotateSaveJob, edit_op_from_quarter_turns, quarter_turns_from_op,
};
pub use save::{
    DEFAULT_EDIT_JPEG_QUALITY, OverwriteOp, SaveAsReason, SaveError, SaveFormat, SaveImageOptions,
    SaveOutcome, SavePolicy, TiffPageSaveOutcome, delete_tiff_page_with_progress, has_hevc_encoder,
    overwrite_policy, overwrite_policy_for, replace_tiff_page_with_progress,
    rotate_heif_with_progress, rotate_tiff_page_with_progress, save_edited_image,
    save_edited_image_with_progress, save_rgba_frame, save_rgba_frame_with_progress,
    suggest_save_as_filename, with_file_save_lock,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OrientedRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[must_use]
pub const fn transformed_dimensions(
    source_size: (u32, u32),
    transform: ImageTransform,
) -> (u32, u32) {
    match transform.rotation {
        QuarterTurns::Deg90 | QuarterTurns::Deg270 => (source_size.1, source_size.0),
        QuarterTurns::Deg0 | QuarterTurns::Deg180 => source_size,
    }
}

const fn rotate_rect_cw(rect: CropRect, bounds: (u32, u32), turns: QuarterTurns) -> CropRect {
    match turns {
        QuarterTurns::Deg0 => rect,
        QuarterTurns::Deg90 => CropRect::new(
            bounds.1 - (rect.y + rect.height),
            rect.x,
            rect.height,
            rect.width,
        ),
        QuarterTurns::Deg180 => CropRect::new(
            bounds.0 - (rect.x + rect.width),
            bounds.1 - (rect.y + rect.height),
            rect.width,
            rect.height,
        ),
        QuarterTurns::Deg270 => CropRect::new(
            rect.y,
            bounds.0 - (rect.x + rect.width),
            rect.height,
            rect.width,
        ),
    }
}

impl From<CropRect> for OrientedRect {
    fn from(rect: CropRect) -> Self {
        Self {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
        }
    }
}

impl OrientedRect {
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
    pub const fn to_crop_rect(self) -> CropRect {
        CropRect::new(self.x, self.y, self.width, self.height)
    }

    #[must_use]
    pub fn clamp_to_bounds(self, width: u32, height: u32) -> Option<Self> {
        self.to_crop_rect()
            .clamp_to_bounds(width, height)
            .map(Self::from)
    }

    #[must_use]
    pub fn from_source(
        source_rect: CropRect,
        source_size: (u32, u32),
        transform: ImageTransform,
    ) -> Option<Self> {
        let clamped = source_rect.clamp_to_bounds(source_size.0, source_size.1)?;
        let view_size = transformed_dimensions(source_size, transform);
        let mut mapped = rotate_rect_cw(clamped, source_size, transform.rotation);
        if transform.flip_horizontal {
            mapped.x = view_size.0 - (mapped.x + mapped.width);
        }
        if transform.flip_vertical {
            mapped.y = view_size.1 - (mapped.y + mapped.height);
        }
        Some(Self::from(mapped))
    }

    #[must_use]
    pub fn to_source(self, source_size: (u32, u32), transform: ImageTransform) -> Option<CropRect> {
        let view_size = transformed_dimensions(source_size, transform);
        let mut mapped = self
            .to_crop_rect()
            .clamp_to_bounds(view_size.0, view_size.1)?;
        if transform.flip_vertical {
            mapped.y = view_size.1 - (mapped.y + mapped.height);
        }
        if transform.flip_horizontal {
            mapped.x = view_size.0 - (mapped.x + mapped.width);
        }
        let inverse = match transform.rotation {
            QuarterTurns::Deg0 => QuarterTurns::Deg0,
            QuarterTurns::Deg90 => QuarterTurns::Deg270,
            QuarterTurns::Deg180 => QuarterTurns::Deg180,
            QuarterTurns::Deg270 => QuarterTurns::Deg90,
        };
        Some(rotate_rect_cw(mapped, view_size, inverse))
    }
}

#[cfg(test)]
mod tests {
    use image::{DynamicImage, Rgb, RgbImage};
    use kadrj_resizer::crop::{CropRect, crop_image};
    use kadrj_resizer::transform::{ImageTransform, QuarterTurns, apply_transform};

    use super::OrientedRect;

    #[test]
    fn oriented_rect_matches_pixel_output_across_all_16_transforms() {
        let img = DynamicImage::ImageRgb8(RgbImage::from_fn(12, 8, |x, y| {
            Rgb([(x * 20) as u8, (y * 30) as u8, ((x + y) * 10) as u8])
        }));
        let source_rect = CropRect::new(2, 1, 5, 4);
        for rotation in [
            QuarterTurns::Deg0,
            QuarterTurns::Deg90,
            QuarterTurns::Deg180,
            QuarterTurns::Deg270,
        ] {
            for flip_horizontal in [false, true] {
                for flip_vertical in [false, true] {
                    let tf = ImageTransform {
                        rotation,
                        flip_horizontal,
                        flip_vertical,
                    };
                    let view_rect = OrientedRect::from_source(source_rect, (12, 8), tf).unwrap();
                    assert_eq!(view_rect.to_source((12, 8), tf), Some(source_rect));

                    let crop_then_tf =
                        apply_transform(crop_image(&img, source_rect).unwrap(), tf).to_rgb8();
                    let tf_then_crop =
                        crop_image(&apply_transform(img.clone(), tf), view_rect.to_crop_rect())
                            .unwrap()
                            .to_rgb8();
                    assert_eq!(crop_then_tf, tf_then_crop, "mismatch for {tf:?}");
                }
            }
        }
    }
}
