//! Single-pass parallel `TIFF -> compressed PDF` and `TIFF -> IMG` exports
//! shared by the GUI and `kadrj-worker`.

use std::collections::HashSet;
use std::fs;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError, mpsc};

use image::{DynamicImage, RgbaImage};
use rayon::prelude::*;

use crate::encode::save_image_atomic;
use crate::fs_ops::{panic_message, reserve_named_output_path, reserve_output_dir, to_fs_path};
use crate::pdf_merge::{PreparedPage, prepare_dynamic_page_for_dpi, save_pdf_pages_atomic};
use crate::pdf_render::{format_page_filename, format_page_stem};
use crate::resize::resize_to_target;
use crate::settings::{MessageLocale, OutputFormat, ResizeMode, ResizerSettings};
use crate::tiff_io::{
    TiffRgbaPage, decode_current_ifd_frame, decode_tiff_page, index_tiff_pages, open_tiff_decoder,
};

#[derive(Debug, Clone, Copy)]
pub struct TiffToPdfRequest<'a> {
    pub source_path: &'a Path,
    pub target_path: Option<&'a Path>,
    pub dpi: u32,
    pub quality: u8,
    pub locale: MessageLocale,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TiffToPdfOutcome {
    pub output_path: PathBuf,
    pub pages_exported: usize,
    pub original_bytes: u64,
    pub output_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TiffToImagesTarget {
    SingleFile(PathBuf),
    Directory {
        base_dir: PathBuf,
        use_subfolder: bool,
    },
}

#[derive(Debug, Clone)]
pub struct TiffToImagesRequest<'a> {
    pub source_path: &'a Path,
    pub single_page_index: Option<usize>,
    pub target: TiffToImagesTarget,
    pub format: OutputFormat,
    pub quality: u8,
    pub resize_target: Option<(u32, ResizeMode)>,
    pub locale: MessageLocale,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TiffToImagesOutcome {
    pub output_location: PathBuf,
    pub pages_exported: usize,
    pub output_bytes: u64,
}

fn catch_tiff_panic<T, F>(locale: MessageLocale, work: F) -> Result<T, String>
where
    F: FnOnce() -> Result<T, String>,
{
    match panic::catch_unwind(AssertUnwindSafe(work)) {
        Ok(res) => res,
        Err(payload) => Err(format!(
            "{}: {}",
            locale.pick("Внутренняя ошибка", "Internal error"),
            panic_message(payload.as_ref())
        )),
    }
}

fn encode_tiff_rgba_page(
    frame: TiffRgbaPage,
    dpi: u32,
    quality: u8,
    locale: MessageLocale,
) -> Result<PreparedPage, String> {
    let rgba = RgbaImage::from_raw(frame.width, frame.height, frame.pixels).ok_or_else(|| {
        locale
            .pick("Некорректный кадр страницы TIFF", "Invalid TIFF page frame")
            .to_string()
    })?;
    let dyn_img = DynamicImage::ImageRgba8(rgba);
    prepare_dynamic_page_for_dpi(&dyn_img, dpi, quality, locale)
}

fn run_parallel_tiff_pipeline<F>(
    source_path: &Path,
    total_pages: usize,
    dpi: u32,
    quality: u8,
    locale: MessageLocale,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<Option<Vec<PreparedPage>>, String>
where
    F: FnMut(u8),
{
    let channel_cap = (rayon::current_num_threads() * 2).clamp(4, 12);
    let (raw_tx, raw_rx) = mpsc::sync_channel::<Result<(usize, TiffRgbaPage), String>>(channel_cap);
    let (done_tx, done_rx) = mpsc::channel::<(usize, Result<PreparedPage, String>)>();
    let failed_flag = AtomicBool::new(false);

    let mut slots: Vec<Option<PreparedPage>> = (0..total_pages).map(|_| None).collect();
    let mut first_error: Option<String> = None;
    let mut completed = 0usize;

    std::thread::scope(|scope| {
        let failed_ref = &failed_flag;
        scope.spawn(move || {
            let mut decoder = match open_tiff_decoder(source_path) {
                Ok(dec) => dec,
                Err(err) => {
                    let _ = raw_tx.send(Err(err));
                    return;
                }
            };
            for page_idx in 0..total_pages {
                if cancel.load(Ordering::Relaxed) || failed_ref.load(Ordering::Relaxed) {
                    break;
                }
                let page_res = catch_tiff_panic(locale, || {
                    decode_current_ifd_frame(&mut decoder, source_path, page_idx)
                });
                let is_err = page_res.is_err();
                if raw_tx
                    .send(page_res.map(|frame| (page_idx, frame)))
                    .is_err()
                    || is_err
                {
                    break;
                }
                if page_idx + 1 < total_pages
                    && let Err(err) = decoder.next_image()
                {
                    let _ = raw_tx.send(Err(format!(
                        "TIFF seek to page {} failed: {err}",
                        page_idx + 1
                    )));
                    break;
                }
            }
        });

        scope.spawn(move || {
            raw_rx
                .into_iter()
                .par_bridge()
                .for_each_with(done_tx, |tx, item| {
                    if cancel.load(Ordering::Relaxed) || failed_ref.load(Ordering::Relaxed) {
                        return;
                    }
                    match item {
                        Ok((idx, frame)) => {
                            let encoded = catch_tiff_panic(locale, || {
                                encode_tiff_rgba_page(frame, dpi, quality, locale)
                            });
                            if encoded.is_err() {
                                failed_ref.store(true, Ordering::Relaxed);
                            }
                            let _ = tx.send((idx, encoded));
                        }
                        Err(err) => {
                            failed_ref.store(true, Ordering::Relaxed);
                            let _ = tx.send((0, Err(err)));
                        }
                    }
                });
        });

        for (idx, res) in done_rx {
            match res {
                Ok(prepared) => {
                    if let Some(slot) = slots.get_mut(idx) {
                        *slot = Some(prepared);
                    }
                    completed += 1;
                    let pct = 5 + ((completed * 85) / total_pages.max(1)) as u8;
                    on_progress(pct.min(90));
                }
                Err(err) => {
                    if first_error.is_none() {
                        first_error = Some(err);
                    }
                }
            }
        }
    });

    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    if let Some(err) = first_error {
        return Err(err);
    }
    let ordered: Vec<PreparedPage> = slots.into_iter().flatten().collect();
    if ordered.is_empty() {
        return Err(locale
            .pick("TIFF не содержит страниц", "TIFF contains no pages")
            .to_string());
    }
    Ok(Some(ordered))
}

pub fn export_tiff_to_pdf_with_progress<F>(
    req: &TiffToPdfRequest<'_>,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<Option<TiffToPdfOutcome>, String>
where
    F: FnMut(u8),
{
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    on_progress(2);
    let original_bytes = fs::metadata(to_fs_path(req.source_path)).map_or(0, |meta| meta.len());
    let page_infos = index_tiff_pages(req.source_path)?;
    let total_pages = page_infos.len();
    on_progress(5);

    let safe_dpi = req.dpi.clamp(36, 600);
    let safe_quality = req.quality.clamp(1, 100);
    let Some(pages) = run_parallel_tiff_pipeline(
        req.source_path,
        total_pages,
        safe_dpi,
        safe_quality,
        req.locale,
        cancel,
        &mut on_progress,
    )?
    else {
        return Ok(None);
    };

    let pages_exported = pages.len();
    let output_path = if let Some(explicit) = req.target_path {
        explicit.to_path_buf()
    } else {
        let parent = req.source_path.parent().unwrap_or_else(|| Path::new(""));
        let stem = req.source_path.file_stem().map_or_else(
            || "document".to_string(),
            |s| s.to_string_lossy().into_owned(),
        );
        let reserved = Mutex::new(HashSet::new());
        reserve_named_output_path(parent, &stem, "pdf", &reserved)
    };

    on_progress(92);
    let output_bytes = save_pdf_pages_atomic(pages, &output_path, req.locale)?;
    on_progress(100);
    Ok(Some(TiffToPdfOutcome {
        output_path,
        pages_exported,
        original_bytes,
        output_bytes,
    }))
}

fn prepare_tiff_image_dir(
    target: &TiffToImagesTarget,
    stem: &str,
    expected_pages: usize,
    reserved: &Mutex<HashSet<String>>,
    locale: MessageLocale,
) -> Result<(Option<PathBuf>, Option<PathBuf>), String> {
    match target {
        TiffToImagesTarget::SingleFile(path) => {
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
            {
                fs::create_dir_all(to_fs_path(parent)).map_err(|err| err.to_string())?;
            }
            Ok((None, None))
        }
        TiffToImagesTarget::Directory {
            base_dir,
            use_subfolder,
        } => {
            if expected_pages > 1 && *use_subfolder {
                let anchor = base_dir.join(format!("{stem}.tif"));
                let created = reserve_output_dir(&anchor, reserved, locale)?;
                Ok((Some(created.clone()), Some(created)))
            } else {
                fs::create_dir_all(to_fs_path(base_dir)).map_err(|err| err.to_string())?;
                Ok((Some(base_dir.clone()), None))
            }
        }
    }
}

struct TiffImageSaveCtx<'a> {
    req: &'a TiffToImagesRequest<'a>,
    encode_settings: &'a ResizerSettings,
    out_dir: Option<&'a Path>,
    stem: &'a str,
    total_pages: usize,
    expected_pages: usize,
    reserved: &'a Mutex<HashSet<String>>,
    single_written: &'a Mutex<Option<PathBuf>>,
}

fn resolve_tiff_image_output_path(ctx: &TiffImageSaveCtx<'_>, page_index: usize) -> PathBuf {
    let ext = ctx.req.format.extension();
    match &ctx.req.target {
        TiffToImagesTarget::SingleFile(path) => path.clone(),
        TiffToImagesTarget::Directory { use_subfolder, .. } => {
            let dir = ctx.out_dir.unwrap_or_else(|| Path::new(""));
            let page_num = page_index + 1;
            if ctx.expected_pages > 1 && *use_subfolder {
                dir.join(format_page_filename(
                    ctx.stem,
                    page_num,
                    ctx.total_pages,
                    ext,
                ))
            } else if ctx.expected_pages == 1 && ctx.total_pages <= 1 {
                reserve_named_output_path(dir, ctx.stem, ext, ctx.reserved)
            } else {
                let page_stem = format_page_stem(ctx.stem, page_num, ctx.total_pages);
                reserve_named_output_path(dir, &page_stem, ext, ctx.reserved)
            }
        }
    }
}

fn save_tiff_frame_as_image(
    ctx: &TiffImageSaveCtx<'_>,
    page_index: usize,
    frame: TiffRgbaPage,
) -> Result<u64, String> {
    let rgba = RgbaImage::from_raw(frame.width, frame.height, frame.pixels).ok_or_else(|| {
        ctx.req
            .locale
            .pick("Некорректный кадр страницы TIFF", "Invalid TIFF page frame")
            .to_string()
    })?;
    let raw_img = DynamicImage::ImageRgba8(rgba);
    let prepared = if let Some((limit, mode)) = ctx.req.resize_target {
        resize_to_target(raw_img, limit.max(1), mode, true)
    } else {
        raw_img
    };
    let out_path = resolve_tiff_image_output_path(ctx, page_index);
    let written = save_image_atomic(&prepared, &out_path, ctx.encode_settings, ctx.req.locale)
        .map_err(|err| err.to_string())?;
    if ctx.expected_pages == 1 {
        let mut slot = ctx
            .single_written
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *slot = Some(out_path);
    }
    Ok(written)
}

fn run_parallel_tiff_images_pipeline<F>(
    ctx: &TiffImageSaveCtx<'_>,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<Option<(usize, u64)>, String>
where
    F: FnMut(u8),
{
    let channel_cap = (rayon::current_num_threads() * 2).clamp(4, 12);
    let (raw_tx, raw_rx) = mpsc::sync_channel::<Result<(usize, TiffRgbaPage), String>>(channel_cap);
    let (done_tx, done_rx) = mpsc::channel::<Result<u64, String>>();
    let failed_flag = AtomicBool::new(false);
    let output_bytes = AtomicU64::new(0);
    let mut completed = 0usize;
    let mut first_error: Option<String> = None;

    std::thread::scope(|scope| {
        let failed_ref = &failed_flag;
        scope.spawn(move || {
            if let Some(target_idx) = ctx.req.single_page_index {
                let page_res = catch_tiff_panic(ctx.req.locale, || {
                    decode_tiff_page(ctx.req.source_path, target_idx)
                });
                let _ = raw_tx.send(page_res.map(|frame| (target_idx, frame)));
                return;
            }
            let mut decoder = match open_tiff_decoder(ctx.req.source_path) {
                Ok(dec) => dec,
                Err(err) => {
                    let _ = raw_tx.send(Err(err));
                    return;
                }
            };
            for page_idx in 0..ctx.total_pages {
                if cancel.load(Ordering::Relaxed) || failed_ref.load(Ordering::Relaxed) {
                    break;
                }
                let page_res = catch_tiff_panic(ctx.req.locale, || {
                    decode_current_ifd_frame(&mut decoder, ctx.req.source_path, page_idx)
                });
                let is_err = page_res.is_err();
                if raw_tx
                    .send(page_res.map(|frame| (page_idx, frame)))
                    .is_err()
                    || is_err
                {
                    break;
                }
                if page_idx + 1 < ctx.total_pages
                    && let Err(err) = decoder.next_image()
                {
                    let _ = raw_tx.send(Err(format!(
                        "TIFF seek to page {} failed: {err}",
                        page_idx + 1
                    )));
                    break;
                }
            }
        });

        scope.spawn(move || {
            raw_rx
                .into_iter()
                .par_bridge()
                .for_each_with(done_tx, |tx, item| {
                    if cancel.load(Ordering::Relaxed) || failed_ref.load(Ordering::Relaxed) {
                        return;
                    }
                    let res = match item {
                        Ok((idx, frame)) => catch_tiff_panic(ctx.req.locale, || {
                            save_tiff_frame_as_image(ctx, idx, frame)
                        }),
                        Err(err) => Err(err),
                    };
                    if res.is_err() {
                        failed_ref.store(true, Ordering::Relaxed);
                    }
                    let _ = tx.send(res);
                });
        });

        for res in done_rx {
            match res {
                Ok(bytes) => {
                    completed += 1;
                    output_bytes.fetch_add(bytes, Ordering::Relaxed);
                    let pct = 5 + ((completed * 93) / ctx.expected_pages.max(1)) as u8;
                    on_progress(pct.min(98));
                }
                Err(err) => {
                    if first_error.is_none() {
                        first_error = Some(err);
                    }
                }
            }
        }
    });

    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    if let Some(err) = first_error {
        return Err(err);
    }
    Ok(Some((completed, output_bytes.into_inner())))
}

pub fn export_tiff_to_images_with_progress<F>(
    req: &TiffToImagesRequest<'_>,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<Option<TiffToImagesOutcome>, String>
where
    F: FnMut(u8),
{
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    on_progress(2);
    let page_infos = index_tiff_pages(req.source_path)?;
    let total_pages = page_infos.len();
    if let Some(idx) = req.single_page_index
        && idx >= total_pages
    {
        return Err(format!(
            "TIFF page index {idx} out of bounds ({total_pages})"
        ));
    }
    let expected_pages = if req.single_page_index.is_some() {
        1
    } else {
        total_pages
    };
    let stem = req.source_path.file_stem().map_or_else(
        || "document".to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let reserved = Mutex::new(HashSet::new());
    let (out_dir, created_dir) =
        prepare_tiff_image_dir(&req.target, &stem, expected_pages, &reserved, req.locale)?;
    let (target_width, resize_mode) = req.resize_target.unwrap_or((1, ResizeMode::Width));
    let encode_settings = ResizerSettings {
        format: req.format,
        target_width: target_width.max(1),
        resize_mode,
        no_upscale: true,
        quality: req.quality.clamp(1, 100),
        ..ResizerSettings::default()
    };
    let single_written = Mutex::new(None);
    let ctx = TiffImageSaveCtx {
        req,
        encode_settings: &encode_settings,
        out_dir: out_dir.as_deref(),
        stem: &stem,
        total_pages,
        expected_pages,
        reserved: &reserved,
        single_written: &single_written,
    };
    on_progress(5);
    let run_res = run_parallel_tiff_images_pipeline(&ctx, cancel, &mut on_progress);
    let (pages_exported, output_bytes) = match run_res {
        Ok(Some(stats)) if stats.0 > 0 => stats,
        Ok(None) => {
            if let Some(dir) = created_dir {
                let _ = fs::remove_dir(to_fs_path(&dir));
            }
            return Ok(None);
        }
        Ok(Some(_)) => {
            if let Some(dir) = created_dir {
                let _ = fs::remove_dir(to_fs_path(&dir));
            }
            return Err(req
                .locale
                .pick("TIFF не содержит страниц", "TIFF contains no pages")
                .to_string());
        }
        Err(err) => {
            if let Some(dir) = created_dir {
                let _ = fs::remove_dir(to_fs_path(&dir));
            }
            return Err(err);
        }
    };

    on_progress(100);
    let output_location = match &req.target {
        TiffToImagesTarget::SingleFile(path) => path.clone(),
        TiffToImagesTarget::Directory { .. } => single_written
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner)
            .or(out_dir)
            .unwrap_or_default(),
    };
    Ok(Some(TiffToImagesOutcome {
        output_location,
        pages_exported,
        output_bytes,
    }))
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use image::GenericImageView;
    use lopdf::Document;
    use tiff::encoder::TiffEncoder;
    use tiff::encoder::colortype::RGB8;

    use crate::settings::{MessageLocale, OutputFormat, ResizeMode};

    use super::{
        TiffToImagesRequest, TiffToImagesTarget, TiffToPdfRequest,
        export_tiff_to_images_with_progress, export_tiff_to_pdf_with_progress,
    };

    static TIFF_EXPORT_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = TIFF_EXPORT_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kadrj_tiff_export_test_{label}_{}_{seq}",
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
    fn parallel_tiff_to_pdf_preserves_page_order_progress_and_cancel() {
        let dir = TempDir::new("parallel_pdf");
        let tiff_path = dir.path.join("multi.tif");
        {
            let mut file = File::create(&tiff_path).unwrap();
            let mut enc = TiffEncoder::new(&mut file).unwrap();
            enc.write_image::<RGB8>(120, 80, &[220, 20, 20].repeat(120 * 80))
                .unwrap();
            enc.write_image::<RGB8>(80, 120, &[20, 220, 20].repeat(80 * 120))
                .unwrap();
            enc.write_image::<RGB8>(100, 100, &[20, 20, 220].repeat(100 * 100))
                .unwrap();
        }

        let cancel = AtomicBool::new(false);
        let mut progress_steps = Vec::new();
        let req = TiffToPdfRequest {
            source_path: &tiff_path,
            target_path: None,
            dpi: 200,
            quality: 80,
            locale: MessageLocale::En,
        };
        let out = export_tiff_to_pdf_with_progress(&req, &cancel, |pct| progress_steps.push(pct))
            .unwrap()
            .expect("export should succeed");
        assert_eq!(out.pages_exported, 3);
        assert_eq!(out.output_path, dir.path.join("multi.pdf"));
        assert_eq!(progress_steps.last().copied(), Some(100));
        assert!(progress_steps.windows(2).all(|w| w[0] <= w[1]));

        let doc = Document::load(&out.output_path).unwrap();
        assert_eq!(doc.get_pages().len(), 3);

        let cancelled = AtomicBool::new(true);
        let aborted = export_tiff_to_pdf_with_progress(&req, &cancelled, |_| {}).unwrap();
        assert!(aborted.is_none());
    }

    #[test]
    fn parallel_tiff_to_images_exports_single_all_subfolder_and_honors_cancel() {
        let dir = TempDir::new("parallel_imgs");
        let tiff_path = dir.path.join("scan.tif");
        {
            let mut file = File::create(&tiff_path).unwrap();
            let mut enc = TiffEncoder::new(&mut file).unwrap();
            enc.write_image::<RGB8>(120, 80, &[220, 20, 20].repeat(120 * 80))
                .unwrap();
            enc.write_image::<RGB8>(80, 120, &[20, 220, 20].repeat(80 * 120))
                .unwrap();
        }

        let cancel = AtomicBool::new(false);
        let single_out = dir.path.join("page2.png");
        let single_req = TiffToImagesRequest {
            source_path: &tiff_path,
            single_page_index: Some(1),
            target: TiffToImagesTarget::SingleFile(single_out.clone()),
            format: OutputFormat::Png,
            quality: 90,
            resize_target: None,
            locale: MessageLocale::En,
        };
        let page_outcome = export_tiff_to_images_with_progress(&single_req, &cancel, |_| {})
            .unwrap()
            .expect("single page export should succeed");
        assert_eq!(page_outcome.pages_exported, 1);
        assert_eq!(image::open(&single_out).unwrap().dimensions(), (80, 120));

        let all_req = TiffToImagesRequest {
            source_path: &tiff_path,
            single_page_index: None,
            target: TiffToImagesTarget::Directory {
                base_dir: dir.path.clone(),
                use_subfolder: true,
            },
            format: OutputFormat::Jpg,
            quality: 85,
            resize_target: Some((60, ResizeMode::MaxSide)),
            locale: MessageLocale::En,
        };
        let mut steps = Vec::new();
        let batch_outcome =
            export_tiff_to_images_with_progress(&all_req, &cancel, |pct| steps.push(pct))
                .unwrap()
                .expect("all pages export should succeed");
        assert_eq!(batch_outcome.pages_exported, 2);
        assert_eq!(batch_outcome.output_location, dir.path.join("scan"));
        assert_eq!(
            image::open(dir.path.join("scan").join("scan_001.jpg"))
                .unwrap()
                .dimensions(),
            (60, 40)
        );
        assert_eq!(steps.last().copied(), Some(100));
        assert!(steps.windows(2).all(|win| win[0] <= win[1]));

        let cancelled = AtomicBool::new(true);
        assert!(
            export_tiff_to_images_with_progress(&all_req, &cancelled, |_| {})
                .unwrap()
                .is_none()
        );
    }
}
