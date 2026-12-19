//! Parallel batch pipelines: image/PDF conversion, PDF compression, and image-to-PDF assembly.

use std::collections::HashSet;
use std::error::Error;
use std::fs::{self, File};
use std::io::BufWriter;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::Instant;

use image::DynamicImage;
use pdfium_render::prelude::Pdfium;
use rayon::prelude::*;

use crate::encode::{encode_to_temp_file, save_image_atomic};
use crate::fs_ops::{
    append_log_entry, commit_temp_file, is_jpeg_path, is_same_extension, next_temp_path,
    normalize_key, panic_message, remove_file_force, reserve_named_output_path, reserve_output_dir,
    reserve_output_path, save_bytes_atomic, to_fs_path,
};
use crate::image_io::{flatten_to_rgb_white, open_any_image};
use crate::jpeg_opt::{encode_jpeg_rgb_to_vec, estimate_jpeg_quality, fit_downscaled_jpeg};
use crate::pdf_compress::{
    PdfCompressOptions, PdfCompressOutcome, compress_pdf_file_to_bytes, format_compressed_stem,
};
use crate::pdf_merge::{PreparedPage, compare_paths_naturally, prepare_image_page, write_pdf};
use crate::pdf_render::{
    format_page_filename, format_page_stem, is_pdf_path, load_pdfium, render_pdf_pages,
};
use crate::resize::resize_to_target;
use crate::settings::{BatchOptions, BatchSummary, MessageLocale, OutputFormat, ResizerSettings};

enum BatchFileOutcome {
    Processed {
        original_bytes: u64,
        output_bytes: u64,
        warning: Option<String>,
    },
    Skipped,
}

fn deduplicate_paths(paths: &[PathBuf]) -> Vec<&PathBuf> {
    let mut seen = HashSet::with_capacity(paths.len());
    paths
        .iter()
        .filter(|path| seen.insert(normalize_key(path)))
        .collect()
}

fn format_panic_error(payload: &(dyn std::any::Any + Send), locale: MessageLocale) -> String {
    let prefix = locale.pick("Внутренняя ошибка", "Internal error");
    format!("{prefix}: {}", panic_message(payload))
}

fn summarize_outcomes(
    total: usize,
    results: Vec<(&Path, Result<BatchFileOutcome, String>)>,
    options: &BatchOptions,
    start: Instant,
) -> BatchSummary {
    let mut succeeded = 0usize;
    let mut skipped = 0usize;
    let mut warnings = 0usize;
    let mut bytes_before = 0u64;
    let mut bytes_after = 0u64;
    let mut errors = Vec::new();
    let mut log_path = None;
    let fallback = options.fallback_log_dir.as_deref();

    for (path, res) in results {
        match res {
            Ok(BatchFileOutcome::Processed {
                original_bytes,
                output_bytes,
                warning,
            }) => {
                succeeded += 1;
                bytes_before = bytes_before.saturating_add(original_bytes);
                bytes_after = bytes_after.saturating_add(output_bytes);
                if let Some(warn_msg) = warning {
                    warnings += 1;
                    let written = append_log_entry(path, &warn_msg, true, options.locale, fallback);
                    if log_path.is_none() {
                        log_path = written;
                    }
                }
            }
            Ok(BatchFileOutcome::Skipped) => {
                skipped += 1;
            }
            Err(err_msg) => {
                let written = append_log_entry(path, &err_msg, false, options.locale, fallback);
                if log_path.is_none() {
                    log_path = written;
                }
                errors.push(format!("{}: {err_msg}", path.display()));
            }
        }
    }

    BatchSummary {
        total,
        succeeded,
        skipped,
        failed: errors.len(),
        warnings,
        bytes_before,
        bytes_after,
        elapsed: start.elapsed(),
        errors,
        log_path,
    }
}

fn process_single(
    file_path: &Path,
    settings: &ResizerSettings,
    locale: MessageLocale,
    reserved: &Mutex<HashSet<String>>,
) -> Result<BatchFileOutcome, Box<dyn Error>> {
    let fs_path = to_fs_path(file_path);
    if !fs_path.is_file() {
        return Err(locale.pick("Файл не найден", "File not found").into());
    }
    let original_bytes = fs::metadata(&fs_path)?.len();

    let img = open_any_image(file_path, locale)?;
    let (orig_width, orig_height) = (img.width(), img.height());
    if orig_width == 0 || orig_height == 0 {
        return Err(locale
            .pick(
                "Изображение имеет нулевой размер",
                "Image has zero dimensions",
            )
            .into());
    }

    let resized = resize_to_target(
        img,
        settings.target_width,
        settings.resize_mode,
        settings.no_upscale,
    );
    let (new_width, new_height) = (resized.width(), resized.height());
    let was_resized = new_width != orig_width || new_height != orig_height;
    let was_downscaled = new_width < orig_width || new_height < orig_height;
    let quality = settings.quality.clamp(1, 100);

    let is_jpg_to_jpg_compress =
        settings.format == OutputFormat::Jpg && quality < 100 && is_jpeg_path(file_path);

    let (new_path, output_bytes) = if is_jpg_to_jpg_compress {
        let rgb = flatten_to_rgb_white(&resized);
        let initial = encode_jpeg_rgb_to_vec(&rgb, quality)?;

        let final_bytes = if !was_resized {
            if original_bytes > 0 && (initial.len() as u64) >= original_bytes {
                return Ok(BatchFileOutcome::Skipped);
            }
            initial
        } else if was_downscaled && original_bytes > 0 && (initial.len() as u64) >= original_bytes {
            let est_quality = estimate_jpeg_quality(file_path);
            fit_downscaled_jpeg(&rgb, initial, quality, original_bytes, est_quality)?
        } else {
            initial
        };

        let target_path = reserve_output_path(file_path, settings, reserved);
        save_bytes_atomic(&final_bytes, &target_path)?;
        (target_path, final_bytes.len() as u64)
    } else {
        let parent = file_path.parent().unwrap_or_else(|| Path::new(""));
        let (tmp_path, out_bytes) = encode_to_temp_file(&resized, parent, settings, locale)?;
        let target_path = reserve_output_path(file_path, settings, reserved);
        commit_temp_file(&tmp_path, &target_path)?;
        (target_path, out_bytes)
    };

    let mut warning = None;
    if settings.delete_originals
        && normalize_key(file_path) != normalize_key(&new_path)
        && let Err(err) = remove_file_force(file_path)
    {
        let msg = locale.pick(
            "Файл сохранён, но не удалось удалить оригинал",
            "Saved output, but failed to delete original",
        );
        warning = Some(format!("{msg}: {err}"));
    }

    Ok(BatchFileOutcome::Processed {
        original_bytes,
        output_bytes,
        warning,
    })
}

fn process_single_pdf(
    pdfium: &Pdfium,
    file_path: &Path,
    settings: &ResizerSettings,
    locale: MessageLocale,
    reserved: &Mutex<HashSet<String>>,
) -> Result<BatchFileOutcome, String> {
    let fs_path = to_fs_path(file_path);
    if !fs_path.is_file() {
        return Err(locale.pick("Файл не найден", "File not found").to_string());
    }
    let original_bytes = fs::metadata(&fs_path).map_or(0, |meta| meta.len());

    let parent = file_path.parent().unwrap_or_else(|| Path::new(""));
    let stem = file_path.file_stem().map_or_else(
        || "document".to_string(),
        |s| s.to_string_lossy().into_owned(),
    );
    let ext = settings.format.extension();
    let target_w = settings.target_width.max(1);

    let channel_cap = (rayon::current_num_threads() * 2).clamp(4, 16);
    let (tx, rx) = mpsc::sync_channel::<(PathBuf, DynamicImage)>(channel_cap);
    let output_bytes = AtomicU64::new(0);
    let out_bytes_ref = &output_bytes;
    let mut output_dir: Option<PathBuf> = None;

    let pipeline_res = std::thread::scope(|scope| {
        let consumer = scope.spawn(move || {
            rx.into_iter()
                .par_bridge()
                .try_for_each(|(out_path, rendered)| -> Result<(), String> {
                    let outcome = panic::catch_unwind(AssertUnwindSafe(|| {
                        let resized =
                            resize_to_target(rendered, target_w, settings.resize_mode, true);
                        save_image_atomic(&resized, &out_path, settings, locale)
                    }));
                    match outcome {
                        Ok(Ok(written)) => {
                            out_bytes_ref.fetch_add(written, Ordering::Relaxed);
                            Ok(())
                        }
                        Ok(Err(err)) => Err(err.to_string()),
                        Err(payload) => Err(format_panic_error(payload.as_ref(), locale)),
                    }
                })
        });

        let render_res = render_pdf_pages(
            pdfium,
            file_path,
            target_w,
            settings.resize_mode,
            locale,
            |page_num, total_pages, img| {
                let out_path = if total_pages == 1 {
                    reserve_named_output_path(parent, &stem, ext, reserved)
                } else if settings.pdf_multipage_folder {
                    let dir = if let Some(existing) = &output_dir {
                        existing.clone()
                    } else {
                        let created = reserve_output_dir(file_path, reserved, locale)?;
                        output_dir = Some(created.clone());
                        created
                    };
                    dir.join(format_page_filename(&stem, page_num, total_pages, ext))
                } else {
                    let page_stem = format_page_stem(&stem, page_num, total_pages);
                    reserve_named_output_path(parent, &page_stem, ext, reserved)
                };

                tx.send((out_path, img))
                    .map_err(|_| "Encoding worker stopped".to_string())
            },
        );

        drop(tx);
        let consume_res = match consumer.join() {
            Ok(res) => res,
            Err(payload) => Err(format_panic_error(payload.as_ref(), locale)),
        };

        consume_res.and_then(|()| render_res.map(|_| ()))
    });

    if let Err(err) = pipeline_res {
        if let Some(dir) = output_dir {
            let _ = fs::remove_dir(to_fs_path(&dir));
        }
        return Err(err);
    }

    let mut warning = None;
    if settings.delete_pdf_originals
        && let Err(err) = remove_file_force(file_path)
    {
        let msg = locale.pick(
            "Страницы сохранены, но не удалось удалить исходный PDF",
            "Pages saved, but failed to delete original PDF",
        );
        warning = Some(format!("{msg}: {err}"));
    }

    Ok(BatchFileOutcome::Processed {
        original_bytes,
        output_bytes: output_bytes.into_inner(),
        warning,
    })
}

#[must_use]
pub fn process_batch(paths: &[PathBuf], options: &BatchOptions) -> BatchSummary {
    let start = Instant::now();
    let settings = options.settings.clone().normalized();
    let locale = options.locale;
    let unique_paths = deduplicate_paths(paths);

    let mut image_paths = Vec::with_capacity(unique_paths.len());
    let mut pdf_paths = Vec::new();
    for path in &unique_paths {
        if is_pdf_path(path) {
            pdf_paths.push(*path);
        } else {
            image_paths.push(*path);
        }
    }

    let mut initial_reserved = HashSet::new();
    if settings.delete_originals {
        let ext = settings.format.extension();
        for path in &image_paths {
            if is_same_extension(path, ext) {
                initial_reserved.insert(normalize_key(path));
            }
        }
    }
    let reserved = Mutex::new(initial_reserved);

    let mut results: Vec<(&Path, Result<BatchFileOutcome, String>)> = image_paths
        .par_iter()
        .map(|path| {
            let outcome = panic::catch_unwind(AssertUnwindSafe(|| {
                process_single(path, &settings, locale, &reserved)
            }));
            let res = match outcome {
                Ok(Ok(file_outcome)) => Ok(file_outcome),
                Ok(Err(err)) => Err(err.to_string()),
                Err(payload) => Err(format_panic_error(payload.as_ref(), locale)),
            };
            (path.as_path(), res)
        })
        .collect();

    if !pdf_paths.is_empty() {
        match load_pdfium(locale) {
            Ok(pdfium) => {
                for path in pdf_paths {
                    let outcome = panic::catch_unwind(AssertUnwindSafe(|| {
                        process_single_pdf(&pdfium, path, &settings, locale, &reserved)
                    }));
                    let res = match outcome {
                        Ok(inner) => inner,
                        Err(payload) => Err(format_panic_error(payload.as_ref(), locale)),
                    };
                    results.push((path.as_path(), res));
                }
            }
            Err(err_msg) => {
                for path in pdf_paths {
                    results.push((path.as_path(), Err(err_msg.clone())));
                }
            }
        }
    }

    summarize_outcomes(unique_paths.len(), results, options, start)
}

fn compress_single_pdf(
    file_path: &Path,
    settings: &ResizerSettings,
    locale: MessageLocale,
    reserved: &Mutex<HashSet<String>>,
) -> Result<BatchFileOutcome, String> {
    if !to_fs_path(file_path).is_file() {
        return Err(locale.pick("Файл не найден", "File not found").to_string());
    }
    if !is_pdf_path(file_path) {
        return Err(locale
            .pick(
                "Файл не является PDF-документом",
                "File is not a PDF document",
            )
            .to_string());
    }

    let dpi = settings.pdf_compress_dpi.clamp(36, 600);
    let quality = settings.pdf_compress_quality.clamp(1, 100);
    let compress_opts = PdfCompressOptions { dpi, quality };

    match compress_pdf_file_to_bytes(file_path, compress_opts, locale)? {
        PdfCompressOutcome::Compressed {
            bytes,
            original_bytes,
            compressed_bytes,
            ..
        } => {
            let target_path = if settings.pdf_compress_replace {
                file_path.to_path_buf()
            } else {
                let parent = file_path.parent().unwrap_or_else(|| Path::new(""));
                let stem = file_path.file_stem().map_or_else(
                    || "document".to_string(),
                    |s| s.to_string_lossy().into_owned(),
                );
                let out_stem = format_compressed_stem(&stem, dpi, quality);
                reserve_named_output_path(parent, &out_stem, "pdf", reserved)
            };

            save_bytes_atomic(&bytes, &target_path).map_err(|e| {
                let prefix = locale.pick("Не удалось сохранить PDF", "Failed to save PDF");
                format!("{prefix}: {e}")
            })?;

            Ok(BatchFileOutcome::Processed {
                original_bytes,
                output_bytes: compressed_bytes,
                warning: None,
            })
        }
        PdfCompressOutcome::NotSmaller { .. } => Ok(BatchFileOutcome::Skipped),
    }
}

#[must_use]
pub fn compress_pdf_batch(paths: &[PathBuf], options: &BatchOptions) -> BatchSummary {
    let start = Instant::now();
    let settings = options.settings.clone().normalized();
    let locale = options.locale;
    let unique_paths = deduplicate_paths(paths);
    let reserved = Mutex::new(HashSet::new());

    let results: Vec<(&Path, Result<BatchFileOutcome, String>)> = unique_paths
        .iter()
        .map(|path| {
            let outcome = panic::catch_unwind(AssertUnwindSafe(|| {
                compress_single_pdf(path, &settings, locale, &reserved)
            }));
            let res = match outcome {
                Ok(inner) => inner,
                Err(payload) => Err(format_panic_error(payload.as_ref(), locale)),
            };
            (path.as_path(), res)
        })
        .collect();

    summarize_outcomes(unique_paths.len(), results, options, start)
}

fn merged_pdf_stem(first_path: &Path, count: usize) -> String {
    if count > 1
        && let Some(dir_name) = first_path
            .parent()
            .and_then(Path::file_name)
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.trim().is_empty())
    {
        return dir_name;
    }
    first_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "document".to_string())
}

fn save_pdf_atomic(
    pages: Vec<PreparedPage>,
    target_path: &Path,
    locale: MessageLocale,
) -> Result<u64, String> {
    let parent = target_path.parent().unwrap_or_else(|| Path::new(""));
    let tmp_path = next_temp_path(parent);
    let fs_tmp = to_fs_path(&tmp_path);

    let write_res = (|| -> Result<(), String> {
        let file = File::create(&fs_tmp).map_err(|e| {
            let prefix = locale.pick("Не удалось сохранить PDF", "Failed to save PDF");
            format!("{prefix}: {e}")
        })?;
        let mut writer = BufWriter::new(file);
        write_pdf(pages, &mut writer, locale)
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&fs_tmp);
        return Err(err);
    }

    let out_bytes = match fs::metadata(&fs_tmp) {
        Ok(meta) => meta.len(),
        Err(err) => {
            let _ = fs::remove_file(&fs_tmp);
            let prefix = locale.pick("Не удалось сохранить PDF", "Failed to save PDF");
            return Err(format!("{prefix}: {err}"));
        }
    };

    commit_temp_file(&tmp_path, target_path).map_err(|e| {
        let prefix = locale.pick("Не удалось сохранить PDF", "Failed to save PDF");
        format!("{prefix}: {e}")
    })?;

    Ok(out_bytes)
}

#[must_use]
pub fn images_to_pdf_batch(paths: &[PathBuf], options: &BatchOptions) -> BatchSummary {
    let start = Instant::now();
    let settings = options.settings.clone().normalized();
    let locale = options.locale;
    let fallback = options.fallback_log_dir.as_deref();

    let mut unique_paths = deduplicate_paths(paths);
    unique_paths.sort_by(|a, b| compare_paths_naturally(a.as_path(), b.as_path()));

    let results: Vec<_> = unique_paths
        .par_iter()
        .map(|path| {
            let outcome = panic::catch_unwind(AssertUnwindSafe(|| {
                prepare_image_page(path, &settings, locale)
            }));
            let res = match outcome {
                Ok(inner) => inner,
                Err(payload) => Err(format_panic_error(payload.as_ref(), locale)),
            };
            (path.as_path(), res)
        })
        .collect();

    let mut pages = Vec::with_capacity(results.len());
    let mut first_ok_path: Option<&Path> = None;
    let mut bytes_before = 0u64;
    let mut errors = Vec::new();
    let mut log_path = None;

    for (path, res) in results {
        match res {
            Ok((page, orig_bytes)) => {
                if first_ok_path.is_none() {
                    first_ok_path = Some(path);
                }
                bytes_before = bytes_before.saturating_add(orig_bytes);
                pages.push(page);
            }
            Err(err_msg) => {
                let written = append_log_entry(path, &err_msg, false, locale, fallback);
                if log_path.is_none() {
                    log_path = written;
                }
                errors.push(format!("{}: {err_msg}", path.display()));
            }
        }
    }

    let Some(anchor_path) = first_ok_path else {
        return BatchSummary {
            total: unique_paths.len(),
            succeeded: 0,
            skipped: 0,
            failed: errors.len(),
            warnings: 0,
            bytes_before: 0,
            bytes_after: 0,
            elapsed: start.elapsed(),
            errors,
            log_path,
        };
    };

    let page_count = pages.len();
    let parent = anchor_path.parent().unwrap_or_else(|| Path::new(""));
    let stem = merged_pdf_stem(anchor_path, page_count);
    let reserved = Mutex::new(HashSet::new());
    let target_path = reserve_named_output_path(parent, &stem, "pdf", &reserved);

    match save_pdf_atomic(pages, &target_path, locale) {
        Ok(bytes_after) => BatchSummary {
            total: unique_paths.len(),
            succeeded: page_count,
            skipped: 0,
            failed: errors.len(),
            warnings: 0,
            bytes_before,
            bytes_after,
            elapsed: start.elapsed(),
            errors,
            log_path,
        },
        Err(err_msg) => {
            let written = append_log_entry(&target_path, &err_msg, false, locale, fallback);
            if log_path.is_none() {
                log_path = written;
            }
            errors.push(format!("{}: {err_msg}", target_path.display()));
            BatchSummary {
                total: unique_paths.len(),
                succeeded: 0,
                skipped: 0,
                failed: errors.len(),
                warnings: 0,
                bytes_before: 0,
                bytes_after: 0,
                elapsed: start.elapsed(),
                errors,
                log_path,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::io::{BufWriter, Write};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    use image::codecs::png::PngEncoder;
    use image::{Rgb, RgbImage, Rgba, RgbaImage};
    use lopdf::Document;

    use crate::fs_ops::{clear_readonly, to_fs_path};
    use crate::jpeg_opt::encode_jpeg_rgb;
    use crate::pdf_compress;
    use crate::settings::{BatchOptions, MessageLocale, OutputFormat, ResizeMode, ResizerSettings};

    use super::{compress_pdf_batch, images_to_pdf_batch, process_batch};

    static PIPELINE_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempWorkDir {
        path: PathBuf,
    }

    impl TempWorkDir {
        fn new(label: &str) -> Self {
            let seq = PIPELINE_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kadrj_pipeline_test_{label}_{}_{seq}",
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

    impl Drop for TempWorkDir {
        fn drop(&mut self) {
            #[cfg(windows)]
            {
                let mut stack = vec![self.path.clone()];
                let mut dirs = Vec::new();
                while let Some(dir) = stack.pop() {
                    let fs_dir = force_verbatim(&dir);
                    if let Ok(entries) = fs::read_dir(&fs_dir) {
                        for entry in entries.flatten() {
                            let child = dir.join(entry.file_name());
                            let fs_child = force_verbatim(&child);
                            if fs_child.is_dir() {
                                stack.push(child);
                            } else {
                                let _ = clear_readonly(&fs_child);
                                let _ = fs::remove_file(&fs_child);
                            }
                        }
                    }
                    dirs.push(dir);
                }
                for dir in dirs.into_iter().rev() {
                    let _ = fs::remove_dir(force_verbatim(&dir));
                }
            }
            #[cfg(not(windows))]
            {
                let mut stack = vec![self.path.clone()];
                while let Some(dir) = stack.pop() {
                    if let Ok(entries) = fs::read_dir(&dir) {
                        for entry in entries.flatten() {
                            let child = entry.path();
                            if child.is_dir() {
                                stack.push(child);
                            } else {
                                let _ = clear_readonly(&child);
                            }
                        }
                    }
                }
                let _ = fs::remove_dir_all(&self.path);
            }
        }
    }

    #[cfg(windows)]
    fn force_verbatim(path: &Path) -> PathBuf {
        use std::ffi::OsString;
        use std::os::windows::ffi::{OsStrExt, OsStringExt};

        let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let wide: Vec<u16> = abs.as_os_str().encode_wide().collect();
        let backslash = u16::from(b'\\');
        let qmark = u16::from(b'?');
        if wide.len() >= 4
            && wide[0] == backslash
            && wide[1] == backslash
            && wide[2] == qmark
            && wide[3] == backslash
        {
            return abs;
        }
        let mut pref: Vec<u16> = r"\\?\".encode_utf16().collect();
        pref.extend_from_slice(&wide);
        PathBuf::from(OsString::from_wide(&pref))
    }

    fn opts(settings: ResizerSettings) -> BatchOptions {
        BatchOptions::new(settings, MessageLocale::En)
    }

    fn write_test_png(path: &Path, width: u32, height: u32) {
        let img = RgbImage::from_pixel(width, height, Rgb([40, 120, 200]));
        let fs_path = to_fs_path(path);
        let file = File::create(&fs_path).unwrap();
        let mut writer = BufWriter::new(file);
        img.write_with_encoder(PngEncoder::new(&mut writer))
            .unwrap();
        writer.flush().unwrap();
    }

    fn write_noisy_jpeg(path: &Path, width: u32, height: u32, quality: u8) {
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
        let fs_path = to_fs_path(path);
        let file = File::create(&fs_path).unwrap();
        let mut writer = BufWriter::new(file);
        encode_jpeg_rgb(&img, &mut writer, quality).unwrap();
        writer.flush().unwrap();
    }

    #[test]
    fn resize_and_no_upscale_behavior() {
        let dir = TempWorkDir::new("resize");
        let src = dir.path().join("sample.png");
        write_test_png(&src, 400, 200);

        let downscale_opts = opts(ResizerSettings {
            format: OutputFormat::Png,
            target_width: 200,
            no_upscale: true,
            delete_originals: false,
            ..ResizerSettings::default()
        });
        let first_run = process_batch(std::slice::from_ref(&src), &downscale_opts);
        assert_eq!(first_run.succeeded, 1);
        assert_eq!(first_run.skipped, 0);
        assert_eq!(first_run.failed, 0);
        assert!(first_run.bytes_before > 0);
        assert!(first_run.bytes_after > 0);

        let resized = image::open(dir.path().join("sample (1).png")).unwrap();
        assert_eq!((resized.width(), resized.height()), (200, 100));

        let no_up_opts = opts(ResizerSettings {
            format: OutputFormat::Png,
            target_width: 1024,
            no_upscale: true,
            delete_originals: false,
            ..ResizerSettings::default()
        });
        let second_run = process_batch(std::slice::from_ref(&src), &no_up_opts);
        assert_eq!(second_run.succeeded, 1);

        let kept = image::open(dir.path().join("sample (2).png")).unwrap();
        assert_eq!((kept.width(), kept.height()), (400, 200));
    }

    #[test]
    fn max_side_resize_handles_portrait_landscape_and_no_upscale() {
        let dir = TempWorkDir::new("max_side");
        let portrait = dir.path().join("portrait.png");
        let landscape = dir.path().join("landscape.png");
        write_test_png(&portrait, 400, 800);
        write_test_png(&landscape, 800, 400);

        let downscale_opts = opts(ResizerSettings {
            format: OutputFormat::Png,
            target_width: 500,
            resize_mode: ResizeMode::MaxSide,
            no_upscale: true,
            delete_originals: false,
            ..ResizerSettings::default()
        });
        let summary = process_batch(&[portrait.clone(), landscape], &downscale_opts);
        assert_eq!(summary.succeeded, 2);
        assert_eq!(summary.failed, 0);

        let portrait_out = image::open(dir.path().join("portrait (1).png")).unwrap();
        assert_eq!((portrait_out.width(), portrait_out.height()), (250, 500));

        let landscape_out = image::open(dir.path().join("landscape (1).png")).unwrap();
        assert_eq!((landscape_out.width(), landscape_out.height()), (500, 250));

        let no_up_settings = ResizerSettings {
            format: OutputFormat::Png,
            target_width: 1000,
            resize_mode: ResizeMode::MaxSide,
            no_upscale: true,
            delete_originals: false,
            ..ResizerSettings::default()
        };
        let summary_no_up = process_batch(
            std::slice::from_ref(&portrait),
            &opts(no_up_settings.clone()),
        );
        assert_eq!(summary_no_up.succeeded, 1);
        let portrait_kept = image::open(dir.path().join("portrait (2).png")).unwrap();
        assert_eq!((portrait_kept.width(), portrait_kept.height()), (400, 800));

        let upscale_opts = opts(ResizerSettings {
            no_upscale: false,
            ..no_up_settings
        });
        let summary_up = process_batch(std::slice::from_ref(&portrait), &upscale_opts);
        assert_eq!(summary_up.succeeded, 1);
        let portrait_upscaled = image::open(dir.path().join("portrait (3).png")).unwrap();
        assert_eq!(
            (portrait_upscaled.width(), portrait_upscaled.height()),
            (500, 1000)
        );
    }

    #[test]
    fn flatten_alpha_to_white_on_jpg() {
        let dir = TempWorkDir::new("alpha");
        let src = dir.path().join("alpha.png");
        let mut rgba = RgbaImage::new(2, 2);
        rgba.put_pixel(0, 0, Rgba([0, 0, 0, 0]));
        rgba.put_pixel(1, 0, Rgba([255, 0, 0, 255]));
        rgba.put_pixel(0, 1, Rgba([0, 0, 0, 0]));
        rgba.put_pixel(1, 1, Rgba([0, 0, 0, 0]));
        rgba.save(&src).unwrap();

        let run_opts = opts(ResizerSettings {
            format: OutputFormat::Jpg,
            target_width: 1024,
            no_upscale: true,
            quality: 100,
            delete_originals: false,
            ..ResizerSettings::default()
        });
        let summary = process_batch(&[src], &run_opts);
        assert_eq!(summary.succeeded, 1);

        let out = image::open(dir.path().join("alpha.jpg")).unwrap().to_rgb8();
        let bg = out.get_pixel(0, 0);
        assert!(bg[0] >= 245 && bg[1] >= 245 && bg[2] >= 245);
    }

    #[test]
    fn batch_collision_preserves_existing_files() {
        let dir = TempWorkDir::new("collision");
        let png = dir.path().join("photo.png");
        let jpg = dir.path().join("photo.jpg");
        write_test_png(&png, 100, 100);
        write_noisy_jpeg(&jpg, 100, 100, 95);

        let run_opts = opts(ResizerSettings {
            format: OutputFormat::Jpg,
            quality: 100,
            delete_originals: false,
            ..ResizerSettings::default()
        });
        let summary = process_batch(&[png, jpg], &run_opts);
        assert_eq!(summary.succeeded, 2);
        assert_eq!(summary.skipped, 0);
        assert_eq!(summary.failed, 0);
        assert!(dir.path().join("photo (1).jpg").is_file());
        assert!(dir.path().join("photo (2).jpg").is_file());
    }

    #[test]
    fn readonly_file_overwrite_in_place() {
        let dir = TempWorkDir::new("readonly");
        let jpg = dir.path().join("locked.jpg");
        write_noisy_jpeg(&jpg, 300, 150, 95);

        let mut perms = fs::metadata(&jpg).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&jpg, perms).unwrap();

        let run_opts = opts(ResizerSettings {
            format: OutputFormat::Jpg,
            target_width: 120,
            no_upscale: true,
            quality: 90,
            delete_originals: true,
            ..ResizerSettings::default()
        });
        let summary = process_batch(std::slice::from_ref(&jpg), &run_opts);
        assert_eq!(summary.succeeded, 1);
        assert_eq!(summary.skipped, 0);
        assert_eq!(summary.failed, 0);
        assert!(summary.bytes_after < summary.bytes_before);

        let updated = image::open(&jpg).unwrap();
        assert_eq!((updated.width(), updated.height()), (120, 60));
    }

    #[test]
    fn jpg_to_jpg_skips_when_not_smaller_and_quality_below_100() {
        let dir = TempWorkDir::new("jpg_skip");
        let primary_jpg = dir.path().join("small.jpg");
        let alt_jpeg = dir.path().join("small_alt.jpeg");
        write_noisy_jpeg(&primary_jpg, 120, 120, 30);
        write_noisy_jpeg(&alt_jpeg, 120, 120, 30);
        let orig_primary = fs::read(&primary_jpg).unwrap();
        let orig_alt = fs::read(&alt_jpeg).unwrap();

        let compress_opts = opts(ResizerSettings {
            format: OutputFormat::Jpg,
            target_width: 1024,
            no_upscale: true,
            quality: 95,
            delete_originals: true,
            ..ResizerSettings::default()
        });
        let summary = process_batch(&[primary_jpg.clone(), alt_jpeg.clone()], &compress_opts);
        assert_eq!(summary.succeeded, 0);
        assert_eq!(summary.skipped, 2);
        assert_eq!(summary.warnings, 0);
        assert_eq!(summary.failed, 0);
        assert_eq!(summary.bytes_before, 0);
        assert_eq!(summary.bytes_after, 0);
        assert!(summary.log_path.is_none());
        assert!(!dir.path().join("log.txt").exists());
        assert_eq!(fs::read(&primary_jpg).unwrap(), orig_primary);
        assert_eq!(fs::read(&alt_jpeg).unwrap(), orig_alt);
        assert!(!dir.path().join("small_alt.jpg").exists());

        let convert_opts = opts(ResizerSettings {
            format: OutputFormat::Jpg,
            target_width: 1024,
            no_upscale: true,
            quality: 100,
            delete_originals: false,
            ..ResizerSettings::default()
        });
        let summary_full = process_batch(&[primary_jpg, alt_jpeg], &convert_opts);
        assert_eq!(summary_full.succeeded, 2);
        assert_eq!(summary_full.skipped, 0);
        assert!(summary_full.bytes_after > summary_full.bytes_before);
        assert!(dir.path().join("small (1).jpg").is_file());
        assert!(dir.path().join("small_alt.jpg").is_file());
    }

    #[test]
    fn jpg_to_jpg_downscale_adapts_quality_and_upscale_does_not_skip() {
        let dir = TempWorkDir::new("jpg_adaptive");
        let src = dir.path().join("heavy.jpg");
        write_noisy_jpeg(&src, 600, 600, 25);
        let orig_len = fs::metadata(&src).unwrap().len();

        let downscale_opts = opts(ResizerSettings {
            format: OutputFormat::Jpg,
            target_width: 450,
            no_upscale: true,
            quality: 95,
            delete_originals: true,
            ..ResizerSettings::default()
        });
        let summary = process_batch(std::slice::from_ref(&src), &downscale_opts);
        assert_eq!(summary.succeeded, 1);
        assert_eq!(summary.skipped, 0);
        assert_eq!(summary.failed, 0);
        assert_eq!(summary.bytes_before, orig_len);
        assert!(summary.bytes_after < orig_len);
        let out_img = image::open(&src).unwrap();
        assert_eq!((out_img.width(), out_img.height()), (450, 450));

        let small = dir.path().join("small.jpg");
        write_noisy_jpeg(&small, 120, 120, 30);
        let upscale_opts = opts(ResizerSettings {
            format: OutputFormat::Jpg,
            target_width: 240,
            no_upscale: false,
            quality: 90,
            delete_originals: true,
            ..ResizerSettings::default()
        });
        let up_summary = process_batch(std::slice::from_ref(&small), &upscale_opts);
        assert_eq!(up_summary.succeeded, 1);
        assert_eq!(up_summary.skipped, 0);
        let up_img = image::open(&small).unwrap();
        assert_eq!((up_img.width(), up_img.height()), (240, 240));
    }

    #[test]
    fn jpg_to_jpg_saves_when_smaller_and_tracks_bytes() {
        let dir = TempWorkDir::new("jpg_smaller");
        let src = dir.path().join("photo.jpg");
        write_noisy_jpeg(&src, 400, 400, 98);
        let orig_len = fs::metadata(&src).unwrap().len();

        let run_opts = opts(ResizerSettings {
            format: OutputFormat::Jpg,
            target_width: 200,
            no_upscale: true,
            quality: 75,
            delete_originals: true,
            ..ResizerSettings::default()
        });
        let summary = process_batch(std::slice::from_ref(&src), &run_opts);
        assert_eq!(summary.succeeded, 1);
        assert_eq!(summary.skipped, 0);
        assert_eq!(summary.failed, 0);
        assert_eq!(summary.bytes_before, orig_len);
        assert!(summary.bytes_after > 0 && summary.bytes_after < orig_len);
        assert_eq!(fs::metadata(&src).unwrap().len(), summary.bytes_after);
    }

    #[test]
    fn png_to_jpg_converts_even_when_output_is_larger() {
        let dir = TempWorkDir::new("png_to_jpg_larger");
        let src = dir.path().join("tiny.png");
        write_test_png(&src, 16, 16);

        let run_opts = opts(ResizerSettings {
            format: OutputFormat::Jpg,
            target_width: 1024,
            no_upscale: true,
            quality: 95,
            delete_originals: false,
            ..ResizerSettings::default()
        });
        let summary = process_batch(&[src], &run_opts);
        assert_eq!(summary.succeeded, 1);
        assert_eq!(summary.skipped, 0);
        assert!(summary.bytes_after > summary.bytes_before);
        assert!(dir.path().join("tiny.jpg").is_file());
    }

    #[test]
    fn missing_file_writes_timestamped_log() {
        let dir = TempWorkDir::new("missing_log");
        let missing = dir.path().join("absent.png");

        let summary = process_batch(&[missing], &opts(ResizerSettings::default()));
        assert_eq!(summary.succeeded, 0);
        assert_eq!(summary.failed, 1);

        let log_path = summary.log_path.expect("log_path should be set");
        let log_text = fs::read_to_string(&log_path).unwrap();
        assert!(log_text.contains("UTC]"));
        assert!(log_text.contains("absent.png"));
    }

    #[test]
    fn mixed_batch_processes_png_when_pdf_fails() {
        let dir = TempWorkDir::new("mixed_pdf");
        let png = dir.path().join("ok.png");
        let broken_pdf = dir.path().join("broken.pdf");
        write_test_png(&png, 200, 100);
        fs::write(&broken_pdf, b"not a valid pdf").unwrap();

        let run_opts = opts(ResizerSettings {
            format: OutputFormat::Jpg,
            target_width: 100,
            delete_originals: false,
            ..ResizerSettings::default()
        });
        let summary = process_batch(&[png, broken_pdf.clone()], &run_opts);
        assert_eq!(summary.total, 2);
        assert_eq!(summary.succeeded, 1);
        assert_eq!(summary.failed, 1);
        assert!(dir.path().join("ok.jpg").is_file());
        assert!(broken_pdf.is_file());
        assert!(summary.log_path.is_some());
    }

    #[test]
    fn broken_non_heif_file_does_not_mention_heic_in_batch_error() {
        let dir = TempWorkDir::new("broken_plain");
        let broken = dir.path().join("broken.jpg");
        fs::write(&broken, b"not a valid jpeg").unwrap();

        let summary = process_batch(&[broken], &opts(ResizerSettings::default()));
        assert_eq!(summary.failed, 1);
        assert_eq!(summary.warnings, 0);
        assert!(!summary.errors[0].contains("HEIC:"));
    }

    #[test]
    fn compress_pdf_batch_creates_suffixed_copy_and_handles_collisions() {
        let dir = TempWorkDir::new("pdf_compress_copy");
        let src = dir.path().join("scan.pdf");
        let original = pdf_compress::tests::sample_compressible_pdf();
        fs::write(&src, &original).unwrap();

        let run_opts = opts(ResizerSettings {
            pdf_compress_dpi: 144,
            pdf_compress_quality: 75,
            pdf_compress_replace: false,
            ..ResizerSettings::default()
        });

        let first_run = compress_pdf_batch(std::slice::from_ref(&src), &run_opts);
        assert_eq!(first_run.succeeded, 1);
        assert_eq!(first_run.skipped, 0);
        assert_eq!(first_run.warnings, 0);
        assert_eq!(first_run.failed, 0);
        assert_eq!(first_run.bytes_before, original.len() as u64);
        assert!(first_run.bytes_after > 0 && first_run.bytes_after < first_run.bytes_before);

        let copy_one = dir.path().join("scan_144_75.pdf");
        assert!(copy_one.is_file());
        assert!(fs::metadata(&copy_one).unwrap().len() < original.len() as u64);
        assert_eq!(fs::read(&src).unwrap(), original);

        let second_run = compress_pdf_batch(&[src], &run_opts);
        assert_eq!(second_run.succeeded, 1);
        assert!(dir.path().join("scan_144_75 (1).pdf").is_file());
    }

    #[test]
    fn compress_pdf_batch_replaces_readonly_original_in_place() {
        let dir = TempWorkDir::new("pdf_compress_replace");
        let src = dir.path().join("locked_scan.pdf");
        let original = pdf_compress::tests::sample_compressible_pdf();
        fs::write(&src, &original).unwrap();

        let mut perms = fs::metadata(&src).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&src, perms).unwrap();

        let run_opts = opts(ResizerSettings {
            pdf_compress_dpi: 144,
            pdf_compress_quality: 75,
            pdf_compress_replace: true,
            ..ResizerSettings::default()
        });

        let summary = compress_pdf_batch(std::slice::from_ref(&src), &run_opts);
        assert_eq!(summary.succeeded, 1, "errors: {:?}", summary.errors);
        assert_eq!(summary.skipped, 0);
        assert_eq!(summary.warnings, 0);
        assert_eq!(summary.failed, 0);
        assert!(fs::metadata(&src).unwrap().len() < original.len() as u64);
        assert!(!dir.path().join("locked_scan_144_75.pdf").exists());
    }

    #[test]
    fn compress_pdf_batch_skips_non_compressible_without_log() {
        let dir = TempWorkDir::new("pdf_compress_skip");
        let src = dir.path().join("vector.pdf");
        let original = pdf_compress::tests::sample_text_only_pdf();
        fs::write(&src, &original).unwrap();

        let run_opts = opts(ResizerSettings {
            pdf_compress_dpi: 144,
            pdf_compress_quality: 75,
            pdf_compress_replace: false,
            ..ResizerSettings::default()
        });

        let summary = compress_pdf_batch(std::slice::from_ref(&src), &run_opts);
        assert_eq!(summary.succeeded, 0);
        assert_eq!(summary.skipped, 1);
        assert_eq!(summary.warnings, 0);
        assert_eq!(summary.failed, 0);
        assert!(summary.log_path.is_none());
        assert!(!dir.path().join("log.txt").exists());
        assert!(!dir.path().join("vector_144_75.pdf").exists());
        assert_eq!(fs::read(&src).unwrap(), original);
    }

    #[test]
    fn compress_pdf_batch_rejects_non_pdf_file() {
        let dir = TempWorkDir::new("pdf_compress_non_pdf");
        let png = dir.path().join("photo.png");
        write_test_png(&png, 64, 64);

        let summary = compress_pdf_batch(&[png], &opts(ResizerSettings::default()));
        assert_eq!(summary.succeeded, 0);
        assert_eq!(summary.skipped, 0);
        assert_eq!(summary.warnings, 0);
        assert_eq!(summary.failed, 1);
        assert!(summary.errors[0].contains("not a PDF"));
    }

    #[test]
    fn images_to_pdf_batch_merges_in_natural_order_and_preserves_originals() {
        let dir = TempWorkDir::new("images_to_pdf_order");
        let scans = dir.path().join("Scans");
        fs::create_dir(&scans).unwrap();

        let page_ten = scans.join("page_10.png");
        let page_two = scans.join("page_2.png");
        let page_one = scans.join("page_1.png");
        write_test_png(&page_ten, 100, 100);
        write_test_png(&page_two, 200, 100);
        write_test_png(&page_one, 300, 100);

        let run_opts = opts(ResizerSettings {
            target_width: 1024,
            no_upscale: true,
            quality: 85,
            delete_originals: true,
            ..ResizerSettings::default()
        });

        let summary = images_to_pdf_batch(
            &[page_ten.clone(), page_two.clone(), page_one.clone()],
            &run_opts,
        );
        assert_eq!(summary.total, 3);
        assert_eq!(summary.succeeded, 3);
        assert_eq!(summary.failed, 0);
        assert!(summary.bytes_before > 0);
        assert!(summary.bytes_after > 0);
        assert!(summary.log_path.is_none());

        assert!(page_one.is_file());
        assert!(page_two.is_file());
        assert!(page_ten.is_file());

        let out_pdf = scans.join("Scans.pdf");
        assert!(out_pdf.is_file());
        let doc = Document::load(&out_pdf).unwrap();
        let page_ids: Vec<_> = doc.get_pages().into_values().collect();
        assert_eq!(page_ids.len(), 3);

        let widths: Vec<f32> = page_ids
            .into_iter()
            .map(|id| {
                let page_dict = doc.get_object(id).unwrap().as_dict().unwrap();
                let media_box = page_dict.get(b"MediaBox").unwrap().as_array().unwrap();
                media_box[2].as_float().unwrap()
            })
            .collect();
        assert!(widths[0] > widths[1] && widths[1] > widths[2]);

        let second_run = images_to_pdf_batch(&[page_one, page_two], &run_opts);
        assert_eq!(second_run.succeeded, 2);
        assert!(scans.join("Scans (1).pdf").is_file());
    }

    #[test]
    fn images_to_pdf_batch_uses_file_stem_for_single_and_logs_invalid() {
        let dir = TempWorkDir::new("images_to_pdf_single");
        let single = dir.path().join("certificate.png");
        write_test_png(&single, 160, 120);

        let run_opts = opts(ResizerSettings::default());
        let ok = images_to_pdf_batch(&[single], &run_opts);
        assert_eq!(ok.succeeded, 1);
        assert_eq!(ok.failed, 0);
        assert!(dir.path().join("certificate.pdf").is_file());

        let missing = dir.path().join("absent.jpg");
        let pdf_src = dir.path().join("already.pdf");
        fs::write(&pdf_src, b"%PDF-1.5").unwrap();
        let bad = images_to_pdf_batch(&[missing, pdf_src], &run_opts);
        assert_eq!(bad.succeeded, 0);
        assert_eq!(bad.failed, 2);
        assert_eq!(bad.bytes_before, 0);
        assert_eq!(bad.bytes_after, 0);
        assert!(bad.log_path.is_some());
    }

    #[cfg(windows)]
    #[test]
    fn long_path_processing_succeeds() {
        let dir = TempWorkDir::new("longpath");
        let mut deep = dir.path().to_path_buf();
        for idx in 0..8 {
            deep.push(format!("segment_{idx:02}_0123456789abcdef0123456789"));
        }
        fs::create_dir_all(to_fs_path(&deep)).unwrap();

        let src = deep.join("deep_photo.png");
        assert!(src.to_string_lossy().len() > 265);
        write_test_png(&src, 320, 160);

        let run_opts = opts(ResizerSettings {
            format: OutputFormat::Jpg,
            target_width: 160,
            no_upscale: true,
            delete_originals: true,
            ..ResizerSettings::default()
        });
        let summary = process_batch(std::slice::from_ref(&src), &run_opts);
        assert_eq!(summary.succeeded, 1, "errors: {:?}", summary.errors);
        assert_eq!(summary.failed, 0);

        let out = deep.join("deep_photo.jpg");
        assert!(to_fs_path(&out).is_file());
        assert!(!to_fs_path(&src).exists());
    }
}
