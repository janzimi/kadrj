//! Isolated PDF rendering, virtual layout, and cached page streaming for KadrJ.

pub mod cache;
pub mod document;
pub mod layout;
pub mod outline;
pub mod runtime;
pub mod text;

pub use cache::{
    PdfCacheEvent, PdfExportPageJob, PdfMemoryCache, PdfPageCache, PdfRegionKey, PdfRenderKey,
    WIDTH_BUCKET_STEP, bucket_render_width,
};
pub use document::{
    DEFAULT_THUMB_WIDTH, MAX_REGION_DIM, MAX_RENDER_DIM, MIN_RENDER_DIM, POINTS_PER_INCH,
    PdfDocumentInfo, PdfPageMetric, PdfRgbaPage, SCREEN_BASE_DPI, apply_reading_mode_rgba,
    collect_document_info, compute_region_transform, inspect_pdf_file, inspect_pdf_with_pdfium,
    pack_rgba_bitmap, render_page_region_rgba, render_page_rgba,
};
pub use layout::{
    DEFAULT_PAGE_GAP, DEFAULT_SPREAD_GAP, PdfDocumentLayout, PdfLayoutPage, PdfLayoutRow,
    build_layout, spread_groups, spread_step_target,
};
pub use outline::{
    MAX_OUTLINE_DEPTH, MAX_OUTLINE_ITEMS, PdfOutlineItem, collect_document_outline,
    has_navigable_outline, sanitize_outline_title,
};
pub use pdfium_render::prelude::Pdfium;
pub use runtime::{
    PdfError, load_pdfium, map_open_error, parse_pdf_header_version, pdfium_search_candidates,
    read_pdf_bytes,
};
pub use text::{
    PdfPageRotation, PdfPageTextLayer, PdfSearchMatch, PdfTextChar, PdfTextRect,
    extract_page_text_layer, merge_char_rects, pdf_box_to_normalized_uv,
};

pub const CRATE_NAME: &str = "kadrj-pdf";

#[cfg(test)]
mod tests {
    use super::CRATE_NAME;

    #[test]
    fn crate_name_matches() {
        assert_eq!(CRATE_NAME, "kadrj-pdf");
    }
}
