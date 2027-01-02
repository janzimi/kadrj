//! Headless, unit-testable viewer state: folder catalog, watcher, title formatter, preloader, fitting, keymap, and decoders.

pub mod annotate;
pub mod catalog;
pub mod decode;
pub mod edit;
pub mod fitter;
pub mod formats;
pub mod keymap;
pub mod preloader;
pub mod signature;
pub mod title;
pub mod ui_layout;
pub mod watcher;

pub use annotate::{
    ANNOTATE_COLOR_PRESETS, ANNOTATE_MIN_POINT_DIST, AnnotateThickness, AnnotateTool,
    AnnotationSession, AnnotationStroke, DEFAULT_ANNOTATE_COLOR_HEX, HIGHLIGHTER_ALPHA,
    StrokeStyle, composite_annotations_on_rgba, normalize_annotate_color, snap_straight_endpoint,
};
pub use catalog::{
    CatalogSort, CatalogSortField, FolderCatalog, FolderEntry, NavigationStep, TargetPage,
    natural_cmp, spread_pairs,
};
pub use decode::{
    AnimatedImage, AnimationFrame, DEFAULT_SVG_MAX_RENDER_SIDE, DecodeError, DecodedMedia,
    ExifSummary, LazyTiffDocument, MediaProperties, RgbaFrame, TIFF_PAGE_AHEAD, TIFF_PAGE_BEHIND,
    TiffPageCache, TiffPageEvent, TiffPageInfo, TiffPageOutcome, VectorDocument, decode_image_path,
    probe_dimensions, read_properties,
};
pub use edit::{
    CompressSession, CompressSourceInfo, CropHandle, CropPreset, CropSession, CropUnits,
    DEFAULT_EDIT_JPEG_QUALITY, DEFAULT_PDF_EXPORT_DPI, DEFAULT_PRINT_DPI, DocExportKind,
    EditHistory, EditOp, HistoryEntry, HorizonSession, MAX_COMPRESS_SIDE, MAX_PDF_COMPRESS_DPI,
    MAX_RESIZE_DIM, MIN_PDF_COMPRESS_DPI, MM_PER_INCH, OrientedRect, OverwriteOp, PDF_DPI_PRESETS,
    PDF_EXPORT_DPI_PRESETS, PdfCompressSession, PdfCompressSourceInfo, PdfExportOutcome,
    PdfExportRunConfig, PdfExportScope, PdfExportSession, PdfExportSizeMode, PdfExportTarget,
    PdfQualityProfile, PdfSaveMode, ROTATE_DEBOUNCE, ResizePreset, ResizePresetAxis, ResizeSession,
    ResizeUnits, RotateCompleteOutcome, RotateFailOutcome, RotatePhase, RotateQueue, RotateSaveJob,
    SaveAsReason, SaveError, SaveFormat, SaveImageOptions, SaveOutcome, SavePolicy,
    TiffPageSaveOutcome, TiffPdfExportOutcome, TiffPdfExportPreset, TiffPdfExportSession,
    angle_from_horizon_line, apply_edit_ops, apply_edit_ops_rgba, compose_transform_op,
    consume_pdf_export_stream, delete_tiff_page_with_progress, edit_op_from_quarter_turns,
    export_tiff_to_compressed_pdf, format_bytes_compact, format_delta_label, format_delta_percent,
    format_quick_badge, has_hevc_encoder, output_format_label, output_to_resizer_format,
    overwrite_policy, overwrite_policy_for, quarter_turns_from_op, replace_tiff_page_with_progress,
    resize_mode_to_resizer_mode, resizer_config_to_settings, resizer_format_to_output,
    resizer_mode_to_resize_mode, rgba_frame_to_dynamic, rotate_heif_with_progress,
    rotate_tiff_page_with_progress, save_edited_image, save_edited_image_with_progress,
    save_rgba_frame, save_rgba_frame_with_progress, suggest_save_as_filename,
    transformed_dimensions, with_file_save_lock,
};
pub use fitter::{
    DEFAULT_ZOOM_STEP, FitResult, ImageFitter, MAX_ZOOM_SCALE, MIN_ZOOM_SCALE, ReservedSpace,
    ViewportSize, ZoomMode, compute_autofit_window_size,
};
pub use formats::{
    ANIMATED_EXTENSIONS, DetectedFormat, HEIF_EXTENSIONS, MediaKind, PDF_EXTENSIONS,
    RASTER_EXTENSIONS, RAW_EXTENSIONS, TIFF_EXTENSIONS, VECTOR_EXTENSIONS, classify_extension,
    classify_path, classify_path_with_magic, detect_file_format, detect_format_from_bytes,
    format_label_from_path, is_supported_path,
};
pub use keymap::{
    ActionId, Binding, BindingScope, InputMode, InputTrigger, Keymap, KeymapConflict, Modifiers,
    MouseButton, MouseInput, PhysicalKey,
};
pub use preloader::{
    DEFAULT_AHEAD_COUNT, DEFAULT_BEHIND_COUNT, DirectionTracker, PreloadEvent, PreloadOutcome,
    Preloader, SizedPayload, build_priority_window,
};
pub use signature::{
    BatchSignPageTarget, DEFAULT_STROKE_MIN_DIST, NormalizedStampRect, SIGNATURE_COLOR_PRESETS,
    SignDragHandle, StampAspect, StampLabels, StrokeBuffer, build_vector_stamp_spec,
    crop_transparent_margins, generate_signature_id, load_signature_png, normalize_signature_color,
    prepare_image_signature_rgba, remove_white_background_rgba, render_drawn_strokes_rgba,
    render_stamp_rgba, save_signature_png,
};
pub use title::{
    SizeUnits, TitleContext, TitleToken, format_aspect_ratio, format_file_size, format_title,
    has_token, toggle_token,
};
pub use ui_layout::{
    QatActionId, SEPARATOR_ITEM, ToolActionId, actions_in_placement, active_qat_actions, block_key,
    configured_action_placement, default_block_items, effective_action_placement,
    insert_block_separator, move_block_item, move_bottom_block, move_tool_action_order,
    ordered_tool_actions, remove_block_separator, reorder_tool_action, reset_action_matrix,
    reset_bottom_bar_layout, resolved_block_items, set_action_placement, toggle_qat_action,
};
pub use watcher::{FolderWatcher, WatchError, WatchEvent, WatchPauseGuard, classify_notify_event};

pub const CRATE_NAME: &str = "kadrj-viewer";

#[must_use]
pub fn core_dependencies() -> (&'static str, &'static str) {
    (kadrj_resizer::CRATE_NAME, kadrj_pdf::CRATE_NAME)
}

#[cfg(test)]
mod tests {
    use super::{CRATE_NAME, core_dependencies};

    #[test]
    fn dependencies_wire_cleanly() {
        assert_eq!(CRATE_NAME, "kadrj-viewer");
        assert_eq!(core_dependencies(), ("kadrj-resizer", "kadrj-pdf"));
    }
}
