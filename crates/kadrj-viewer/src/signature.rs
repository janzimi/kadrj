//! Visual PDF signature rendering, image import cleanup, and normalized placement geometry.

pub mod render;
pub mod session;
pub mod strokes;

pub use render::{
    SIGNATURE_COLOR_PRESETS, StampLabels, build_vector_stamp_spec, crop_transparent_margins,
    generate_signature_id, load_signature_png, normalize_signature_color,
    prepare_image_signature_rgba, remove_white_background_rgba, render_drawn_strokes_rgba,
    render_stamp_rgba, save_signature_png,
};
pub use session::{BatchSignPageTarget, NormalizedStampRect, SignDragHandle, StampAspect};
pub use strokes::{DEFAULT_STROKE_MIN_DIST, StrokeBuffer};
