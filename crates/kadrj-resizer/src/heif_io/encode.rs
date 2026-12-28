//! Runtime `HEVC` encoder probe and atomic verified `HEIC` / `HEIF` writer via `libheif-rs`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};

use libheif_rs::{
    Channel, ColorSpace, CompressionFormat, EncoderQuality, HeifContext, Image, LibHeif, RgbChroma,
};

use crate::fs_ops::{commit_temp_file, next_temp_path, to_fs_path};
use crate::image_io::decode_heif_bytes;
use crate::settings::MessageLocale;
use crate::tiff_write::BackupCallback;

use super::{HeifError, HeifWriteOutcome};

static HEVC_ENCODER_AVAILABLE: LazyLock<bool> = LazyLock::new(|| {
    let lib_heif = LibHeif::new();
    lib_heif.encoder_for_format(CompressionFormat::Hevc).is_ok()
});

/// Borrowed `RGBA8` image buffer and quality target for `HEIC` / `HEIF` encoding.
#[derive(Debug, Clone, Copy)]
pub struct HeifRgbaInput<'a> {
    pub width: u32,
    pub height: u32,
    pub rgba: &'a [u8],
    pub quality: u8,
}

struct EncodeTempGuard {
    path: PathBuf,
    armed: bool,
}

impl EncodeTempGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for EncodeTempGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(to_fs_path(&self.path));
        }
    }
}

fn is_cancelled(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::Relaxed)
}

/// Returns whether the linked `libheif` runtime provides a working `HEVC` encoder.
/// The probe runs once after `LibHeif::new()` and is cached for the process lifetime.
#[must_use]
pub fn has_hevc_encoder() -> bool {
    *HEVC_ENCODER_AVAILABLE
}

fn validate_rgba_input(input: HeifRgbaInput<'_>) -> Result<(usize, usize), HeifError> {
    if input.width == 0 || input.height == 0 {
        return Err(HeifError::EncodeFailed(
            "HEIF image dimensions must be non-zero".to_string(),
        ));
    }
    let width = input.width as usize;
    let height = input.height as usize;
    let expected_len = width
        .checked_mul(height)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| HeifError::EncodeFailed("HEIF RGBA buffer size overflow".to_string()))?;
    if input.rgba.len() != expected_len {
        return Err(HeifError::EncodeFailed(
            "HEIF RGBA buffer length mismatch".to_string(),
        ));
    }
    Ok((width, height))
}

fn build_heif_image(
    input: HeifRgbaInput<'_>,
    width: usize,
    height: usize,
) -> Result<Image, HeifError> {
    let has_alpha = input.rgba.as_chunks::<4>().0.iter().any(|px| px[3] != 255);
    let (chroma, channels) = if has_alpha {
        (RgbChroma::Rgba, 4usize)
    } else {
        (RgbChroma::Rgb, 3usize)
    };
    let mut heif_img = Image::new(input.width, input.height, ColorSpace::Rgb(chroma))
        .map_err(|err| HeifError::EncodeFailed(err.to_string()))?;
    heif_img
        .create_plane(Channel::Interleaved, input.width, input.height, 8)
        .map_err(|err| HeifError::EncodeFailed(err.to_string()))?;

    let planes = heif_img.planes_mut();
    let interleaved = planes
        .interleaved
        .ok_or_else(|| HeifError::EncodeFailed("missing interleaved HEIF plane".to_string()))?;
    let dst_row_bytes = width
        .checked_mul(channels)
        .ok_or_else(|| HeifError::EncodeFailed("HEIF row stride overflow".to_string()))?;
    let src_row_bytes = width
        .checked_mul(4)
        .ok_or_else(|| HeifError::EncodeFailed("HEIF RGBA row stride overflow".to_string()))?;
    if interleaved.stride < dst_row_bytes {
        return Err(HeifError::EncodeFailed(
            "HEIF plane stride smaller than row".to_string(),
        ));
    }
    for row_idx in 0..height {
        let src_start = row_idx * src_row_bytes;
        let dst_start = row_idx * interleaved.stride;
        let dst_end = dst_start + dst_row_bytes;
        let Some(dst_row) = interleaved.data.get_mut(dst_start..dst_end) else {
            return Err(HeifError::EncodeFailed(
                "HEIF plane buffer truncated".to_string(),
            ));
        };
        let src_row = &input.rgba[src_start..src_start + src_row_bytes];
        if has_alpha {
            dst_row.copy_from_slice(src_row);
        } else {
            for (src_px, dst_px) in src_row
                .as_chunks::<4>()
                .0
                .iter()
                .zip(dst_row.as_chunks_mut::<3>().0.iter_mut())
            {
                dst_px[0] = src_px[0];
                dst_px[1] = src_px[1];
                dst_px[2] = src_px[2];
            }
        }
    }
    Ok(heif_img)
}

/// Encodes an `RGBA8` image into `HEIC` (`HEVC`) bytes via `libheif`.
pub fn encode_heif_rgba(input: HeifRgbaInput<'_>) -> Result<Vec<u8>, HeifError> {
    let (width, height) = validate_rgba_input(input)?;
    if !has_hevc_encoder() {
        return Err(HeifError::EncodeUnavailable);
    }
    let heif_img = build_heif_image(input, width, height)?;
    let lib_heif = LibHeif::new();
    let mut encoder = lib_heif
        .encoder_for_format(CompressionFormat::Hevc)
        .map_err(|_| HeifError::EncodeUnavailable)?;
    encoder
        .set_quality(EncoderQuality::Lossy(input.quality.clamp(1, 100)))
        .map_err(|err| HeifError::EncodeFailed(err.to_string()))?;
    let mut context = HeifContext::new().map_err(|err| HeifError::EncodeFailed(err.to_string()))?;
    context
        .encode_image(&heif_img, &mut encoder, None)
        .map_err(|err| HeifError::EncodeFailed(err.to_string()))?;
    let bytes = context
        .write_to_bytes()
        .map_err(|err| HeifError::EncodeFailed(err.to_string()))?;
    if bytes.is_empty() {
        return Err(HeifError::EncodeFailed(
            "libheif encoder returned empty output".to_string(),
        ));
    }
    Ok(bytes)
}

fn verify_encoded_heif(bytes: &[u8], expected_dims: (u32, u32)) -> Result<(), HeifError> {
    let ctx = HeifContext::read_from_bytes(bytes)
        .map_err(|err| HeifError::VerifyFailed(format!("libheif read failed: {err}")))?;
    let handle = ctx
        .primary_image_handle()
        .map_err(|err| HeifError::VerifyFailed(format!("libheif handle failed: {err}")))?;
    let header_dims = (handle.width(), handle.height());
    if header_dims != expected_dims {
        return Err(HeifError::VerifyFailed(format!(
            "expected {expected_dims:?} from libheif header, got {header_dims:?}"
        )));
    }
    let decoded = decode_heif_bytes(bytes, MessageLocale::En)
        .map_err(|err| HeifError::VerifyFailed(format!("libheif decode failed: {err}")))?;
    let decoded_dims = (decoded.width(), decoded.height());
    if decoded_dims != expected_dims {
        return Err(HeifError::VerifyFailed(format!(
            "expected {expected_dims:?} from libheif decode, got {decoded_dims:?}"
        )));
    }
    Ok(())
}

/// Encodes an `RGBA8` frame as `HEIC` (`HEVC`), verifies the output through `libheif`,
/// optionally backs up the original file, and atomically commits the result to `target_path`.
pub fn save_heif_rgba_atomic(
    target_path: &Path,
    input: HeifRgbaInput<'_>,
    backup_original: Option<BackupCallback<'_>>,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u8),
) -> Result<HeifWriteOutcome, HeifError> {
    if is_cancelled(cancel) {
        return Err(HeifError::Cancelled);
    }
    on_progress(5);
    let _ = validate_rgba_input(input)?;
    if !has_hevc_encoder() {
        return Err(HeifError::EncodeUnavailable);
    }
    on_progress(15);
    let encoded = encode_heif_rgba(input)?;
    on_progress(60);
    if is_cancelled(cancel) {
        return Err(HeifError::Cancelled);
    }
    verify_encoded_heif(&encoded, (input.width, input.height))?;
    on_progress(80);
    if is_cancelled(cancel) {
        return Err(HeifError::Cancelled);
    }
    let parent = target_path.parent().unwrap_or_else(|| Path::new(""));
    let mut tmp_guard = EncodeTempGuard::new(next_temp_path(parent));
    fs::write(to_fs_path(&tmp_guard.path), &encoded)?;
    on_progress(92);
    if is_cancelled(cancel) {
        return Err(HeifError::Cancelled);
    }
    let backed_up_original = if let Some(backup_fn) = backup_original {
        backup_fn(target_path).map_err(HeifError::BackupFailed)?
    } else {
        false
    };
    commit_temp_file(&tmp_guard.path, target_path)?;
    tmp_guard.disarm();
    on_progress(100);
    Ok(HeifWriteOutcome {
        bytes_written: encoded.len() as u64,
        backed_up_original,
        used_fast_path: false,
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use crate::heif_io::rotate_heif_file_lossless;
    use crate::image_io::decode_heif_bytes;
    use crate::settings::MessageLocale;

    use super::{
        HeifError, HeifRgbaInput, encode_heif_rgba, has_hevc_encoder, save_heif_rgba_atomic,
    };

    static ENCODE_HEIF_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = ENCODE_HEIF_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kadrj_heif_encode_test_{label}_{}_{seq}",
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
    fn hevc_encoder_probe_is_cached_and_consistent() {
        let first = has_hevc_encoder();
        let second = has_hevc_encoder();
        assert_eq!(first, second);
    }

    #[test]
    fn encode_heif_rgba_validates_dimensions_and_buffer_length() {
        let zero_dim = HeifRgbaInput {
            width: 0,
            height: 8,
            rgba: &[],
            quality: 88,
        };
        assert!(matches!(
            encode_heif_rgba(zero_dim),
            Err(HeifError::EncodeFailed(_))
        ));

        let short_buf = HeifRgbaInput {
            width: 4,
            height: 4,
            rgba: &[0u8; 12],
            quality: 88,
        };
        assert!(matches!(
            encode_heif_rgba(short_buf),
            Err(HeifError::EncodeFailed(_))
        ));
    }

    #[test]
    fn save_heif_rgba_atomic_honors_cancel_and_encoder_availability() {
        let dir = TempDir::new("atomic");
        let target = dir.path.join("sample.heic");
        let sentinel = b"original-sentinel-heic";
        fs::write(&target, sentinel).unwrap();

        let rgba = [40u8, 120, 210, 255].repeat(128 * 64);
        let input = HeifRgbaInput {
            width: 128,
            height: 64,
            rgba: &rgba,
            quality: 88,
        };

        let cancelled = AtomicBool::new(true);
        let cancel_err =
            save_heif_rgba_atomic(&target, input, None, &cancelled, |_| {}).unwrap_err();
        assert_eq!(cancel_err, HeifError::Cancelled);
        assert_eq!(fs::read(&target).unwrap(), sentinel);
        assert_eq!(fs::read_dir(&dir.path).unwrap().count(), 1);

        let active = AtomicBool::new(false);
        if !has_hevc_encoder() {
            let err = save_heif_rgba_atomic(&target, input, None, &active, |_| {}).unwrap_err();
            assert_eq!(err, HeifError::EncodeUnavailable);
            assert_eq!(fs::read(&target).unwrap(), sentinel);
            assert_eq!(fs::read_dir(&dir.path).unwrap().count(), 1);
            return;
        }

        let out = save_heif_rgba_atomic(&target, input, None, &active, |_| {}).unwrap();
        assert!(out.bytes_written > 0);
        let written = fs::read(&target).unwrap();
        let decoded = decode_heif_bytes(&written, MessageLocale::En).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (128, 64));

        let first_rot = rotate_heif_file_lossless(&target, 1, None, &active, |_| {}).unwrap();
        assert!(!first_rot.used_fast_path);
        let rot1_bytes = fs::read(&target).unwrap();
        let rot1_img = decode_heif_bytes(&rot1_bytes, MessageLocale::En).unwrap();
        assert_eq!((rot1_img.width(), rot1_img.height()), (64, 128));

        let second_rot = rotate_heif_file_lossless(&target, 1, None, &active, |_| {}).unwrap();
        assert!(second_rot.used_fast_path);
        let rot2_bytes = fs::read(&target).unwrap();
        let rot2_img = decode_heif_bytes(&rot2_bytes, MessageLocale::En).unwrap();
        assert_eq!((rot2_img.width(), rot2_img.height()), (128, 64));
    }
}
