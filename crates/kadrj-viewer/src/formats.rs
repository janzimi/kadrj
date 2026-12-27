//! Supported media format registry and `magic bytes` detector for viewer catalog scanning and
//! decoder dispatch.

use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::Path;

use flate2::read::GzDecoder;
use kadrj_resizer::fs_ops::to_fs_path;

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
    "jpg", "jpeg", "jpe", "jfif", "jif", "png", "bmp", "dib", "rle", "ico", "cur", "tga", "qoi",
    "hdr", "exr", "pnm", "pbm", "pgm", "ppm", "pam", "dds", "jxl",
];

pub const HEIF_EXTENSIONS: &[&str] = &["avif", "heic", "heif", "hif"];

pub const ANIMATED_EXTENSIONS: &[&str] = &["gif", "webp", "apng"];

pub const TIFF_EXTENSIONS: &[&str] = &["tif", "tiff", "btf", "tf8"];

pub const VECTOR_EXTENSIONS: &[&str] = &["svg", "svgz"];

pub const RAW_EXTENSIONS: &[&str] = &[
    "3fr", "arw", "cr2", "cr3", "dcr", "dng", "erf", "iiq", "kdc", "mef", "mos", "nef", "nrw",
    "orf", "pef", "raf", "raw", "rw2", "rwl", "srw",
];

pub const PDF_EXTENSIONS: &[&str] = &["pdf"];

const MAGIC_PROBE_BYTES: usize = 512;
const JXL_CONTAINER_MAGIC: [u8; 12] = [
    0x00, 0x00, 0x00, 0x0C, b'J', b'X', b'L', b' ', 0x0D, 0x0A, 0x87, 0x0A,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DetectedFormat {
    Jpeg,
    Png,
    Gif,
    Webp,
    Bmp,
    Ico,
    Cur,
    Tiff,
    Qoi,
    Hdr,
    Exr,
    Pnm,
    Dds,
    Jxl,
    Avif,
    Heif,
    Svg,
    Svgz,
    Raw,
    Pdf,
}

impl DetectedFormat {
    #[must_use]
    pub const fn kind(self) -> MediaKind {
        match self {
            Self::Jpeg
            | Self::Png
            | Self::Bmp
            | Self::Ico
            | Self::Cur
            | Self::Qoi
            | Self::Hdr
            | Self::Exr
            | Self::Pnm
            | Self::Dds
            | Self::Jxl => MediaKind::Raster,
            Self::Gif | Self::Webp => MediaKind::Animated,
            Self::Tiff => MediaKind::MultiPageTiff,
            Self::Avif | Self::Heif => MediaKind::Heif,
            Self::Svg | Self::Svgz => MediaKind::VectorSvg,
            Self::Raw => MediaKind::Raw,
            Self::Pdf => MediaKind::Pdf,
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Jpeg => "JPG",
            Self::Png => "PNG",
            Self::Gif => "GIF",
            Self::Webp => "WEBP",
            Self::Bmp => "BMP",
            Self::Ico => "ICO",
            Self::Cur => "CUR",
            Self::Tiff => "TIFF",
            Self::Qoi => "QOI",
            Self::Hdr => "HDR",
            Self::Exr => "EXR",
            Self::Pnm => "PNM",
            Self::Dds => "DDS",
            Self::Jxl => "JXL",
            Self::Avif => "AVIF",
            Self::Heif => "HEIF",
            Self::Svg => "SVG",
            Self::Svgz => "SVGZ",
            Self::Raw => "RAW",
            Self::Pdf => "PDF",
        }
    }

    #[must_use]
    pub const fn canonical_extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Png => "png",
            Self::Gif => "gif",
            Self::Webp => "webp",
            Self::Bmp => "bmp",
            Self::Ico => "ico",
            Self::Cur => "cur",
            Self::Tiff => "tif",
            Self::Qoi => "qoi",
            Self::Hdr => "hdr",
            Self::Exr => "exr",
            Self::Pnm => "pnm",
            Self::Dds => "dds",
            Self::Jxl => "jxl",
            Self::Avif => "avif",
            Self::Heif => "heic",
            Self::Svg => "svg",
            Self::Svgz => "svgz",
            Self::Raw => "raw",
            Self::Pdf => "pdf",
        }
    }

    #[must_use]
    pub fn matches_extension(self, ext: &str) -> bool {
        let clean = ext.trim().trim_start_matches('.').to_ascii_lowercase();
        let norm = clean.as_str();
        match self {
            Self::Jpeg => matches!(norm, "jpg" | "jpeg" | "jpe" | "jfif" | "jif"),
            Self::Png => matches!(norm, "png" | "apng"),
            Self::Gif => norm == "gif",
            Self::Webp => norm == "webp",
            Self::Bmp => matches!(norm, "bmp" | "dib" | "rle"),
            Self::Ico => norm == "ico",
            Self::Cur => norm == "cur",
            Self::Tiff => TIFF_EXTENSIONS.contains(&norm),
            Self::Qoi => norm == "qoi",
            Self::Hdr => norm == "hdr",
            Self::Exr => norm == "exr",
            Self::Pnm => matches!(norm, "pnm" | "pbm" | "pgm" | "ppm" | "pam"),
            Self::Dds => norm == "dds",
            Self::Jxl => norm == "jxl",
            Self::Avif => norm == "avif",
            Self::Heif => matches!(norm, "heic" | "heif" | "hif"),
            Self::Svg => norm == "svg",
            Self::Svgz => norm == "svgz",
            Self::Raw => RAW_EXTENSIONS.contains(&norm),
            Self::Pdf => norm == "pdf",
        }
    }
}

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

fn detect_isobmff_format(bytes: &[u8]) -> Option<DetectedFormat> {
    if bytes.len() < 12 || &bytes[4..8] != b"ftyp" {
        return None;
    }
    let box_size = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    let scan_end = if box_size >= 16 {
        box_size.min(bytes.len())
    } else {
        bytes.len()
    };
    let mut saw_heif = false;
    let mut inspect_brand = |brand: &[u8]| -> Option<DetectedFormat> {
        match brand {
            b"crx " => Some(DetectedFormat::Raw),
            b"jxl " => Some(DetectedFormat::Jxl),
            b"avif" | b"avis" => Some(DetectedFormat::Avif),
            b"heic" | b"heix" | b"hevc" | b"hevx" | b"heim" | b"heis" | b"hevm" | b"hevs"
            | b"mif1" | b"msf1" | b"miaf" => {
                saw_heif = true;
                None
            }
            _ => None,
        }
    };
    if let Some(fmt) = inspect_brand(&bytes[8..12]) {
        return Some(fmt);
    }
    if bytes.len() < 16 {
        return saw_heif.then_some(DetectedFormat::Heif);
    }
    for brand in bytes[16..scan_end].as_chunks::<4>().0 {
        if let Some(fmt) = inspect_brand(brand) {
            return Some(fmt);
        }
    }
    saw_heif.then_some(DetectedFormat::Heif)
}

fn detect_tiff_or_raw(bytes: &[u8]) -> Option<DetectedFormat> {
    if bytes.starts_with(b"FUJIFILMCCD-RAW ") {
        return Some(DetectedFormat::Raw);
    }
    if bytes.len() < 4 {
        return None;
    }
    let le_tiff = &bytes[..4] == b"II*\0";
    let be_tiff = &bytes[..4] == b"MM\0*";
    if le_tiff && bytes.len() >= 10 && &bytes[8..10] == b"CR" {
        return Some(DetectedFormat::Raw);
    }
    if &bytes[..4] == b"IIU\0" || &bytes[..4] == b"IIRO" || &bytes[..4] == b"IIRS" {
        return Some(DetectedFormat::Raw);
    }
    if le_tiff || be_tiff || &bytes[..4] == b"II+\0" || &bytes[..4] == b"MM\0+" {
        return Some(DetectedFormat::Tiff);
    }
    None
}

fn is_bmp_magic(bytes: &[u8]) -> bool {
    if bytes.len() < 18 || &bytes[..2] != b"BM" {
        return false;
    }
    let dib_size = u32::from_le_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]);
    matches!(dib_size, 12 | 16 | 40 | 52 | 56 | 64 | 108 | 124)
}

fn is_pnm_magic(bytes: &[u8]) -> bool {
    if bytes.len() < 4 || bytes[0] != b'P' {
        return false;
    }
    let kind = bytes[1];
    if !matches!(kind, b'1'..=b'7') || !bytes[2].is_ascii_whitespace() {
        return false;
    }
    let mut pos = 3usize;
    while pos < bytes.len() {
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if pos < bytes.len() && bytes[pos] == b'#' {
            while pos < bytes.len() && bytes[pos] != b'\n' {
                pos += 1;
            }
            continue;
        }
        break;
    }
    if pos >= bytes.len() {
        return false;
    }
    if kind == b'7' {
        bytes[pos..].starts_with(b"WIDTH")
            || bytes[pos..].starts_with(b"HEIGHT")
            || bytes[pos..].starts_with(b"DEPTH")
            || bytes[pos..].starts_with(b"MAXVAL")
            || bytes[pos..].starts_with(b"TUPLTYPE")
    } else {
        bytes[pos].is_ascii_digit()
    }
}

fn contains_ascii_ci(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|win| win.eq_ignore_ascii_case(needle))
}

fn is_svg_prefix(bytes: &[u8]) -> bool {
    let stripped = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let start = stripped
        .iter()
        .position(|ch| !ch.is_ascii_whitespace())
        .unwrap_or(stripped.len());
    let trimmed = &stripped[start..];
    if trimmed.len() < 4 || trimmed[0] != b'<' || trimmed.contains(&0) {
        return false;
    }
    if trimmed[..4].eq_ignore_ascii_case(b"<svg")
        && (trimmed.len() == 4
            || trimmed[4].is_ascii_whitespace()
            || matches!(trimmed[4], b'>' | b'/'))
    {
        return true;
    }
    let xml_like = (trimmed.len() >= 5 && trimmed[..5].eq_ignore_ascii_case(b"<?xml"))
        || trimmed.starts_with(b"<!--")
        || (trimmed.len() >= 9 && trimmed[..9].eq_ignore_ascii_case(b"<!doctype"));
    xml_like && contains_ascii_ci(trimmed, b"<svg")
}

fn is_svgz_prefix(bytes: &[u8]) -> bool {
    if bytes.len() < 10 || bytes[0] != 0x1F || bytes[1] != 0x8B || bytes[2] != 0x08 {
        return false;
    }
    let mut gz = GzDecoder::new(bytes);
    let mut unpacked = [0u8; MAGIC_PROBE_BYTES];
    let mut filled = 0usize;
    while filled < unpacked.len() {
        match gz.read(&mut unpacked[filled..]) {
            Ok(0) | Err(_) => break,
            Ok(n) => filled += n,
        }
    }
    is_svg_prefix(&unpacked[..filled])
}

fn detect_raster_magic(bytes: &[u8]) -> Option<DetectedFormat> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some(DetectedFormat::Png);
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some(DetectedFormat::Jpeg);
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some(DetectedFormat::Gif);
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(DetectedFormat::Webp);
    }
    if bytes.starts_with(&JXL_CONTAINER_MAGIC)
        || (bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0x0A)
    {
        return Some(DetectedFormat::Jxl);
    }
    if is_bmp_magic(bytes) {
        return Some(DetectedFormat::Bmp);
    }
    if bytes.len() >= 6 && bytes[0] == 0 && bytes[1] == 0 && bytes[3] == 0 {
        let count = u16::from_le_bytes([bytes[4], bytes[5]]);
        if (1..=256).contains(&count) {
            if bytes[2] == 1 {
                return Some(DetectedFormat::Ico);
            }
            if bytes[2] == 2 {
                return Some(DetectedFormat::Cur);
            }
        }
    }
    if bytes.len() >= 14 && bytes.starts_with(b"qoif") {
        return Some(DetectedFormat::Qoi);
    }
    if bytes.starts_with(&[0x76, 0x2F, 0x31, 0x01]) {
        return Some(DetectedFormat::Exr);
    }
    if bytes.starts_with(b"#?RADIANCE") || bytes.starts_with(b"#?RGBE") {
        return Some(DetectedFormat::Hdr);
    }
    if bytes.len() >= 8
        && bytes.starts_with(b"DDS ")
        && u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) == 124
    {
        return Some(DetectedFormat::Dds);
    }
    is_pnm_magic(bytes).then_some(DetectedFormat::Pnm)
}

#[must_use]
pub fn detect_format_from_bytes(bytes: &[u8]) -> Option<DetectedFormat> {
    let stripped = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let ws_skip = stripped
        .iter()
        .take(16)
        .position(|ch| !ch.is_ascii_whitespace())
        .unwrap_or(0);
    if stripped[ws_skip..].starts_with(b"%PDF-") {
        return Some(DetectedFormat::Pdf);
    }
    detect_isobmff_format(bytes)
        .or_else(|| detect_raster_magic(bytes))
        .or_else(|| detect_tiff_or_raw(bytes))
        .or_else(|| is_svg_prefix(bytes).then_some(DetectedFormat::Svg))
        .or_else(|| is_svgz_prefix(bytes).then_some(DetectedFormat::Svgz))
}

#[must_use]
pub fn detect_file_format(path: &Path) -> Option<DetectedFormat> {
    let mut file = File::open(to_fs_path(path)).ok()?;
    let mut buf = [0u8; MAGIC_PROBE_BYTES];
    let mut filled = 0usize;
    while filled < buf.len() {
        match file.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    let detected = detect_format_from_bytes(&buf[..filled])?;
    if detected == DetectedFormat::Tiff && classify_path(path) == Some(MediaKind::Raw) {
        return Some(DetectedFormat::Raw);
    }
    Some(detected)
}

#[must_use]
pub fn classify_path_with_magic(path: &Path) -> Option<MediaKind> {
    detect_file_format(path)
        .map(DetectedFormat::kind)
        .or_else(|| classify_path(path))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Write;
    use std::path::Path;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use flate2::Compression;
    use flate2::write::GzEncoder;

    use super::{
        DetectedFormat, MediaKind, RAW_EXTENSIONS, classify_extension, classify_path,
        classify_path_with_magic, detect_file_format, detect_format_from_bytes,
        format_label_from_path, is_supported_path,
    };

    static FORMAT_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = FORMAT_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kadrj_formats_test_{label}_{}_{seq}",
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
    fn classifies_all_spec_categories_case_insensitively() {
        assert_eq!(classify_extension("JPG"), Some(MediaKind::Raster));
        assert_eq!(classify_extension("jif"), Some(MediaKind::Raster));
        assert_eq!(classify_extension("dib"), Some(MediaKind::Raster));
        assert_eq!(classify_extension("rle"), Some(MediaKind::Raster));
        assert_eq!(classify_extension(".jxl"), Some(MediaKind::Raster));
        assert_eq!(classify_extension("HEIC"), Some(MediaKind::Heif));
        assert_eq!(classify_extension("avif"), Some(MediaKind::Heif));
        assert_eq!(classify_extension("webp"), Some(MediaKind::Animated));
        assert_eq!(classify_extension("gif"), Some(MediaKind::Animated));
        assert_eq!(classify_extension("tiff"), Some(MediaKind::MultiPageTiff));
        assert_eq!(classify_extension("btf"), Some(MediaKind::MultiPageTiff));
        assert_eq!(classify_extension("tf8"), Some(MediaKind::MultiPageTiff));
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

    #[test]
    fn detects_magic_bytes_for_images_documents_and_raw() {
        assert_eq!(
            detect_format_from_bytes(&[0xFF, 0xD8, 0xFF, 0xE0]),
            Some(DetectedFormat::Jpeg)
        );
        assert_eq!(
            detect_format_from_bytes(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
            Some(DetectedFormat::Png)
        );
        assert_eq!(
            detect_format_from_bytes(b"GIF89a\x01\x00"),
            Some(DetectedFormat::Gif)
        );
        assert_eq!(
            detect_format_from_bytes(b"RIFF\x20\x00\x00\x00WEBPVP8 "),
            Some(DetectedFormat::Webp)
        );
        let mut bmp = vec![0u8; 20];
        bmp[..2].copy_from_slice(b"BM");
        bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
        assert_eq!(detect_format_from_bytes(&bmp), Some(DetectedFormat::Bmp));
        assert_eq!(detect_format_from_bytes(b"BM not a bmp header"), None);

        assert_eq!(
            detect_format_from_bytes(&[0, 0, 1, 0, 2, 0]),
            Some(DetectedFormat::Ico)
        );
        assert_eq!(
            detect_format_from_bytes(&[0, 0, 2, 0, 1, 0]),
            Some(DetectedFormat::Cur)
        );
        assert_eq!(
            detect_format_from_bytes(b"II*\0\x08\x00\x00\x00"),
            Some(DetectedFormat::Tiff)
        );
        assert_eq!(
            detect_format_from_bytes(b"II+\0\x08\x00\x00\x00"),
            Some(DetectedFormat::Tiff)
        );
        assert_eq!(
            detect_format_from_bytes(b"II*\0\x10\x00\x00\x00CR\x02\x00"),
            Some(DetectedFormat::Raw)
        );
        assert_eq!(
            detect_format_from_bytes(b"FUJIFILMCCD-RAW 0201"),
            Some(DetectedFormat::Raw)
        );
        assert_eq!(
            detect_format_from_bytes(b"\x00\x00\x00\x18ftypcrx \x00\x00\x00\x00crx "),
            Some(DetectedFormat::Raw)
        );
        assert_eq!(
            detect_format_from_bytes(b"\x00\x00\x00\x1Cftypmif1\x00\x00\x00\x00miafavif"),
            Some(DetectedFormat::Avif)
        );
        assert_eq!(
            detect_format_from_bytes(b"\x00\x00\x00\x18ftypheic\x00\x00\x00\x00mif1"),
            Some(DetectedFormat::Heif)
        );
        assert_eq!(
            detect_format_from_bytes(b"\x00\x00\x00\x18ftypmp42\x00\x00\x00\x00isom"),
            None
        );
        assert_eq!(
            detect_format_from_bytes(b"%PDF-1.7\n"),
            Some(DetectedFormat::Pdf)
        );
        assert_eq!(
            detect_format_from_bytes(b"<?xml version=\"1.0\"?><svg width=\"10\"></svg>"),
            Some(DetectedFormat::Svg)
        );
        assert_eq!(
            detect_format_from_bytes(b"P6\n# comment\n4 4\n255\n"),
            Some(DetectedFormat::Pnm)
        );

        let mut svgz_enc = GzEncoder::new(Vec::new(), Compression::default());
        svgz_enc
            .write_all(b"<svg width=\"16\" height=\"16\"/>")
            .unwrap();
        let svgz_bytes = svgz_enc.finish().unwrap();
        assert_eq!(
            detect_format_from_bytes(&svgz_bytes),
            Some(DetectedFormat::Svgz)
        );

        let mut tar_gz = GzEncoder::new(Vec::new(), Compression::default());
        tar_gz
            .write_all(b"plain archive payload without vector tag")
            .unwrap();
        assert_eq!(detect_format_from_bytes(&tar_gz.finish().unwrap()), None);
    }

    #[test]
    fn detect_file_format_handles_mismatched_extensionless_and_tiff_based_raw() {
        let dir = TempDir::new("file_magic");
        let renamed_png = dir.path.join("disguised.jpg");
        fs::write(
            &renamed_png,
            [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
        )
        .unwrap();
        assert_eq!(detect_file_format(&renamed_png), Some(DetectedFormat::Png));
        assert!(!DetectedFormat::Png.matches_extension("jpg"));

        let no_ext_pdf = dir.path.join("manual");
        fs::write(&no_ext_pdf, b"%PDF-1.5\n").unwrap();
        assert_eq!(classify_path_with_magic(&no_ext_pdf), Some(MediaKind::Pdf));

        let nef_raw = dir.path.join("camera.nef");
        fs::write(&nef_raw, b"MM\0*\x00\x00\x00\x08").unwrap();
        assert_eq!(detect_file_format(&nef_raw), Some(DetectedFormat::Raw));
    }
}
