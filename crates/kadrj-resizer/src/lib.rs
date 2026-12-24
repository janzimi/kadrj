//! Modular image resizing, conversion, and PDF compression/merge core.

pub mod crop;
pub mod encode;
pub mod fs_ops;
pub mod horizon;
pub mod image_io;
pub mod jpeg_opt;
pub mod pdf_compress;
pub mod pdf_merge;
pub mod pdf_render;
pub mod pipeline;
pub mod preview_decode;
pub mod resize;
pub mod settings;
pub mod transform;

pub use pipeline::{compress_pdf_batch, images_to_pdf_batch, process_batch};
pub use settings::{
    BatchMode, BatchOptions, BatchSummary, MessageLocale, OutputFormat, ResizeMode, ResizerSettings,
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
