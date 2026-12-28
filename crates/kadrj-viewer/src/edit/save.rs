//! Atomic image saving with per-file serialization locks, `.svg`/RAW overwrite protection,
//! and optional recycle-bin backup of the replaced original.

use std::collections::HashMap;
use std::error::Error;
use std::fmt;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use image::{DynamicImage, ImageFormat};
use kadrj_platform::{TrashError, move_to_trash};
use kadrj_resizer::encode::encode_to_temp_file;
use kadrj_resizer::fs_ops::{
    commit_temp_file, next_temp_path, normalize_key, save_bytes_atomic, to_fs_path,
};
pub use kadrj_resizer::heif_io::has_hevc_encoder;
use kadrj_resizer::heif_io::{
    HeifError, HeifRefusalReason, HeifRgbaInput, inspect_heif_file, rotate_heif_file_lossless,
    save_heif_rgba_atomic,
};
use kadrj_resizer::image_io::flatten_to_rgb_white;
use kadrj_resizer::jpeg_opt::{encode_jpeg_rgb_to_vec, estimate_jpeg_quality};
use kadrj_resizer::settings::{MessageLocale, OutputFormat, ResizerSettings};
use kadrj_resizer::tiff_io::TiffRgbaPage;
use kadrj_resizer::tiff_write::{
    BackupCallback, TiffWriteError, TiffWriteOutcome, delete_tiff_page, replace_tiff_page_rgba,
    rotate_tiff_page_lossless,
};

use crate::decode::RgbaFrame;
use crate::formats::{DetectedFormat, MediaKind, classify_path, detect_file_format};

use super::rgba_frame_to_dynamic;

pub const DEFAULT_EDIT_JPEG_QUALITY: u8 = 92;
const DEFAULT_EDIT_WEBP_QUALITY: u8 = 92;
const DEFAULT_EDIT_AVIF_QUALITY: u8 = 85;
const DEFAULT_EDIT_HEIF_QUALITY: u8 = 88;

static FILE_SAVE_LOCKS: LazyLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveFormat {
    Jpg,
    Png,
    Webp,
    Avif,
    Heif,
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
            "heic" | "heif" | "hif" => Some(Self::Heif),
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
            DetectedFormat::Heif => Some(Self::Heif),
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
            Self::Heif => "heic",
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
    HeifLivePhoto,
    HeifCleanAperture,
    HeifExternalRef,
    HeifEncoderUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverwriteOp {
    /// Pure quarter-turn rotation (`±90°` / `180°`).
    RotationOnly,
    /// Pixel-modifying edits (crop, horizon, flip, resize, compression).
    PixelEdit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SavePolicy {
    Overwrite(SaveFormat),
    RequireSaveAs(SaveAsReason),
    Blocked(SaveAsReason),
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
pub struct TiffPageSaveOutcome {
    pub path: PathBuf,
    pub bytes_written: u64,
    pub page_count: usize,
    pub is_bigtiff: bool,
    pub backed_up_original: bool,
}

impl TiffPageSaveOutcome {
    #[must_use]
    pub fn into_save_outcome(self) -> SaveOutcome {
        SaveOutcome {
            path: self.path,
            format: SaveFormat::Tiff,
            bytes_written: self.bytes_written,
            backed_up_original: self.backed_up_original,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveError {
    RequiresSaveAs(SaveAsReason),
    UnsupportedFormat(String),
    BackupFailed(String),
    EncodeFailed(String),
    IoFailed(String),
    Cancelled,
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
            Self::Cancelled => write!(formatter, "save cancelled"),
        }
    }
}

impl Error for SaveError {}

const fn protected_policy(op: OverwriteOp, reason: SaveAsReason) -> SavePolicy {
    match op {
        OverwriteOp::RotationOnly => SavePolicy::Blocked(reason),
        OverwriteOp::PixelEdit => SavePolicy::RequireSaveAs(reason),
    }
}

const fn map_heif_refusal(reason: HeifRefusalReason) -> SaveAsReason {
    match reason {
        HeifRefusalReason::HasMovieTrack => SaveAsReason::HeifLivePhoto,
        HeifRefusalReason::HasCleanAperture => SaveAsReason::HeifCleanAperture,
        HeifRefusalReason::ExternalDataReference => SaveAsReason::HeifExternalRef,
        HeifRefusalReason::UnsupportedStructure => SaveAsReason::UnsupportedFormat,
    }
}

fn heif_overwrite_policy(path: &Path, op: OverwriteOp, file_exists: bool) -> SavePolicy {
    if file_exists {
        match inspect_heif_file(path) {
            Ok(_) => {}
            Err(HeifError::Refused(HeifRefusalReason::HasCleanAperture))
                if op == OverwriteOp::PixelEdit => {}
            Err(HeifError::Refused(reason)) => {
                return SavePolicy::RequireSaveAs(map_heif_refusal(reason));
            }
            Err(_) => return SavePolicy::RequireSaveAs(SaveAsReason::UnsupportedFormat),
        }
    }
    match op {
        OverwriteOp::RotationOnly => SavePolicy::Overwrite(SaveFormat::Heif),
        OverwriteOp::PixelEdit => {
            if has_hevc_encoder() {
                SavePolicy::Overwrite(SaveFormat::Heif)
            } else {
                SavePolicy::RequireSaveAs(SaveAsReason::HeifEncoderUnavailable)
            }
        }
    }
}

fn avif_overwrite_policy(path: &Path, op: OverwriteOp, file_exists: bool) -> SavePolicy {
    if file_exists {
        match inspect_heif_file(path) {
            Ok(_) => {}
            Err(HeifError::Refused(HeifRefusalReason::HasMovieTrack)) => {
                return protected_policy(op, SaveAsReason::Animated);
            }
            Err(HeifError::Refused(HeifRefusalReason::HasCleanAperture))
                if op == OverwriteOp::PixelEdit => {}
            Err(HeifError::Refused(reason)) => {
                return SavePolicy::RequireSaveAs(map_heif_refusal(reason));
            }
            Err(_) => {
                if op == OverwriteOp::RotationOnly {
                    return SavePolicy::RequireSaveAs(SaveAsReason::UnsupportedFormat);
                }
            }
        }
    }
    SavePolicy::Overwrite(SaveFormat::Avif)
}

#[must_use]
pub fn overwrite_policy(path: &Path, is_animated: bool, page_count: usize) -> SavePolicy {
    overwrite_policy_for(path, is_animated, page_count, OverwriteOp::PixelEdit)
}

#[must_use]
pub fn overwrite_policy_for(
    path: &Path,
    is_animated: bool,
    page_count: usize,
    op: OverwriteOp,
) -> SavePolicy {
    if is_animated {
        return protected_policy(op, SaveAsReason::Animated);
    }
    if let Some(detected) = detect_file_format(path) {
        match detected.kind() {
            MediaKind::VectorSvg => return protected_policy(op, SaveAsReason::VectorSvg),
            MediaKind::Raw => return protected_policy(op, SaveAsReason::CameraRaw),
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
        if page_count > 1 && detected != DetectedFormat::Tiff {
            return SavePolicy::RequireSaveAs(SaveAsReason::MultiPageContainer);
        }
        if detected == DetectedFormat::Heif {
            return heif_overwrite_policy(path, op, true);
        }
        if detected == DetectedFormat::Avif {
            return avif_overwrite_policy(path, op, true);
        }
        return SaveFormat::from_path(path).map_or(
            SavePolicy::RequireSaveAs(SaveAsReason::UnsupportedFormat),
            SavePolicy::Overwrite,
        );
    }
    match classify_path(path) {
        Some(MediaKind::VectorSvg) => protected_policy(op, SaveAsReason::VectorSvg),
        Some(MediaKind::Raw) => protected_policy(op, SaveAsReason::CameraRaw),
        Some(MediaKind::Pdf) => SavePolicy::RequireSaveAs(SaveAsReason::Document),
        Some(MediaKind::Heif) => match SaveFormat::from_path(path) {
            Some(SaveFormat::Heif) => heif_overwrite_policy(path, op, false),
            Some(fmt) => SavePolicy::Overwrite(fmt),
            None => SavePolicy::RequireSaveAs(SaveAsReason::UnsupportedFormat),
        },
        Some(MediaKind::MultiPageTiff) => SaveFormat::from_path(path).map_or(
            SavePolicy::RequireSaveAs(SaveAsReason::UnsupportedFormat),
            SavePolicy::Overwrite,
        ),
        _ => {
            if page_count > 1 {
                return SavePolicy::RequireSaveAs(SaveAsReason::MultiPageContainer);
            }
            SaveFormat::from_path(path).map_or(
                SavePolicy::RequireSaveAs(SaveAsReason::UnsupportedFormat),
                SavePolicy::Overwrite,
            )
        }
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
    let ext = if matches!(detected, Some(DetectedFormat::Heif | DetectedFormat::Raw)) {
        "jpg"
    } else if let Some(fmt) = detected.and_then(SaveFormat::from_detected) {
        fmt.extension()
    } else if detected.is_some() {
        "png"
    } else if SaveFormat::from_path(path) == Some(SaveFormat::Heif)
        || classify_path(path) == Some(MediaKind::Raw)
    {
        "jpg"
    } else if let Some(fmt) = SaveFormat::from_path(path) {
        fmt.extension()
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
        SaveFormat::Heif => DEFAULT_EDIT_HEIF_QUALITY,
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
        SaveFormat::Png | SaveFormat::Webp | SaveFormat::Avif | SaveFormat::Heif => Err(
            SaveError::EncodeFailed("format uses dedicated encoder".to_string()),
        ),
    }
}

fn backup_existing_to_trash_raw(target_path: &Path) -> Result<bool, String> {
    if !to_fs_path(target_path).is_file() {
        return Ok(false);
    }
    match move_to_trash(target_path) {
        Ok(()) => Ok(true),
        Err(TrashError::PathNotFound(_)) => Ok(false),
        Err(err) => Err(err.to_string()),
    }
}

fn backup_existing_to_trash(target_path: &Path) -> Result<bool, SaveError> {
    backup_existing_to_trash_raw(target_path).map_err(SaveError::BackupFailed)
}

#[derive(Clone, Copy)]
struct EncodeWriteSpec {
    format: SaveFormat,
    quality: u8,
    backup_original_to_trash: bool,
}

fn is_cancelled(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::Relaxed)
}

fn encode_temp_with_heartbeat(
    img: &DynamicImage,
    parent: &Path,
    settings: &ResizerSettings,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(u8),
) -> Result<(PathBuf, u64), SaveError> {
    if settings.format != OutputFormat::Avif {
        return encode_to_temp_file(img, parent, settings, MessageLocale::En)
            .map_err(|err| SaveError::EncodeFailed(err.to_string()));
    }
    let pixels = u64::from(img.width()).saturating_mul(u64::from(img.height()));
    let est_ms = (pixels / 4_000).clamp(600, 15_000) as f64;
    let started = Instant::now();
    let (tx, rx) = mpsc::channel();
    let encoded = thread::scope(|scope| {
        let worker = scope.spawn(move || {
            let res = encode_to_temp_file(img, parent, settings, MessageLocale::En)
                .map_err(|err| err.to_string());
            let _ = tx.send(());
            res
        });
        let mut last_pct = 15u8;
        loop {
            match rx.recv_timeout(Duration::from_millis(80)) {
                Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if is_cancelled(cancel) {
                        continue;
                    }
                    let elapsed = started.elapsed().as_secs_f64() * 1000.0;
                    let frac = elapsed / (elapsed + est_ms);
                    let pct = 15u8.saturating_add((frac * 63.0).round() as u8).min(78);
                    if pct > last_pct {
                        last_pct = pct;
                        on_progress(pct);
                    }
                }
            }
        }
        worker
            .join()
            .map_err(|_| "AVIF encoder thread panicked".to_string())?
    });
    encoded.map_err(SaveError::EncodeFailed)
}

fn write_temp_file_format(
    img: &DynamicImage,
    target_path: &Path,
    out_fmt: OutputFormat,
    spec: EncodeWriteSpec,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(u8),
) -> Result<(u64, bool), SaveError> {
    if is_cancelled(cancel) {
        return Err(SaveError::Cancelled);
    }
    on_progress(15);
    let parent = target_path.parent().unwrap_or_else(|| Path::new(""));
    let settings = ResizerSettings {
        format: out_fmt,
        quality: spec.quality,
        ..ResizerSettings::default()
    };
    let (tmp_path, out_bytes) =
        encode_temp_with_heartbeat(img, parent, &settings, cancel, on_progress)?;
    on_progress(80);
    if is_cancelled(cancel) {
        let _ = fs::remove_file(to_fs_path(&tmp_path));
        return Err(SaveError::Cancelled);
    }
    let backed_up = if spec.backup_original_to_trash {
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
    commit_temp_file(&tmp_path, target_path).map_err(|err| SaveError::IoFailed(err.to_string()))?;
    on_progress(100);
    Ok((out_bytes, backed_up))
}

fn write_memory_format(
    img: &DynamicImage,
    target_path: &Path,
    spec: EncodeWriteSpec,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(u8),
) -> Result<(u64, bool), SaveError> {
    if is_cancelled(cancel) {
        return Err(SaveError::Cancelled);
    }
    on_progress(15);
    let bytes = encode_in_memory(img, spec.format, spec.quality)?;
    let out_bytes = bytes.len() as u64;
    on_progress(75);
    if is_cancelled(cancel) {
        return Err(SaveError::Cancelled);
    }
    if spec.backup_original_to_trash {
        let parent = target_path.parent().unwrap_or_else(|| Path::new(""));
        let tmp_path = next_temp_path(parent);
        let fs_tmp = to_fs_path(&tmp_path);
        if let Err(err) = fs::write(&fs_tmp, &bytes) {
            let _ = fs::remove_file(&fs_tmp);
            return Err(SaveError::IoFailed(err.to_string()));
        }
        on_progress(90);
        if is_cancelled(cancel) {
            let _ = fs::remove_file(&fs_tmp);
            return Err(SaveError::Cancelled);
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
        on_progress(100);
        return Ok((out_bytes, backed_up));
    }

    save_bytes_atomic(&bytes, target_path).map_err(|err| SaveError::IoFailed(err.to_string()))?;
    on_progress(100);
    Ok((out_bytes, false))
}

fn write_heif_format(
    img: &DynamicImage,
    target_path: &Path,
    spec: EncodeWriteSpec,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(u8),
) -> Result<(u64, bool), SaveError> {
    let rgba = img.to_rgba8();
    let input = HeifRgbaInput {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.as_raw(),
        quality: spec.quality,
    };
    let mut backup_cb = backup_existing_to_trash_raw;
    let backup = spec
        .backup_original_to_trash
        .then_some(&mut backup_cb as BackupCallback<'_>);
    let out = save_heif_rgba_atomic(target_path, input, backup, cancel, |pct| {
        on_progress(pct);
    })
    .map_err(map_heif_error)?;
    Ok((out.bytes_written, out.backed_up_original))
}

fn write_encoded_to_target(
    img: &DynamicImage,
    target_path: &Path,
    format: SaveFormat,
    options: SaveImageOptions,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(u8),
) -> Result<(u64, bool), SaveError> {
    let spec = EncodeWriteSpec {
        format,
        quality: resolve_quality(format, target_path, options.quality_override),
        backup_original_to_trash: options.backup_original_to_trash,
    };
    if format == SaveFormat::Heif {
        return write_heif_format(img, target_path, spec, cancel, on_progress);
    }
    let resizer_fmt = match format {
        SaveFormat::Png => Some(OutputFormat::Png),
        SaveFormat::Webp => Some(OutputFormat::Webp),
        SaveFormat::Avif => Some(OutputFormat::Avif),
        SaveFormat::Jpg
        | SaveFormat::Bmp
        | SaveFormat::Tiff
        | SaveFormat::Qoi
        | SaveFormat::Heif => None,
    };
    if let Some(out_fmt) = resizer_fmt {
        write_temp_file_format(img, target_path, out_fmt, spec, cancel, on_progress)
    } else {
        write_memory_format(img, target_path, spec, cancel, on_progress)
    }
}

pub fn save_edited_image(
    img: &DynamicImage,
    target_path: &Path,
    options: SaveImageOptions,
) -> Result<SaveOutcome, SaveError> {
    let never_cancel = AtomicBool::new(false);
    save_edited_image_with_progress(img, target_path, options, &never_cancel, |_| {})
}

pub fn save_edited_image_with_progress(
    img: &DynamicImage,
    target_path: &Path,
    options: SaveImageOptions,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u8),
) -> Result<SaveOutcome, SaveError> {
    if is_cancelled(cancel) {
        return Err(SaveError::Cancelled);
    }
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
        if is_cancelled(cancel) {
            return Err(SaveError::Cancelled);
        }
        let (bytes_written, backed_up_original) =
            write_encoded_to_target(img, target_path, format, options, cancel, &mut on_progress)?;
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
    let never_cancel = AtomicBool::new(false);
    save_rgba_frame_with_progress(frame, target_path, options, &never_cancel, |_| {})
}

pub fn save_rgba_frame_with_progress(
    frame: &RgbaFrame,
    target_path: &Path,
    options: SaveImageOptions,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u8),
) -> Result<SaveOutcome, SaveError> {
    if is_cancelled(cancel) {
        return Err(SaveError::Cancelled);
    }
    on_progress(5);
    let img = rgba_frame_to_dynamic(frame)
        .ok_or_else(|| SaveError::EncodeFailed("invalid RGBA frame buffer".to_string()))?;
    save_edited_image_with_progress(&img, target_path, options, cancel, on_progress)
}

fn map_tiff_write_error(err: TiffWriteError) -> SaveError {
    match err {
        TiffWriteError::Cancelled => SaveError::Cancelled,
        TiffWriteError::BackupFailed(msg) => SaveError::BackupFailed(msg),
        TiffWriteError::IoFailed(msg) => SaveError::IoFailed(msg),
        TiffWriteError::PageOutOfBounds { .. }
        | TiffWriteError::CannotDeleteLastPage
        | TiffWriteError::InvalidFrame(_)
        | TiffWriteError::ParseFailed(_)
        | TiffWriteError::VerifyFailed(_) => SaveError::EncodeFailed(err.to_string()),
    }
}

fn build_tiff_save_outcome(path: &Path, out: &TiffWriteOutcome) -> TiffPageSaveOutcome {
    TiffPageSaveOutcome {
        path: path.to_path_buf(),
        bytes_written: out.bytes_written,
        page_count: out.page_count,
        is_bigtiff: out.is_bigtiff,
        backed_up_original: out.backed_up_original,
    }
}

pub fn rotate_tiff_page_with_progress(
    target_path: &Path,
    page_index: usize,
    quarter_turns_cw: u8,
    backup_original_to_trash: bool,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u8),
) -> Result<TiffPageSaveOutcome, SaveError> {
    if is_cancelled(cancel) {
        return Err(SaveError::Cancelled);
    }
    with_file_save_lock(target_path, || {
        if is_cancelled(cancel) {
            return Err(SaveError::Cancelled);
        }
        let mut backup_cb = backup_existing_to_trash_raw;
        let backup = backup_original_to_trash.then_some(&mut backup_cb as BackupCallback<'_>);
        let out = rotate_tiff_page_lossless(
            target_path,
            page_index,
            quarter_turns_cw,
            backup,
            cancel,
            &mut on_progress,
        )
        .map_err(map_tiff_write_error)?;
        Ok(build_tiff_save_outcome(target_path, &out))
    })
}

pub fn replace_tiff_page_with_progress(
    frame: &RgbaFrame,
    target_path: &Path,
    page_index: usize,
    backup_original_to_trash: bool,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u8),
) -> Result<TiffPageSaveOutcome, SaveError> {
    if is_cancelled(cancel) {
        return Err(SaveError::Cancelled);
    }
    let tiff_page = TiffRgbaPage {
        width: frame.width,
        height: frame.height,
        pixels: frame.to_pixels_vec(),
    };
    with_file_save_lock(target_path, || {
        if is_cancelled(cancel) {
            return Err(SaveError::Cancelled);
        }
        let mut backup_cb = backup_existing_to_trash_raw;
        let backup = backup_original_to_trash.then_some(&mut backup_cb as BackupCallback<'_>);
        let out = replace_tiff_page_rgba(
            target_path,
            page_index,
            &tiff_page,
            backup,
            cancel,
            &mut on_progress,
        )
        .map_err(map_tiff_write_error)?;
        Ok(build_tiff_save_outcome(target_path, &out))
    })
}

pub fn delete_tiff_page_with_progress(
    target_path: &Path,
    page_index: usize,
    backup_original_to_trash: bool,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u8),
) -> Result<TiffPageSaveOutcome, SaveError> {
    if is_cancelled(cancel) {
        return Err(SaveError::Cancelled);
    }
    with_file_save_lock(target_path, || {
        if is_cancelled(cancel) {
            return Err(SaveError::Cancelled);
        }
        let mut backup_cb = backup_existing_to_trash_raw;
        let backup = backup_original_to_trash.then_some(&mut backup_cb as BackupCallback<'_>);
        let out = delete_tiff_page(target_path, page_index, backup, cancel, &mut on_progress)
            .map_err(map_tiff_write_error)?;
        Ok(build_tiff_save_outcome(target_path, &out))
    })
}

fn map_heif_error(err: HeifError) -> SaveError {
    match err {
        HeifError::Cancelled => SaveError::Cancelled,
        HeifError::Refused(reason) => SaveError::RequiresSaveAs(map_heif_refusal(reason)),
        HeifError::EncodeUnavailable => {
            SaveError::RequiresSaveAs(SaveAsReason::HeifEncoderUnavailable)
        }
        HeifError::BackupFailed(msg) => SaveError::BackupFailed(msg),
        HeifError::IoFailed(msg) => SaveError::IoFailed(msg),
        HeifError::ParseFailed(_) | HeifError::VerifyFailed(_) | HeifError::EncodeFailed(_) => {
            SaveError::EncodeFailed(err.to_string())
        }
    }
}

/// Losslessly rotates a `HEIC` / `HEIF` (`HIF`) or static `AVIF` file on disk by `quarter_turns_cw` clockwise
/// 90-degree increments under the per-file save lock.
pub fn rotate_heif_with_progress(
    target_path: &Path,
    quarter_turns_cw: u8,
    backup_original_to_trash: bool,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u8),
) -> Result<SaveOutcome, SaveError> {
    if is_cancelled(cancel) {
        return Err(SaveError::Cancelled);
    }
    with_file_save_lock(target_path, || {
        if is_cancelled(cancel) {
            return Err(SaveError::Cancelled);
        }
        let mut backup_cb = backup_existing_to_trash_raw;
        let backup = backup_original_to_trash.then_some(&mut backup_cb as BackupCallback<'_>);
        let out = rotate_heif_file_lossless(
            target_path,
            quarter_turns_cw,
            backup,
            cancel,
            &mut on_progress,
        )
        .map_err(map_heif_error)?;
        let format = SaveFormat::from_path(target_path).unwrap_or(SaveFormat::Heif);
        Ok(SaveOutcome {
            path: target_path.to_path_buf(),
            format,
            bytes_written: out.bytes_written,
            backed_up_original: out.backed_up_original,
        })
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use image::{DynamicImage, GenericImageView, Rgba, RgbaImage};
    use tiff::encoder::TiffEncoder;
    use tiff::encoder::colortype::RGB8;

    use super::{
        OverwriteOp, SaveAsReason, SaveError, SaveFormat, SaveImageOptions, SavePolicy,
        delete_tiff_page_with_progress, has_hevc_encoder, overwrite_policy, overwrite_policy_for,
        replace_tiff_page_with_progress, rotate_heif_with_progress, rotate_tiff_page_with_progress,
        save_edited_image, save_rgba_frame_with_progress, suggest_save_as_filename,
    };
    use crate::decode::{LazyTiffDocument, RgbaFrame};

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
            SavePolicy::Overwrite(SaveFormat::Tiff)
        );
        assert_eq!(
            overwrite_policy(Path::new("icons.ico"), false, 4),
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

    #[test]
    fn overwrite_policy_for_distinguishes_rotation_from_pixel_edit() {
        assert_eq!(
            overwrite_policy_for(Path::new("logo.svg"), false, 1, OverwriteOp::RotationOnly),
            SavePolicy::Blocked(SaveAsReason::VectorSvg)
        );
        assert_eq!(
            overwrite_policy_for(Path::new("logo.svg"), false, 1, OverwriteOp::PixelEdit),
            SavePolicy::RequireSaveAs(SaveAsReason::VectorSvg)
        );
        assert_eq!(
            overwrite_policy_for(Path::new("shot.cr3"), false, 1, OverwriteOp::RotationOnly),
            SavePolicy::Blocked(SaveAsReason::CameraRaw)
        );
        assert_eq!(
            overwrite_policy_for(Path::new("anim.gif"), true, 1, OverwriteOp::RotationOnly),
            SavePolicy::Blocked(SaveAsReason::Animated)
        );
        assert_eq!(
            overwrite_policy_for(Path::new("scan.tif"), false, 3, OverwriteOp::RotationOnly),
            SavePolicy::Overwrite(SaveFormat::Tiff)
        );
        assert_eq!(
            overwrite_policy_for(Path::new("photo.png"), false, 1, OverwriteOp::RotationOnly),
            SavePolicy::Overwrite(SaveFormat::Png)
        );
    }

    #[test]
    fn save_rgba_frame_with_progress_honors_cancel_without_leaving_temp_files() {
        let dir = TempDir::new("cancel");
        let frame = RgbaFrame::new(8, 8, vec![120u8; 8 * 8 * 4]).unwrap();
        let png_target = dir.path.join("sample.png");
        let sentinel = b"original-png-bytes";
        fs::write(&png_target, sentinel).unwrap();

        let pre_cancel = AtomicBool::new(true);
        let pre_res = save_rgba_frame_with_progress(
            &frame,
            &png_target,
            SaveImageOptions::default(),
            &pre_cancel,
            |_| {},
        );
        assert_eq!(pre_res, Err(SaveError::Cancelled));
        assert_eq!(fs::read(&png_target).unwrap(), sentinel);

        let mid_cancel = AtomicBool::new(false);
        let mut seen = Vec::new();
        let mid_res = save_rgba_frame_with_progress(
            &frame,
            &png_target,
            SaveImageOptions::default(),
            &mid_cancel,
            |pct| {
                seen.push(pct);
                if pct >= 80 {
                    mid_cancel.store(true, Ordering::Relaxed);
                }
            },
        );
        assert_eq!(mid_res, Err(SaveError::Cancelled));
        assert_eq!(fs::read(&png_target).unwrap(), sentinel);
        let entries: Vec<_> = fs::read_dir(&dir.path).unwrap().collect();
        assert_eq!(entries.len(), 1);

        let ok_cancel = AtomicBool::new(false);
        let mut ok_steps = Vec::new();
        let ok_res = save_rgba_frame_with_progress(
            &frame,
            &png_target,
            SaveImageOptions::default(),
            &ok_cancel,
            |pct| ok_steps.push(pct),
        );
        assert!(ok_res.is_ok());
        assert_eq!(ok_steps.last().copied(), Some(100));
    }

    #[test]
    fn tiff_page_save_wrappers_rotate_replace_delete_and_honor_cancel() {
        let dir = TempDir::new("tiff_wrappers");
        let tiff_path = dir.path.join("multi.tif");
        {
            let mut file = fs::File::create(&tiff_path).unwrap();
            let mut enc = TiffEncoder::new(&mut file).unwrap();
            enc.write_image::<RGB8>(12, 8, &[200, 20, 20].repeat(12 * 8))
                .unwrap();
            enc.write_image::<RGB8>(16, 10, &[20, 200, 20].repeat(16 * 10))
                .unwrap();
        }
        let cancel = AtomicBool::new(false);
        let rot = rotate_tiff_page_with_progress(&tiff_path, 0, 1, false, &cancel, |_| {}).unwrap();
        assert_eq!(rot.page_count, 2);
        assert_eq!(
            LazyTiffDocument::open(&tiff_path)
                .unwrap()
                .page_dimensions(0),
            Some((8, 12))
        );

        let replacement = RgbaFrame::new(6, 4, [40, 80, 180, 255].repeat(24)).unwrap();
        let rep =
            replace_tiff_page_with_progress(&replacement, &tiff_path, 1, false, &cancel, |_| {})
                .unwrap();
        assert_eq!(rep.page_count, 2);
        let doc = LazyTiffDocument::open(&tiff_path).unwrap();
        let p1 = doc.decode_page(1).unwrap();
        assert_eq!((p1.width, p1.height), (6, 4));
        assert_eq!(&p1.as_bytes()[0..4], &[40, 80, 180, 255]);

        let pre_cancel = AtomicBool::new(true);
        assert_eq!(
            delete_tiff_page_with_progress(&tiff_path, 0, false, &pre_cancel, |_| {}),
            Err(SaveError::Cancelled)
        );

        let del = delete_tiff_page_with_progress(&tiff_path, 0, false, &cancel, |_| {}).unwrap();
        assert_eq!(del.page_count, 1);
        let after_del = LazyTiffDocument::open(&tiff_path).unwrap();
        assert_eq!(after_del.page_count(), 1);
        assert_eq!(after_del.page_dimensions(0), Some((6, 4)));
        let save_out = del.into_save_outcome();
        assert_eq!(save_out.format, SaveFormat::Tiff);
    }

    fn make_bmff_box(box_type: [u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + payload.len());
        out.extend_from_slice(&((8 + payload.len()) as u32).to_be_bytes());
        out.extend_from_slice(&box_type);
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn heif_policy_suggest_filename_and_rotation_wrapper_cover_refusals_and_encoder() {
        assert_eq!(
            suggest_save_as_filename(Some(Path::new("shot.heic"))),
            "shot.jpg"
        );
        assert_eq!(
            suggest_save_as_filename(Some(Path::new("camera.hif"))),
            "camera.jpg"
        );
        assert_eq!(
            overwrite_policy_for(Path::new("shot.heic"), false, 1, OverwriteOp::RotationOnly),
            SavePolicy::Overwrite(SaveFormat::Heif)
        );
        let expected_pixel = if has_hevc_encoder() {
            SavePolicy::Overwrite(SaveFormat::Heif)
        } else {
            SavePolicy::RequireSaveAs(SaveAsReason::HeifEncoderUnavailable)
        };
        assert_eq!(
            overwrite_policy_for(Path::new("shot.heic"), false, 1, OverwriteOp::PixelEdit),
            expected_pixel
        );

        let dir = TempDir::new("heif_policy");
        let live_path = dir.path.join("live.heic");
        let mut live_bytes = make_bmff_box(*b"ftyp", b"heic\0\0\0\0mif1heic");
        live_bytes.extend_from_slice(&make_bmff_box(*b"moov", &[]));
        fs::write(&live_path, &live_bytes).unwrap();
        assert_eq!(
            overwrite_policy_for(&live_path, false, 1, OverwriteOp::RotationOnly),
            SavePolicy::RequireSaveAs(SaveAsReason::HeifLivePhoto)
        );
        assert_eq!(
            overwrite_policy_for(&live_path, false, 1, OverwriteOp::PixelEdit),
            SavePolicy::RequireSaveAs(SaveAsReason::HeifLivePhoto)
        );

        let pre_cancel = AtomicBool::new(true);
        assert_eq!(
            rotate_heif_with_progress(&live_path, 1, false, &pre_cancel, |_| {}),
            Err(SaveError::Cancelled)
        );

        if has_hevc_encoder() {
            let heic_path = dir.path.join("real.heic");
            let frame = RgbaFrame::new(128, 64, [60, 120, 200, 255].repeat(128 * 64)).unwrap();
            let cancel = AtomicBool::new(false);
            let saved = save_rgba_frame_with_progress(
                &frame,
                &heic_path,
                SaveImageOptions::default(),
                &cancel,
                |_| {},
            )
            .unwrap();
            assert_eq!(saved.format, SaveFormat::Heif);
            let rotated = rotate_heif_with_progress(&heic_path, 1, false, &cancel, |_| {}).unwrap();
            assert_eq!(rotated.format, SaveFormat::Heif);
        }
    }

    #[test]
    fn avif_policy_and_rotation_wrapper_cover_static_and_animated() {
        let dir = TempDir::new("avif_policy");
        let avif_path = dir.path.join("still.avif");
        let frame = RgbaFrame::new(64, 40, [40, 110, 210, 255].repeat(64 * 40)).unwrap();
        let cancel = AtomicBool::new(false);
        let saved = save_rgba_frame_with_progress(
            &frame,
            &avif_path,
            SaveImageOptions::default(),
            &cancel,
            |_| {},
        )
        .unwrap();
        assert_eq!(saved.format, SaveFormat::Avif);
        assert_eq!(
            overwrite_policy_for(&avif_path, false, 1, OverwriteOp::RotationOnly),
            SavePolicy::Overwrite(SaveFormat::Avif)
        );
        assert_eq!(
            overwrite_policy_for(&avif_path, false, 1, OverwriteOp::PixelEdit),
            SavePolicy::Overwrite(SaveFormat::Avif)
        );
        let rotated = rotate_heif_with_progress(&avif_path, 1, false, &cancel, |_| {}).unwrap();
        assert_eq!(rotated.format, SaveFormat::Avif);

        let animated_path = dir.path.join("clip.avif");
        let anim_bytes = make_bmff_box(*b"ftyp", b"avis\0\0\0\0mif1avis");
        fs::write(&animated_path, &anim_bytes).unwrap();
        assert_eq!(
            overwrite_policy_for(&animated_path, false, 1, OverwriteOp::RotationOnly),
            SavePolicy::Blocked(SaveAsReason::Animated)
        );
        assert_eq!(
            overwrite_policy_for(&animated_path, false, 1, OverwriteOp::PixelEdit),
            SavePolicy::RequireSaveAs(SaveAsReason::Animated)
        );
    }
}
