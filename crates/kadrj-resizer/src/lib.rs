//! Modular image resizing, conversion, and PDF compression/merge core.

pub mod crop;
pub mod encode;
pub mod fs_ops;
pub mod heif_io;
pub mod horizon;
pub mod image_io;
pub mod jpeg_opt;
pub mod live;
pub mod pdf_annotate;
pub mod pdf_compress;
pub mod pdf_crypto;
pub mod pdf_edit;
pub mod pdf_merge;
pub mod pdf_render;
pub mod pdf_stamp;
pub mod pipeline;
pub mod preview_decode;
pub mod resize;
pub mod settings;
pub mod tiff_export;
pub mod tiff_io;
pub mod tiff_write;
pub mod transform;

pub use heif_io::{
    HeifError, HeifInspection, HeifRefusalReason, HeifRgbaInput, HeifTargetPlan, HeifWriteOutcome,
    compose_irot_angle, encode_heif_rgba, has_hevc_encoder, inspect_heif_bytes, inspect_heif_file,
    reset_exif_orientation_payload, rotate_heif_bytes_lossless, rotate_heif_file_lossless,
    save_heif_rgba_atomic,
};
pub use image::DynamicImage;
pub use live::{
    LiveCommitOutcome, LiveEncoded, QuickCompressOutcome, commit_live_encoded,
    commit_live_encoded_with_backup, commit_live_to_path, decode_live_preview_rgba,
    encode_live_image, prepare_resized_exact, prepare_resized_image, quick_compress_file,
};
pub use pdf_annotate::{
    PdfAnnotateOutcome, PdfAnnotationStroke, annotate_pdf_bytes_with_progress,
    annotate_pdf_file_with_progress, map_page_uv_to_pdf_pt,
};
pub use pdf_compress::{
    PdfCompressOptions, PdfCompressOutcome, compress_pdf_bytes, compress_pdf_bytes_with_progress,
    compress_pdf_file_to_bytes, compress_pdf_file_with_progress, format_compressed_stem,
};
pub use pdf_crypto::{
    CertInfo, CryptoError, DetachedSigInfo, GeneratedIdentity, PdfCryptoSignOutcome,
    PdfCryptoSignRequest, PdfCryptoVisual, PdfSigIntegrity, PdfSignatureRecord, PfxIdentity,
    SelfSignedCertParams, build_pfx_bytes, create_detached_cms_signature,
    format_signing_timestamp_gost, generate_pfx_bundle, generate_self_signed_identity,
    inspect_pdf_signatures, inspect_pdf_signatures_file, load_pfx_identity,
    parse_cms_signature_bytes, parse_x509_cert_info, sign_pdf_bytes_with_progress,
    sign_pdf_file_with_progress,
};
pub use pdf_edit::{
    PdfEditError, PdfRotateOutcome, compose_pdf_rotation, rotate_pdf_page_bytes_with_progress,
    rotate_pdf_page_file_with_progress,
};
pub use pdf_merge::{
    PreparedPage, compute_dpi_target_dimensions, prepare_dynamic_page_for_dpi,
    save_pdf_pages_atomic,
};
pub use pdf_stamp::{
    BuiltVectorStamp, PdfStampImage, PdfStampOutcome, PdfStampPlacement, VectorStampEntry,
    VectorStampSpec, VectorStampStyle, build_vector_stamp_form_xobject, measure_stamp_char_width,
    measure_stamp_text_width, parse_hex_color_rgb, pdf_page_sizes_pt_from_bytes,
    stamp_pdf_bytes_with_progress, stamp_pdf_file_with_progress,
    stamp_pdf_vector_bytes_with_progress, stamp_pdf_vector_file_with_progress,
};
pub use pipeline::{compress_pdf_batch, images_to_pdf_batch, process_batch};
pub use resize::resize_rgba_raw;
pub use settings::{
    BatchMode, BatchOptions, BatchSummary, MessageLocale, OutputFormat, ResizeMode, ResizerSettings,
};
pub use tiff_export::{
    TiffToImagesOutcome, TiffToImagesRequest, TiffToImagesTarget, TiffToPdfOutcome,
    TiffToPdfRequest, export_tiff_to_images_with_progress, export_tiff_to_pdf_with_progress,
};
pub use tiff_io::{
    TiffDocumentIndex, TiffPageInfo, TiffRgbaPage, decode_tiff_first_page, decode_tiff_page,
    decode_tiff_page_indexed, index_tiff_document, index_tiff_pages,
    open_tiff_indexed_with_first_page, probe_tiff_dimensions,
};
pub use tiff_write::{
    TiffWriteError, TiffWriteOutcome, compose_exif_orientation, delete_tiff_page,
    replace_tiff_page_rgba, rotate_tiff_page_lossless,
};

pub const CRATE_NAME: &str = "kadrj-resizer";

#[cfg(test)]
mod tests {
    use super::CRATE_NAME;

    #[test]
    fn crate_name_matches() {
        assert_eq!(CRATE_NAME, "kadrj-resizer");
    }
}
