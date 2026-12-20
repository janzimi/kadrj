//! Supported media format registry for viewer catalog scanning and decoder dispatch.

use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaKind {
    Raster,
    Heif,
    Raw,
    VectorSvg,
    Animated,
    MultiPageTiff,
    Pdf,
}

impl MediaKind {
    #[must_use]
    pub const fn is_multipage_capable(self) -> bool {
        matches!(self, Self::MultiPageTiff | Self::Pdf)
    }

    #[must_use]
    pub const fn supports_transparency(self) -> bool {
        matches!(
            self,
            Self::Raster | Self::Heif | Self::VectorSvg | Self::Animated | Self::MultiPageTiff
        )
    }

    #[must_use]
    pub const fn is_document(self) -> bool {
        matches!(self, Self::Pdf)
    }
}

pub const RASTER_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "jpe", "jfif", "png", "bmp", "ico", "cur", "tga", "qoi", "hdr", "exr", "pnm",
    "pbm", "pgm", "ppm", "pam", "dds", "jxl",
];

pub const HEIF_EXTENSIONS: &[&str] = &["avif", "heic", "heif", "hif"];

pub const ANIMATED_EXTENSIONS: &[&str] = &["gif", "webp", "apng"];

pub const TIFF_EXTENSIONS: &[&str] = &["tif", "tiff"];

pub const VECTOR_EXTENSIONS: &[&str] = &["svg", "svgz"];

pub const RAW_EXTENSIONS: &[&str] = &[
    "3fr", "arw", "cr2", "cr3", "dcr", "dng", "erf", "iiq", "kdc", "mef", "mos", "nef", "nrw",
    "orf", "pef", "raf", "raw", "rw2", "rwl", "srw",
];

pub const PDF_EXTENSIONS: &[&str] = &["pdf"];

#[must_use]
pub fn classify_extension(ext: &str) -> Option<MediaKind> {
    let clean = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    let normalized = clean.as_str();

    if RASTER_EXTENSIONS.contains(&normalized) {
        Some(MediaKind::Raster)
    } else if HEIF_EXTENSIONS.contains(&normalized) {
        Some(MediaKind::Heif)
    } else if ANIMATED_EXTENSIONS.contains(&normalized) {
        Some(MediaKind::Animated)
    } else if TIFF_EXTENSIONS.contains(&normalized) {
        Some(MediaKind::MultiPageTiff)
    } else if VECTOR_EXTENSIONS.contains(&normalized) {
        Some(MediaKind::VectorSvg)
    } else if RAW_EXTENSIONS.contains(&normalized) {
        Some(MediaKind::Raw)
    } else if PDF_EXTENSIONS.contains(&normalized) {
        Some(MediaKind::Pdf)
    } else {
        None
    }
}

#[must_use]
pub fn classify_path(path: &Path) -> Option<MediaKind> {
    let ext = path.extension()?.to_str()?;
    classify_extension(ext)
}

#[must_use]
pub fn is_supported_path(path: &Path) -> bool {
    classify_path(path).is_some()
}

#[must_use]
pub fn format_label_from_path(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?;
    let upper = ext.trim().to_ascii_uppercase();
    if upper.is_empty() { None } else { Some(upper) }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{
        MediaKind, RAW_EXTENSIONS, classify_extension, classify_path, format_label_from_path,
        is_supported_path,
    };

    #[test]
    fn classifies_all_spec_categories_case_insensitively() {
        assert_eq!(classify_extension("JPG"), Some(MediaKind::Raster));
        assert_eq!(classify_extension(".jxl"), Some(MediaKind::Raster));
        assert_eq!(classify_extension("HEIC"), Some(MediaKind::Heif));
        assert_eq!(classify_extension("avif"), Some(MediaKind::Heif));
        assert_eq!(classify_extension("webp"), Some(MediaKind::Animated));
        assert_eq!(classify_extension("gif"), Some(MediaKind::Animated));
        assert_eq!(classify_extension("tiff"), Some(MediaKind::MultiPageTiff));
        assert_eq!(classify_extension("svgz"), Some(MediaKind::VectorSvg));
        assert_eq!(classify_extension("PDF"), Some(MediaKind::Pdf));
    }

    #[test]
    fn covers_all_20_camera_raw_extensions() {
        assert_eq!(RAW_EXTENSIONS.len(), 20);
        for ext in RAW_EXTENSIONS {
            assert_eq!(classify_extension(ext), Some(MediaKind::Raw));
            assert_eq!(
                classify_extension(&ext.to_ascii_uppercase()),
                Some(MediaKind::Raw)
            );
        }
    }

    #[test]
    fn rejects_archives_video_and_unknown_files() {
        for name in [
            "archive.zip",
            "pack.7z",
            "clip.mp4",
            "readme.txt",
            "no_extension",
        ] {
            assert!(!is_supported_path(Path::new(name)));
            assert_eq!(classify_path(Path::new(name)), None);
        }
        assert_eq!(
            format_label_from_path(Path::new("photo.cr3")),
            Some("CR3".to_string())
        );
    }
}
