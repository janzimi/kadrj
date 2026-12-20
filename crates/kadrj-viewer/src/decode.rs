//! Unified viewer decoding stack, header probing, and properties extraction.

pub mod animated;
pub mod exif_meta;
pub mod multipage_tiff;
pub mod raster;
pub mod raw_preview;
pub mod svg;

use std::error::Error;
use std::fmt;
use std::fs;
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;

use image::DynamicImage;
use kadrj_resizer::fs_ops::{panic_message, to_fs_path};

use crate::formats::{MediaKind, classify_path, format_label_from_path};
use crate::preloader::SizedPayload;

pub use animated::{AnimatedImage, AnimationFrame};
pub use exif_meta::ExifSummary;
pub use multipage_tiff::{LazyTiffDocument, TiffPageInfo};
pub use svg::{DEFAULT_SVG_MAX_RENDER_SIDE, VectorDocument};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeError {
    pub message: String,
}

impl DecodeError {
    #[must_use]
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for DecodeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for DecodeError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaFrame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl RgbaFrame {
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Result<Self, DecodeError> {
        if width == 0 || height == 0 {
            return Err(DecodeError::new("frame dimensions must be non-zero"));
        }
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| DecodeError::new("frame byte size overflow"))?;
        if pixels.len() != expected {
            return Err(DecodeError::new(
                "RGBA pixel buffer length does not match width * height * 4",
            ));
        }
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    #[must_use]
    pub fn from_dynamic_image(img: &DynamicImage) -> Self {
        let rgba = img.to_rgba8();
        let (width, height) = rgba.dimensions();
        Self {
            width,
            height,
            pixels: rgba.into_raw(),
        }
    }

    #[must_use]
    pub fn estimated_bytes(&self) -> usize {
        self.pixels.len().max(1)
    }
}

#[derive(Debug, Clone)]
pub enum DecodedMedia {
    Static(RgbaFrame),
    RawPreview { frame: RgbaFrame },
    Animated(AnimatedImage),
    VectorSvg(VectorDocument),
    MultiPageTiff(LazyTiffDocument),
}

impl DecodedMedia {
    #[must_use]
    pub fn dimensions(&self) -> (u32, u32) {
        match self {
            Self::Static(frame) | Self::RawPreview { frame } => (frame.width, frame.height),
            Self::Animated(anim) => (anim.width, anim.height),
            Self::VectorSvg(doc) => doc.logical_dimensions(),
            Self::MultiPageTiff(doc) => doc
                .page_dimensions(0)
                .unwrap_or((doc.first_page().width, doc.first_page().height)),
        }
    }

    #[must_use]
    pub fn primary_frame(&self) -> &RgbaFrame {
        match self {
            Self::Static(frame) | Self::RawPreview { frame } => frame,
            Self::Animated(anim) => anim.primary_frame(),
            Self::VectorSvg(doc) => doc.initial_frame(),
            Self::MultiPageTiff(doc) => doc.first_page(),
        }
    }

    #[must_use]
    pub fn page_count(&self) -> usize {
        match self {
            Self::MultiPageTiff(doc) => doc.page_count(),
            Self::Static(_) | Self::RawPreview { .. } | Self::Animated(_) | Self::VectorSvg(_) => 1,
        }
    }
}

impl SizedPayload for DecodedMedia {
    fn estimated_bytes(&self) -> usize {
        match self {
            Self::Static(frame) | Self::RawPreview { frame } => frame.estimated_bytes(),
            Self::Animated(anim) => anim.estimated_bytes(),
            Self::VectorSvg(doc) => doc.estimated_bytes(),
            Self::MultiPageTiff(doc) => doc.estimated_bytes(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaProperties {
    pub file_name: String,
    pub format_label: String,
    pub size_bytes: u64,
    pub dimensions: Option<(u32, u32)>,
    pub page_count: usize,
    pub exif: Option<ExifSummary>,
}

fn isolate_decode<T, F>(action: F) -> Result<T, DecodeError>
where
    F: FnOnce() -> Result<T, DecodeError>,
{
    match panic::catch_unwind(AssertUnwindSafe(action)) {
        Ok(result) => result,
        Err(payload) => Err(DecodeError::new(format!(
            "decoder panicked: {}",
            panic_message(payload.as_ref())
        ))),
    }
}

pub fn probe_dimensions(path: &Path) -> Result<(u32, u32), DecodeError> {
    isolate_decode(|| match classify_path(path) {
        Some(MediaKind::Raw) => raw_preview::probe_raw_preview_dimensions(path),
        Some(MediaKind::VectorSvg) => svg::probe_svg_dimensions(path),
        Some(MediaKind::MultiPageTiff) => multipage_tiff::probe_tiff_dimensions(path),
        Some(MediaKind::Pdf) => Err(DecodeError::new(
            "PDF dimensions must be queried through kadrj-pdf",
        )),
        Some(MediaKind::Raster | MediaKind::Heif | MediaKind::Animated) | None => {
            raster::probe_raster_dimensions(path)
        }
    })
}

pub fn decode_image_path(path: &Path) -> Result<DecodedMedia, DecodeError> {
    isolate_decode(|| match classify_path(path) {
        Some(MediaKind::Raw) => {
            let frame = raw_preview::decode_raw_preview_path(path)?;
            Ok(DecodedMedia::RawPreview { frame })
        }
        Some(MediaKind::VectorSvg) => {
            let doc = svg::VectorDocument::open(path)?;
            Ok(DecodedMedia::VectorSvg(doc))
        }
        Some(MediaKind::Animated) => animated::decode_animated_path(path),
        Some(MediaKind::MultiPageTiff) => multipage_tiff::decode_tiff_path(path),
        Some(MediaKind::Pdf) => Err(DecodeError::new(
            "PDF documents must be opened through kadrj-pdf",
        )),
        Some(MediaKind::Raster)
            if path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("png")) =>
        {
            if let Some(apng) = animated::try_decode_apng_path(path)? {
                Ok(apng)
            } else {
                raster::decode_raster_path(path).map(DecodedMedia::Static)
            }
        }
        Some(MediaKind::Raster | MediaKind::Heif) | None => {
            raster::decode_raster_path(path).map(DecodedMedia::Static)
        }
    })
}

pub fn read_properties(path: &Path) -> Result<MediaProperties, DecodeError> {
    let fs_path = to_fs_path(path);
    let metadata = fs::metadata(&fs_path)
        .map_err(|err| DecodeError::new(format!("failed to stat file: {err}")))?;
    let file_name = path
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let format_label = format_label_from_path(path).unwrap_or_else(|| "UNKNOWN".to_string());

    let (dimensions, page_count) = match classify_path(path) {
        Some(MediaKind::MultiPageTiff) => match multipage_tiff::index_tiff_pages(path) {
            Ok(pages) => (
                pages.first().map(|page| (page.width, page.height)),
                pages.len().max(1),
            ),
            Err(_) => (probe_dimensions(path).ok(), 1),
        },
        _ => (probe_dimensions(path).ok(), 1),
    };

    let exif = exif_meta::read_exif_from_path(path);

    Ok(MediaProperties {
        file_name,
        format_label,
        size_bytes: metadata.len(),
        dimensions,
        page_count,
        exif,
    })
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use image::{Rgb, RgbImage};
    use tiff::encoder::TiffEncoder;
    use tiff::encoder::colortype::RGB8;

    use super::{DecodedMedia, decode_image_path, probe_dimensions, read_properties};

    static DECODE_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = DECODE_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kadrj_decode_test_{label}_{}_{seq}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn decode_and_properties_work_for_standard_image() {
        let dir = TempDir::new("basic");
        let path = dir.path.join("sample.jpg");
        RgbImage::from_pixel(48, 32, Rgb([90, 140, 210]))
            .save(&path)
            .unwrap();

        assert_eq!(probe_dimensions(&path).unwrap(), (48, 32));
        let media = decode_image_path(&path).unwrap();
        assert_eq!(media.dimensions(), (48, 32));
        assert!(matches!(media, DecodedMedia::Static(_)));

        let props = read_properties(&path).unwrap();
        assert_eq!(props.file_name, "sample.jpg");
        assert_eq!(props.format_label, "JPG");
        assert_eq!(props.dimensions, Some((48, 32)));
        assert_eq!(props.page_count, 1);
        assert!(props.size_bytes > 0);
    }

    #[test]
    fn read_properties_reports_multipage_tiff_count_without_full_decode() {
        let dir = TempDir::new("tiff_props");
        let path = dir.path.join("doc.tiff");
        {
            let mut file = File::create(&path).unwrap();
            let mut enc = TiffEncoder::new(&mut file).unwrap();
            enc.write_image::<RGB8>(12, 8, &[50; 12 * 8 * 3]).unwrap();
            enc.write_image::<RGB8>(12, 8, &[90; 12 * 8 * 3]).unwrap();
        }

        let props = read_properties(&path).unwrap();
        assert_eq!(props.page_count, 2);
        assert_eq!(props.dimensions, Some((12, 8)));
        assert_eq!(props.format_label, "TIFF");
    }
}
