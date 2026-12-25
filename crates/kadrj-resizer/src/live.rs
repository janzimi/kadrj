//! Interactive single-image live conversion: cached resize, in-memory size estimation,
//! atomic commits, and 1-click quick compression.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use image::DynamicImage;

use crate::encode::encode_image_to_vec;
use crate::fs_ops::{
    commit_temp_file, is_jpeg_path, next_temp_path, normalize_key, remove_file_force,
    reserve_output_path, save_bytes_atomic, to_fs_path,
};
use crate::image_io::{decode_heif_bytes, flatten_to_rgb_white, open_any_image};
use crate::jpeg_opt::{encode_jpeg_rgb_to_vec, estimate_jpeg_quality, fit_downscaled_jpeg};
use crate::resize::{compute_target_dimensions, resize_rgb_fast, resize_rgba_fast};
use crate::settings::{MessageLocale, OutputFormat, ResizeMode, ResizerSettings};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveEncoded {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub format: OutputFormat,
}

impl LiveEncoded {
    #[must_use]
    pub const fn byte_len(&self) -> u64 {
        self.bytes.len() as u64
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveCommitOutcome {
    pub output_path: PathBuf,
    pub replaced_in_place: bool,
    pub removed_original: bool,
    pub backed_up_original: bool,
    pub original_bytes: u64,
    pub output_bytes: u64,
    pub warning: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuickCompressOutcome {
    Compressed {
        output_path: PathBuf,
        replaced_in_place: bool,
        removed_original: bool,
        original_bytes: u64,
        output_bytes: u64,
        width: u32,
        height: u32,
        warning: Option<String>,
    },
    SkippedNotSmaller {
        original_bytes: u64,
        candidate_bytes: u64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResizeChange {
    Unchanged,
    Downscaled,
    Upscaled,
}

impl ResizeChange {
    const fn classify(orig: (u32, u32), next: (u32, u32)) -> Self {
        if next.0 == orig.0 && next.1 == orig.1 {
            Self::Unchanged
        } else if next.0 < orig.0 || next.1 < orig.1 {
            Self::Downscaled
        } else {
            Self::Upscaled
        }
    }
}

enum JpgQuickResult {
    Encoded(Vec<u8>),
    Skipped { candidate_bytes: u64 },
}

#[must_use]
pub fn prepare_resized_exact(source: &DynamicImage, width: u32, height: u32) -> DynamicImage {
    let dst_w = width.max(1);
    let dst_h = height.max(1);
    let (src_w, src_h) = (source.width(), source.height());
    if dst_w == src_w && dst_h == src_h {
        return source.clone();
    }
    match source {
        DynamicImage::ImageRgba8(buf) => {
            DynamicImage::ImageRgba8(resize_rgba_fast(buf, dst_w, dst_h))
        }
        DynamicImage::ImageRgb8(buf) => DynamicImage::ImageRgb8(resize_rgb_fast(buf, dst_w, dst_h)),
        other if other.color().has_alpha() => {
            let rgba = other.to_rgba8();
            DynamicImage::ImageRgba8(resize_rgba_fast(&rgba, dst_w, dst_h))
        }
        other => {
            let rgb = other.to_rgb8();
            DynamicImage::ImageRgb8(resize_rgb_fast(&rgb, dst_w, dst_h))
        }
    }
}

#[must_use]
pub fn prepare_resized_image(
    source: &DynamicImage,
    target_size: u32,
    mode: ResizeMode,
    no_upscale: bool,
) -> DynamicImage {
    let (dst_w, dst_h) = compute_target_dimensions(
        source.width(),
        source.height(),
        target_size,
        mode,
        no_upscale,
    );
    prepare_resized_exact(source, dst_w, dst_h)
}

pub fn encode_live_image(
    resized: &DynamicImage,
    format: OutputFormat,
    quality: u8,
    locale: MessageLocale,
) -> Result<LiveEncoded, String> {
    if resized.width() == 0 || resized.height() == 0 {
        return Err(locale
            .pick(
                "Изображение имеет нулевой размер",
                "Image has zero dimensions",
            )
            .to_string());
    }
    let bytes = encode_image_to_vec(resized, format, quality, locale).map_err(|e| e.to_string())?;
    Ok(LiveEncoded {
        bytes,
        width: resized.width(),
        height: resized.height(),
        format,
    })
}

pub fn decode_live_preview_rgba(
    encoded: &LiveEncoded,
    locale: MessageLocale,
) -> Result<(u32, u32, Vec<u8>), String> {
    let decoded = match encoded.format {
        OutputFormat::Avif => decode_heif_bytes(&encoded.bytes, locale)
            .map_err(|err| err.to_string())
            .or_else(|_| image::load_from_memory(&encoded.bytes).map_err(|err| err.to_string())),
        OutputFormat::Jpg | OutputFormat::Png | OutputFormat::Webp => {
            image::load_from_memory(&encoded.bytes).map_err(|err| err.to_string())
        }
    }
    .map_err(|err| {
        format!(
            "{}: {err}",
            locale.pick("Не удалось декодировать превью", "Failed to decode preview")
        )
    })?;
    let rgba = decoded.to_rgba8();
    Ok((rgba.width(), rgba.height(), rgba.into_raw()))
}

pub fn commit_live_to_path(
    target_path: &Path,
    encoded: &LiveEncoded,
    locale: MessageLocale,
) -> Result<u64, String> {
    save_bytes_atomic(&encoded.bytes, target_path).map_err(|err| {
        let prefix = locale.pick("Не удалось сохранить файл", "Failed to save file");
        format!("{prefix}: {err}")
    })?;
    Ok(encoded.byte_len())
}

fn commit_in_place_with_backup<F>(
    source_path: &Path,
    output_path: &Path,
    encoded: &LiveEncoded,
    backup_original: &mut F,
    locale: MessageLocale,
) -> Result<(u64, bool), String>
where
    F: FnMut(&Path) -> Result<bool, String>,
{
    let parent = output_path.parent().unwrap_or_else(|| Path::new(""));
    let tmp_path = next_temp_path(parent);
    let fs_tmp = to_fs_path(&tmp_path);
    if let Err(err) = fs::write(&fs_tmp, &encoded.bytes) {
        let _ = fs::remove_file(&fs_tmp);
        let prefix = locale.pick("Не удалось сохранить файл", "Failed to save file");
        return Err(format!("{prefix}: {err}"));
    }
    let backed_up = match backup_original(source_path) {
        Ok(flag) => flag,
        Err(err) => {
            let _ = fs::remove_file(&fs_tmp);
            return Err(err);
        }
    };
    commit_temp_file(&tmp_path, output_path).map_err(|err| {
        let prefix = locale.pick("Не удалось сохранить файл", "Failed to save file");
        format!("{prefix}: {err}")
    })?;
    Ok((encoded.byte_len(), backed_up))
}

pub fn commit_live_encoded_with_backup<F>(
    source_path: &Path,
    encoded: &LiveEncoded,
    replace_original: bool,
    mut backup_original: Option<F>,
    locale: MessageLocale,
) -> Result<LiveCommitOutcome, String>
where
    F: FnMut(&Path) -> Result<bool, String>,
{
    let original_bytes = fs::metadata(to_fs_path(source_path)).map_or(0, |meta| meta.len());
    let settings = ResizerSettings {
        format: encoded.format,
        delete_originals: replace_original,
        ..ResizerSettings::default()
    };
    let reserved = Mutex::new(HashSet::new());
    let output_path = reserve_output_path(source_path, &settings, &reserved);
    let replaced_in_place = normalize_key(source_path) == normalize_key(&output_path);
    let mut backed_up_original = false;
    let mut removed_original = false;
    let mut warning = None;

    let output_bytes = if replace_original && replaced_in_place {
        if let Some(backup_fn) = backup_original.as_mut() {
            let (bytes, backed_up) =
                commit_in_place_with_backup(source_path, &output_path, encoded, backup_fn, locale)?;
            backed_up_original = backed_up;
            bytes
        } else {
            commit_live_to_path(&output_path, encoded, locale)?
        }
    } else {
        commit_live_to_path(&output_path, encoded, locale)?
    };

    if replace_original && !replaced_in_place {
        let remove_res = if let Some(backup_fn) = backup_original.as_mut() {
            backup_fn(source_path).map(|backed| backed_up_original = backed)
        } else {
            remove_file_force(source_path).map_err(|err| err.to_string())
        };
        match remove_res {
            Ok(()) => removed_original = true,
            Err(err) => {
                let msg = locale.pick(
                    "Файл сохранён, но не удалось удалить оригинал",
                    "Saved output, but failed to delete original",
                );
                warning = Some(format!("{msg}: {err}"));
            }
        }
    }

    Ok(LiveCommitOutcome {
        output_path,
        replaced_in_place,
        removed_original,
        backed_up_original,
        original_bytes,
        output_bytes,
        warning,
    })
}

pub fn commit_live_encoded(
    source_path: &Path,
    encoded: &LiveEncoded,
    replace_original: bool,
    locale: MessageLocale,
) -> Result<LiveCommitOutcome, String> {
    type NoBackup = fn(&Path) -> Result<bool, String>;
    commit_live_encoded_with_backup::<NoBackup>(
        source_path,
        encoded,
        replace_original,
        None,
        locale,
    )
}

fn encode_jpg_to_jpg_quick(
    file_path: &Path,
    resized: &DynamicImage,
    quality: u8,
    original_bytes: u64,
    change: ResizeChange,
) -> Result<JpgQuickResult, String> {
    let rgb = flatten_to_rgb_white(resized);
    let initial = encode_jpeg_rgb_to_vec(&rgb, quality).map_err(|err| err.to_string())?;
    let not_smaller = original_bytes > 0 && (initial.len() as u64) >= original_bytes;

    match change {
        ResizeChange::Unchanged if not_smaller => Ok(JpgQuickResult::Skipped {
            candidate_bytes: initial.len() as u64,
        }),
        ResizeChange::Downscaled if not_smaller => {
            let est_quality = estimate_jpeg_quality(file_path);
            let fitted = fit_downscaled_jpeg(&rgb, initial, quality, original_bytes, est_quality)
                .map_err(|err| err.to_string())?;
            Ok(JpgQuickResult::Encoded(fitted))
        }
        ResizeChange::Unchanged | ResizeChange::Downscaled | ResizeChange::Upscaled => {
            Ok(JpgQuickResult::Encoded(initial))
        }
    }
}

pub fn quick_compress_file(
    file_path: &Path,
    settings: &ResizerSettings,
    locale: MessageLocale,
) -> Result<QuickCompressOutcome, String> {
    let normalized = settings.clone().normalized();
    let fs_path = to_fs_path(file_path);
    if !fs_path.is_file() {
        return Err(locale.pick("Файл не найден", "File not found").to_string());
    }
    let original_bytes = fs::metadata(&fs_path).map_err(|err| err.to_string())?.len();

    let img = open_any_image(file_path, locale).map_err(|err| err.to_string())?;
    let (orig_w, orig_h) = (img.width(), img.height());
    if orig_w == 0 || orig_h == 0 {
        return Err(locale
            .pick(
                "Изображение имеет нулевой размер",
                "Image has zero dimensions",
            )
            .to_string());
    }

    let resized = prepare_resized_image(
        &img,
        normalized.target_width,
        normalized.resize_mode,
        normalized.no_upscale,
    );
    let (new_w, new_h) = (resized.width(), resized.height());
    let quality = normalized.quality;
    let is_jpg_to_jpg =
        normalized.format == OutputFormat::Jpg && quality < 100 && is_jpeg_path(file_path);

    let encoded = if is_jpg_to_jpg {
        let change = ResizeChange::classify((orig_w, orig_h), (new_w, new_h));
        match encode_jpg_to_jpg_quick(file_path, &resized, quality, original_bytes, change)? {
            JpgQuickResult::Encoded(bytes) => LiveEncoded {
                bytes,
                width: new_w,
                height: new_h,
                format: OutputFormat::Jpg,
            },
            JpgQuickResult::Skipped { candidate_bytes } => {
                return Ok(QuickCompressOutcome::SkippedNotSmaller {
                    original_bytes,
                    candidate_bytes,
                });
            }
        }
    } else {
        encode_live_image(&resized, normalized.format, quality, locale)?
    };

    let commit = commit_live_encoded(file_path, &encoded, normalized.delete_originals, locale)?;
    Ok(QuickCompressOutcome::Compressed {
        output_path: commit.output_path,
        replaced_in_place: commit.replaced_in_place,
        removed_original: commit.removed_original,
        original_bytes: commit.original_bytes,
        output_bytes: commit.output_bytes,
        width: new_w,
        height: new_h,
        warning: commit.warning,
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    use image::{DynamicImage, Rgb, RgbImage, Rgba, RgbaImage};

    use crate::jpeg_opt::encode_jpeg_rgb_to_vec;
    use crate::settings::{MessageLocale, OutputFormat, ResizeMode, ResizerSettings};

    use super::{
        QuickCompressOutcome, commit_live_encoded, commit_live_encoded_with_backup,
        decode_live_preview_rgba, encode_live_image, prepare_resized_exact, prepare_resized_image,
        quick_compress_file,
    };

    static LIVE_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = LIVE_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kadrj_live_test_{label}_{}_{seq}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn noisy_rgb(width: u32, height: u32) -> RgbImage {
        let mut img = RgbImage::new(width, height);
        let mut state = 0x51a7_29c3u32;
        for (col, row, px) in img.enumerate_pixels_mut() {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = ((state >> 24) as u8) & 0x3F;
            *px = Rgb([
                ((col * 255 / width.max(1)) as u8).wrapping_add(noise),
                ((row * 255 / height.max(1)) as u8).wrapping_add(noise),
                (((col ^ row) & 0xFF) as u8).wrapping_add(noise),
            ]);
        }
        img
    }

    #[test]
    fn prepare_and_encode_live_image_estimates_quality_monotonically() {
        let rgba =
            DynamicImage::ImageRgba8(RgbaImage::from_pixel(400, 800, Rgba([10, 80, 200, 255])));
        let max_side = prepare_resized_image(&rgba, 400, ResizeMode::MaxSide, true);
        assert_eq!((max_side.width(), max_side.height()), (200, 400));

        let kept = prepare_resized_image(&rgba, 1200, ResizeMode::MaxSide, true);
        assert_eq!((kept.width(), kept.height()), (400, 800));

        let noisy = DynamicImage::ImageRgb8(noisy_rgb(256, 256));
        let high_q = encode_live_image(&noisy, OutputFormat::Jpg, 95, MessageLocale::En).unwrap();
        let low_q = encode_live_image(&noisy, OutputFormat::Jpg, 45, MessageLocale::En).unwrap();
        assert!(high_q.byte_len() > low_q.byte_len());
        assert_eq!((low_q.width, low_q.height), (256, 256));

        let exact = prepare_resized_exact(&noisy, 120, 80);
        assert_eq!((exact.width(), exact.height()), (120, 80));
    }

    #[test]
    fn decode_live_preview_rgba_supports_all_four_formats() {
        let img = DynamicImage::ImageRgb8(noisy_rgb(64, 48));
        for fmt in [
            OutputFormat::Jpg,
            OutputFormat::Png,
            OutputFormat::Webp,
            OutputFormat::Avif,
        ] {
            let encoded = encode_live_image(&img, fmt, 75, MessageLocale::En).unwrap();
            let (w, h, rgba) = decode_live_preview_rgba(&encoded, MessageLocale::En).unwrap();
            assert_eq!((w, h), (64, 48), "preview dimensions mismatch for {fmt:?}");
            assert_eq!(rgba.len(), 64 * 48 * 4);
        }
    }

    #[test]
    fn commit_and_quick_compress_cover_copy_replace_and_skip() {
        let dir = TempDir::new("commit_quick");
        let png_path = dir.path().join("photo.png");
        let rgb = noisy_rgb(320, 320);
        rgb.save(&png_path).unwrap();

        let encoded = encode_live_image(
            &DynamicImage::ImageRgb8(rgb.clone()),
            OutputFormat::Jpg,
            80,
            MessageLocale::En,
        )
        .unwrap();
        let copy_out = commit_live_encoded(&png_path, &encoded, false, MessageLocale::En).unwrap();
        assert!(!copy_out.replaced_in_place);
        assert!(!copy_out.removed_original);
        assert!(png_path.is_file());
        assert_eq!(copy_out.output_path, dir.path().join("photo.jpg"));

        let replace_out =
            commit_live_encoded(&png_path, &encoded, true, MessageLocale::En).unwrap();
        assert!(!replace_out.replaced_in_place);
        assert!(replace_out.removed_original);
        assert!(!png_path.exists());
        assert_eq!(replace_out.output_path, dir.path().join("photo (1).jpg"));

        let backup_src = dir.path().join("with_backup.jpg");
        fs::write(&backup_src, encode_jpeg_rgb_to_vec(&rgb, 95).unwrap()).unwrap();
        let mut backed_paths = Vec::new();
        let backed_out = commit_live_encoded_with_backup(
            &backup_src,
            &encoded,
            true,
            Some(|p: &Path| {
                backed_paths.push(p.to_path_buf());
                fs::remove_file(p).map_err(|e| e.to_string())?;
                Ok(true)
            }),
            MessageLocale::En,
        )
        .unwrap();
        assert!(backed_out.replaced_in_place && backed_out.backed_up_original);
        assert_eq!(backed_paths, vec![backup_src]);

        let small_jpg = dir.path().join("already_small.jpg");
        fs::write(&small_jpg, encode_jpeg_rgb_to_vec(&rgb, 30).unwrap()).unwrap();
        let skip_cfg = ResizerSettings {
            format: OutputFormat::Jpg,
            target_width: 1024,
            no_upscale: true,
            quality: 95,
            delete_originals: true,
            ..ResizerSettings::default()
        };
        let skipped = quick_compress_file(&small_jpg, &skip_cfg, MessageLocale::En).unwrap();
        assert!(matches!(
            skipped,
            QuickCompressOutcome::SkippedNotSmaller { .. }
        ));

        let heavy_jpg = dir.path().join("heavy.jpg");
        fs::write(&heavy_jpg, encode_jpeg_rgb_to_vec(&rgb, 98).unwrap()).unwrap();
        let shrink_cfg = ResizerSettings {
            format: OutputFormat::Jpg,
            target_width: 160,
            no_upscale: true,
            quality: 75,
            delete_originals: true,
            ..ResizerSettings::default()
        };
        let QuickCompressOutcome::Compressed {
            replaced_in_place,
            original_bytes,
            output_bytes,
            width,
            height,
            ..
        } = quick_compress_file(&heavy_jpg, &shrink_cfg, MessageLocale::En).unwrap()
        else {
            panic!("expected heavy JPEG to compress");
        };
        assert!(replaced_in_place);
        assert!(output_bytes < original_bytes);
        assert_eq!((width, height), (160, 160));
    }
}
