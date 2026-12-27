//! Atomic image saving with per-file serialization locks, `.svg`/RAW overwrite protection,
//! and optional recycle-bin backup of the replaced original.

use std::collections::HashMap;
use std::error::Error;
use std::fmt;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use image::{DynamicImage, ImageFormat};
use kadrj_platform::{TrashError, move_to_trash};
use kadrj_resizer::encode::encode_to_temp_file;
use kadrj_resizer::fs_ops::{
    commit_temp_file, next_temp_path, normalize_key, save_bytes_atomic, to_fs_path,
};
use kadrj_resizer::image_io::flatten_to_rgb_white;
use kadrj_resizer::jpeg_opt::{encode_jpeg_rgb_to_vec, estimate_jpeg_quality};
use kadrj_resizer::settings::{MessageLocale, OutputFormat, ResizerSettings};

use crate::decode::RgbaFrame;
use crate::formats::{DetectedFormat, MediaKind, classify_path, detect_file_format};

use super::rgba_frame_to_dynamic;

pub const DEFAULT_EDIT_JPEG_QUALITY: u8 = 92;
const DEFAULT_EDIT_WEBP_QUALITY: u8 = 92;
const DEFAULT_EDIT_AVIF_QUALITY: u8 = 85;

static FILE_SAVE_LOCKS: LazyLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveFormat {
    Jpg,
    Png,
    Webp,
    Avif,
    Bmp,
    Tiff,
    Qoi,
}

impl SaveFormat {
    #[must_use]
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.trim().to_ascii_lowercase();
        match ext.as_str() {
            "jpg" | "jpeg" | "jpe" | "jfif" | "jif" => Some(Self::Jpg),
            "png" => Some(Self::Png),
            "webp" => Some(Self::Webp),
            "avif" => Some(Self::Avif),
            "bmp" | "dib" | "rle" => Some(Self::Bmp),
            "tif" | "tiff" | "btf" | "tf8" => Some(Self::Tiff),
            "qoi" => Some(Self::Qoi),
            _ => None,
        }
    }

    #[must_use]
    pub const fn from_detected(fmt: DetectedFormat) -> Option<Self> {
        match fmt {
            DetectedFormat::Jpeg => Some(Self::Jpg),
            DetectedFormat::Png => Some(Self::Png),
            DetectedFormat::Webp => Some(Self::Webp),
            DetectedFormat::Avif => Some(Self::Avif),
            DetectedFormat::Bmp => Some(Self::Bmp),
            DetectedFormat::Tiff => Some(Self::Tiff),
            DetectedFormat::Qoi => Some(Self::Qoi),
            _ => None,
        }
    }

    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Jpg => "jpg",
            Self::Png => "png",
            Self::Webp => "webp",
            Self::Avif => "avif",
            Self::Bmp => "bmp",
            Self::Tiff => "tiff",
            Self::Qoi => "qoi",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveAsReason {
    VectorSvg,
    CameraRaw,
    Animated,
    MultiPageContainer,
    Document,
    ExtensionMismatch,
    UnsupportedFormat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SavePolicy {
    Overwrite(SaveFormat),
    RequireSaveAs(SaveAsReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SaveImageOptions {
    pub backup_original_to_trash: bool,
    pub quality_override: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveOutcome {
    pub path: PathBuf,
    pub format: SaveFormat,
    pub bytes_written: u64,
    pub backed_up_original: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveError {
    RequiresSaveAs(SaveAsReason),
    UnsupportedFormat(String),
    BackupFailed(String),
    EncodeFailed(String),
    IoFailed(String),
}

impl fmt::Display for SaveError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RequiresSaveAs(reason) => {
                write!(
                    formatter,
                    "in-place overwrite blocked ({reason:?}); use Save As"
                )
            }
            Self::UnsupportedFormat(ext) => write!(formatter, "unsupported output format: {ext}"),
            Self::BackupFailed(msg) => write!(formatter, "failed to back up original: {msg}"),
            Self::EncodeFailed(msg) => write!(formatter, "failed to encode image: {msg}"),
            Self::IoFailed(msg) => write!(formatter, "failed to write image file: {msg}"),
        }
    }
}

impl Error for SaveError {}

#[must_use]
pub fn overwrite_policy(path: &Path, is_animated: bool, page_count: usize) -> SavePolicy {
    if is_animated {
        return SavePolicy::RequireSaveAs(SaveAsReason::Animated);
    }
    if page_count > 1 {
        return SavePolicy::RequireSaveAs(SaveAsReason::MultiPageContainer);
    }
    if let Some(detected) = detect_file_format(path) {
        match detected.kind() {
            MediaKind::VectorSvg => return SavePolicy::RequireSaveAs(SaveAsReason::VectorSvg),
            MediaKind::Raw => return SavePolicy::RequireSaveAs(SaveAsReason::CameraRaw),
            MediaKind::Pdf => return SavePolicy::RequireSaveAs(SaveAsReason::Document),
            _ => {}
        }
        let ext_matches = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| detected.matches_extension(ext));
        if !ext_matches {
            return SavePolicy::RequireSaveAs(SaveAsReason::ExtensionMismatch);
        }
        return SaveFormat::from_path(path).map_or(
            SavePolicy::RequireSaveAs(SaveAsReason::UnsupportedFormat),
            SavePolicy::Overwrite,
        );
    }
    match classify_path(path) {
        Some(MediaKind::VectorSvg) => SavePolicy::RequireSaveAs(SaveAsReason::VectorSvg),
        Some(MediaKind::Raw) => SavePolicy::RequireSaveAs(SaveAsReason::CameraRaw),
        Some(MediaKind::Pdf) => SavePolicy::RequireSaveAs(SaveAsReason::Document),
        _ => SaveFormat::from_path(path).map_or(
            SavePolicy::RequireSaveAs(SaveAsReason::UnsupportedFormat),
            SavePolicy::Overwrite,
        ),
    }
}

#[must_use]
pub fn suggest_save_as_filename(source_path: Option<&Path>) -> String {
    let Some(path) = source_path else {
        return "image.png".to_string();
    };
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "image".to_string());
    let detected = detect_file_format(path);
    let ext = if let Some(fmt) = detected.and_then(SaveFormat::from_detected) {
        fmt.extension()
    } else if detected == Some(DetectedFormat::Raw) {
        "jpg"
    } else if detected.is_some() {
        "png"
    } else if let Some(fmt) = SaveFormat::from_path(path) {
        fmt.extension()
    } else if classify_path(path) == Some(MediaKind::Raw) {
        "jpg"
    } else {
        "png"
    };
    format!("{stem}.{ext}")
}

pub fn with_file_save_lock<T>(path: &Path, action: impl FnOnce() -> T) -> T {
    let key = normalize_key(path);
    let file_mutex = {
        let mut map = FILE_SAVE_LOCKS
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if map.len() > 64 {
            map.retain(|_, lock| Arc::strong_count(lock) > 1);
        }
        Arc::clone(map.entry(key).or_insert_with(|| Arc::new(Mutex::new(()))))
    };
    let _guard = file_mutex.lock().unwrap_or_else(PoisonError::into_inner);
    action()
}

fn resolve_quality(format: SaveFormat, target_path: &Path, override_q: Option<u8>) -> u8 {
    if let Some(q) = override_q {
        return q.clamp(1, 100);
    }
    match format {
        SaveFormat::Jpg => {
            if to_fs_path(target_path).is_file() {
                estimate_jpeg_quality(target_path)
                    .map_or(DEFAULT_EDIT_JPEG_QUALITY, |q| q.clamp(75, 96))
            } else {
                DEFAULT_EDIT_JPEG_QUALITY
            }
        }
        SaveFormat::Webp => DEFAULT_EDIT_WEBP_QUALITY,
        SaveFormat::Avif => DEFAULT_EDIT_AVIF_QUALITY,
        SaveFormat::Png | SaveFormat::Bmp | SaveFormat::Tiff | SaveFormat::Qoi => 100,
    }
}

fn encode_in_memory(
    img: &DynamicImage,
    format: SaveFormat,
    quality: u8,
) -> Result<Vec<u8>, SaveError> {
    match format {
        SaveFormat::Jpg => {
            let flat = flatten_to_rgb_white(img);
            encode_jpeg_rgb_to_vec(&flat, quality)
                .map_err(|err| SaveError::EncodeFailed(err.to_string()))
        }
        SaveFormat::Bmp | SaveFormat::Tiff | SaveFormat::Qoi => {
            let img_fmt = match format {
                SaveFormat::Bmp => ImageFormat::Bmp,
                SaveFormat::Tiff => ImageFormat::Tiff,
                SaveFormat::Qoi => ImageFormat::Qoi,
                _ => unreachable!(),
            };
            let mut buf = Vec::new();
            img.write_to(&mut Cursor::new(&mut buf), img_fmt)
                .map_err(|err| SaveError::EncodeFailed(err.to_string()))?;
            Ok(buf)
        }
        SaveFormat::Png | SaveFormat::Webp | SaveFormat::Avif => Err(SaveError::EncodeFailed(
            "format uses temp-file encoder".to_string(),
        )),
    }
}

fn backup_existing_to_trash(target_path: &Path) -> Result<bool, SaveError> {
    if !to_fs_path(target_path).is_file() {
        return Ok(false);
    }
    match move_to_trash(target_path) {
        Ok(()) => Ok(true),
        Err(TrashError::PathNotFound(_)) => Ok(false),
        Err(err) => Err(SaveError::BackupFailed(err.to_string())),
    }
}

fn write_encoded_to_target(
    img: &DynamicImage,
    target_path: &Path,
    format: SaveFormat,
    options: SaveImageOptions,
) -> Result<(u64, bool), SaveError> {
    let parent = target_path.parent().unwrap_or_else(|| Path::new(""));
    let quality = resolve_quality(format, target_path, options.quality_override);
    let resizer_fmt = match format {
        SaveFormat::Png => Some(OutputFormat::Png),
        SaveFormat::Webp => Some(OutputFormat::Webp),
        SaveFormat::Avif => Some(OutputFormat::Avif),
        SaveFormat::Jpg | SaveFormat::Bmp | SaveFormat::Tiff | SaveFormat::Qoi => None,
    };

    if let Some(out_fmt) = resizer_fmt {
        let settings = ResizerSettings {
            format: out_fmt,
            quality,
            ..ResizerSettings::default()
        };
        let (tmp_path, out_bytes) = encode_to_temp_file(img, parent, &settings, MessageLocale::En)
            .map_err(|err| SaveError::EncodeFailed(err.to_string()))?;
        let backed_up = if options.backup_original_to_trash {
            match backup_existing_to_trash(target_path) {
                Ok(flag) => flag,
                Err(err) => {
                    let _ = fs::remove_file(to_fs_path(&tmp_path));
                    return Err(err);
                }
            }
        } else {
            false
        };
        commit_temp_file(&tmp_path, target_path)
            .map_err(|err| SaveError::IoFailed(err.to_string()))?;
        return Ok((out_bytes, backed_up));
    }

    let bytes = encode_in_memory(img, format, quality)?;
    let out_bytes = bytes.len() as u64;
    if options.backup_original_to_trash {
        let tmp_path = next_temp_path(parent);
        let fs_tmp = to_fs_path(&tmp_path);
        if let Err(err) = fs::write(&fs_tmp, &bytes) {
            let _ = fs::remove_file(&fs_tmp);
            return Err(SaveError::IoFailed(err.to_string()));
        }
        let backed_up = match backup_existing_to_trash(target_path) {
            Ok(flag) => flag,
            Err(err) => {
                let _ = fs::remove_file(&fs_tmp);
                return Err(err);
            }
        };
        commit_temp_file(&tmp_path, target_path)
            .map_err(|err| SaveError::IoFailed(err.to_string()))?;
        return Ok((out_bytes, backed_up));
    }

    save_bytes_atomic(&bytes, target_path).map_err(|err| SaveError::IoFailed(err.to_string()))?;
    Ok((out_bytes, false))
}

pub fn save_edited_image(
    img: &DynamicImage,
    target_path: &Path,
    options: SaveImageOptions,
) -> Result<SaveOutcome, SaveError> {
    if classify_path(target_path) == Some(MediaKind::VectorSvg) {
        return Err(SaveError::RequiresSaveAs(SaveAsReason::VectorSvg));
    }
    let format = SaveFormat::from_path(target_path).ok_or_else(|| {
        SaveError::UnsupportedFormat(target_path.extension().map_or_else(
            || "(none)".to_string(),
            |e| e.to_string_lossy().into_owned(),
        ))
    })?;
    with_file_save_lock(target_path, || {
        let (bytes_written, backed_up_original) =
            write_encoded_to_target(img, target_path, format, options)?;
        Ok(SaveOutcome {
            path: target_path.to_path_buf(),
            format,
            bytes_written,
            backed_up_original,
        })
    })
}

pub fn save_rgba_frame(
    frame: &RgbaFrame,
    target_path: &Path,
    options: SaveImageOptions,
) -> Result<SaveOutcome, SaveError> {
    let img = rgba_frame_to_dynamic(frame)
        .ok_or_else(|| SaveError::EncodeFailed("invalid RGBA frame buffer".to_string()))?;
    save_edited_image(&img, target_path, options)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    use image::{DynamicImage, GenericImageView, Rgba, RgbaImage};

    use super::{
        SaveAsReason, SaveError, SaveFormat, SaveImageOptions, SavePolicy, overwrite_policy,
        save_edited_image, suggest_save_as_filename,
    };

    static SAVE_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = SAVE_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kadrj_save_test_{label}_{}_{seq}",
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
    fn overwrite_policy_blocks_svg_raw_animated_and_multipage_containers() {
        assert_eq!(
            overwrite_policy(Path::new("logo.svg"), false, 1),
            SavePolicy::RequireSaveAs(SaveAsReason::VectorSvg)
        );
        assert_eq!(
            overwrite_policy(Path::new("icon.svgz"), false, 1),
            SavePolicy::RequireSaveAs(SaveAsReason::VectorSvg)
        );
        assert_eq!(
            overwrite_policy(Path::new("shot.cr3"), false, 1),
            SavePolicy::RequireSaveAs(SaveAsReason::CameraRaw)
        );
        assert_eq!(
            overwrite_policy(Path::new("anim.webp"), true, 1),
            SavePolicy::RequireSaveAs(SaveAsReason::Animated)
        );
        assert_eq!(
            overwrite_policy(Path::new("scan.tif"), false, 4),
            SavePolicy::RequireSaveAs(SaveAsReason::MultiPageContainer)
        );
        assert_eq!(
            overwrite_policy(Path::new("photo.jpg"), false, 1),
            SavePolicy::Overwrite(SaveFormat::Jpg)
        );
        assert_eq!(
            suggest_save_as_filename(Some(Path::new("vector.svg"))),
            "vector.png"
        );
        assert_eq!(
            suggest_save_as_filename(Some(Path::new("camera.nef"))),
            "camera.jpg"
        );
    }

    #[test]
    fn save_edited_image_writes_atomically_and_refuses_svg_overwrite() {
        let dir = TempDir::new("atomic");
        let img =
            DynamicImage::ImageRgba8(RgbaImage::from_pixel(16, 12, Rgba([20, 120, 220, 255])));

        let svg_target = dir.path.join("vector.svg");
        assert!(matches!(
            save_edited_image(&img, &svg_target, SaveImageOptions::default()),
            Err(SaveError::RequiresSaveAs(SaveAsReason::VectorSvg))
        ));
        assert!(!svg_target.exists());

        for name in ["out.jpg", "out.png", "out.webp", "out.bmp", "out.tiff"] {
            let target = dir.path.join(name);
            let res = save_edited_image(&img, &target, SaveImageOptions::default()).unwrap();
            assert!(res.bytes_written > 0);
            assert_eq!(image::open(&target).unwrap().dimensions(), (16, 12));
        }
    }

    #[test]
    fn overwrite_policy_detects_extension_mismatch_and_disguised_svg() {
        let dir = TempDir::new("mismatch");
        let png_as_jpg = dir.path.join("photo.jpg");
        fs::write(
            &png_as_jpg,
            [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
        )
        .unwrap();
        assert_eq!(
            overwrite_policy(&png_as_jpg, false, 1),
            SavePolicy::RequireSaveAs(SaveAsReason::ExtensionMismatch)
        );
        assert_eq!(suggest_save_as_filename(Some(&png_as_jpg)), "photo.png");

        let no_ext_jpg = dir.path.join("scan_01");
        fs::write(&no_ext_jpg, [0xFF, 0xD8, 0xFF, 0xE0]).unwrap();
        assert_eq!(
            overwrite_policy(&no_ext_jpg, false, 1),
            SavePolicy::RequireSaveAs(SaveAsReason::ExtensionMismatch)
        );
        assert_eq!(suggest_save_as_filename(Some(&no_ext_jpg)), "scan_01.jpg");

        let svg_as_png = dir.path.join("icon.png");
        fs::write(
            &svg_as_png,
            b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8\" height=\"8\"/>",
        )
        .unwrap();
        assert_eq!(
            overwrite_policy(&svg_as_png, false, 1),
            SavePolicy::RequireSaveAs(SaveAsReason::VectorSvg)
        );
    }
}
