//! Headless `PDF -> images` export session and parallel streaming consumer for `PdfPageCache`.

use std::collections::HashSet;
use std::fs;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError, mpsc};

use kadrj_pdf::{
    MAX_RENDER_DIM, MIN_RENDER_DIM, POINTS_PER_INCH, PdfError, PdfExportPageJob, PdfPageMetric,
    PdfRgbaPage,
};
use kadrj_platform::ResizerConfig;
use kadrj_resizer::encode::save_image_atomic;
use kadrj_resizer::fs_ops::{
    panic_message, reserve_named_output_path, reserve_output_dir, to_fs_path,
};
use kadrj_resizer::pdf_render::{
    compute_render_width, format_page_filename, format_page_stem, rgba_bytes_to_rgb_image,
};
use kadrj_resizer::resize::resize_to_target;
use kadrj_resizer::{DynamicImage, MessageLocale, OutputFormat, ResizeMode, ResizerSettings};

use super::{
    MAX_PDF_COMPRESS_DPI, MIN_PDF_COMPRESS_DPI, output_to_resizer_format,
    resize_mode_to_resizer_mode, resizer_format_to_output, resizer_mode_to_resize_mode,
    with_file_save_lock,
};

pub const DEFAULT_PDF_EXPORT_DPI: u32 = 200;
pub const PDF_EXPORT_DPI_PRESETS: &[u32] = &[150, 200, 300];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DocExportKind {
    #[default]
    Pdf,
    Tiff,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PdfExportSizeMode {
    #[default]
    Dpi,
    Original,
    Pixels,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PdfExportScope {
    #[default]
    CurrentPage,
    AllPages,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PdfExportTarget {
    SingleFile(PathBuf),
    Directory {
        base_dir: PathBuf,
        use_subfolder: bool,
    },
}

#[derive(Debug, Clone)]
pub struct PdfExportRunConfig {
    pub source_path: PathBuf,
    pub total_doc_pages: usize,
    pub expected_pages: usize,
    pub format: OutputFormat,
    pub quality: u8,
    pub size_mode: PdfExportSizeMode,
    pub target_size: u32,
    pub resize_mode: ResizeMode,
    pub target: PdfExportTarget,
    pub locale: MessageLocale,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfExportOutcome {
    pub output_location: PathBuf,
    pub pages_exported: usize,
    pub output_bytes: u64,
}

const fn default_scope(page_count: usize) -> PdfExportScope {
    if page_count > 1 {
        PdfExportScope::AllPages
    } else {
        PdfExportScope::CurrentPage
    }
}

const fn default_size_mode(kind: DocExportKind) -> PdfExportSizeMode {
    match kind {
        DocExportKind::Pdf => PdfExportSizeMode::Dpi,
        DocExportKind::Tiff => PdfExportSizeMode::Original,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfExportSession {
    kind: DocExportKind,
    page_count: usize,
    default_format: OutputFormat,
    default_quality: u8,
    default_dpi: u32,
    default_target_size: u32,
    default_resize_mode: ResizeMode,
    default_use_subfolder: bool,
    format: OutputFormat,
    quality: u8,
    size_mode: PdfExportSizeMode,
    dpi: u32,
    target_size: u32,
    resize_mode: ResizeMode,
    scope: PdfExportScope,
    save_next_to_source: bool,
    use_subfolder: bool,
}

impl PdfExportSession {
    #[must_use]
    pub fn new(page_count: usize, config: &ResizerConfig) -> Self {
        Self::new_for_kind(DocExportKind::Pdf, page_count, config)
    }

    #[must_use]
    pub fn new_for_kind(kind: DocExportKind, page_count: usize, config: &ResizerConfig) -> Self {
        let pages = page_count.max(1);
        let default_format = resizer_format_to_output(config.format);
        let default_quality = config.quality.clamp(1, 100);
        let default_dpi = config
            .pdf_export_dpi
            .clamp(MIN_PDF_COMPRESS_DPI, MAX_PDF_COMPRESS_DPI);
        let default_target_size = config.target_width.clamp(MIN_RENDER_DIM, MAX_RENDER_DIM);
        let default_resize_mode = resizer_mode_to_resize_mode(config.resize_mode);
        let default_use_subfolder = config.pdf_multipage_folder;
        Self {
            kind,
            page_count: pages,
            default_format,
            default_quality,
            default_dpi,
            default_target_size,
            default_resize_mode,
            default_use_subfolder,
            format: default_format,
            quality: default_quality,
            size_mode: default_size_mode(kind),
            dpi: default_dpi,
            target_size: default_target_size,
            resize_mode: default_resize_mode,
            scope: default_scope(pages),
            save_next_to_source: true,
            use_subfolder: default_use_subfolder,
        }
    }

    #[must_use]
    pub const fn kind(&self) -> DocExportKind {
        self.kind
    }

    #[must_use]
    pub const fn page_count(&self) -> usize {
        self.page_count
    }

    #[must_use]
    pub const fn format(&self) -> OutputFormat {
        self.format
    }

    #[must_use]
    pub const fn quality(&self) -> u8 {
        self.quality
    }

    #[must_use]
    pub const fn supports_quality(&self) -> bool {
        !matches!(self.format, OutputFormat::Png)
    }

    #[must_use]
    pub const fn size_mode(&self) -> PdfExportSizeMode {
        self.size_mode
    }

    #[must_use]
    pub const fn dpi(&self) -> u32 {
        self.dpi
    }

    #[must_use]
    pub const fn target_size(&self) -> u32 {
        self.target_size
    }

    #[must_use]
    pub const fn resize_mode(&self) -> ResizeMode {
        self.resize_mode
    }

    #[must_use]
    pub const fn scope(&self) -> PdfExportScope {
        self.scope
    }

    #[must_use]
    pub const fn is_multipage_export(&self) -> bool {
        self.page_count > 1 && matches!(self.scope, PdfExportScope::AllPages)
    }

    #[must_use]
    pub const fn save_next_to_source(&self) -> bool {
        self.save_next_to_source
    }

    #[must_use]
    pub const fn use_subfolder(&self) -> bool {
        self.use_subfolder
    }

    #[must_use]
    pub fn is_default(&self) -> bool {
        self.format == self.default_format
            && self.quality == self.default_quality
            && self.size_mode == default_size_mode(self.kind)
            && self.dpi == self.default_dpi
            && self.target_size == self.default_target_size
            && self.resize_mode == self.default_resize_mode
            && self.scope == default_scope(self.page_count)
            && self.save_next_to_source
            && self.use_subfolder == self.default_use_subfolder
    }

    pub const fn set_format(&mut self, format: OutputFormat) {
        self.format = format;
    }

    pub fn set_quality(&mut self, quality: u8) {
        self.quality = quality.clamp(1, 100);
    }

    pub const fn set_size_mode(&mut self, mode: PdfExportSizeMode) {
        self.size_mode = mode;
    }

    pub fn set_dpi(&mut self, dpi: u32) {
        self.dpi = dpi.clamp(MIN_PDF_COMPRESS_DPI, MAX_PDF_COMPRESS_DPI);
    }

    pub fn set_target_size(&mut self, px: u32) {
        self.target_size = px.clamp(MIN_RENDER_DIM, MAX_RENDER_DIM);
    }

    pub const fn set_resize_mode(&mut self, mode: ResizeMode) {
        self.resize_mode = mode;
    }

    pub const fn set_scope(&mut self, scope: PdfExportScope) {
        self.scope = if self.page_count > 1 {
            scope
        } else {
            PdfExportScope::CurrentPage
        };
    }

    pub const fn set_save_next_to_source(&mut self, enabled: bool) {
        self.save_next_to_source = enabled;
    }

    pub const fn set_use_subfolder(&mut self, enabled: bool) {
        self.use_subfolder = enabled;
    }

    pub const fn reset(&mut self) {
        self.format = self.default_format;
        self.quality = self.default_quality;
        self.size_mode = default_size_mode(self.kind);
        self.dpi = self.default_dpi;
        self.target_size = self.default_target_size;
        self.resize_mode = self.default_resize_mode;
        self.scope = default_scope(self.page_count);
        self.save_next_to_source = true;
        self.use_subfolder = self.default_use_subfolder;
    }

    pub fn apply_to_config(&self, cfg: &mut ResizerConfig) {
        cfg.format = output_to_resizer_format(self.format);
        cfg.quality = self.quality.clamp(1, 100);
        cfg.pdf_multipage_folder = self.use_subfolder;
        match self.size_mode {
            PdfExportSizeMode::Dpi => {
                cfg.pdf_export_dpi = self.dpi.clamp(MIN_PDF_COMPRESS_DPI, MAX_PDF_COMPRESS_DPI);
            }
            PdfExportSizeMode::Pixels => {
                cfg.target_width = self.target_size.clamp(MIN_RENDER_DIM, MAX_RENDER_DIM);
                cfg.resize_mode = resize_mode_to_resizer_mode(self.resize_mode);
            }
            PdfExportSizeMode::Original => {}
        }
    }

    pub fn sync_defaults_from_config(&mut self, cfg: &ResizerConfig) {
        self.default_format = resizer_format_to_output(cfg.format);
        self.default_quality = cfg.quality.clamp(1, 100);
        self.default_dpi = cfg
            .pdf_export_dpi
            .clamp(MIN_PDF_COMPRESS_DPI, MAX_PDF_COMPRESS_DPI);
        self.default_target_size = cfg.target_width.clamp(MIN_RENDER_DIM, MAX_RENDER_DIM);
        self.default_resize_mode = resizer_mode_to_resize_mode(cfg.resize_mode);
        self.default_use_subfolder = cfg.pdf_multipage_folder;
    }

    #[must_use]
    pub fn output_dimensions(&self, metric: PdfPageMetric) -> (u32, u32) {
        let page_width_pt = f64::from(metric.width_pt.max(1.0));
        let page_height_pt = f64::from(metric.height_pt.max(1.0));
        let ratio = page_height_pt / page_width_pt;
        let (raw_width, raw_height) = match self.size_mode {
            PdfExportSizeMode::Dpi | PdfExportSizeMode::Original => {
                let scale = f64::from(self.dpi) / f64::from(POINTS_PER_INCH);
                (
                    (page_width_pt * scale).round().max(1.0),
                    (page_height_pt * scale).round().max(1.0),
                )
            }
            PdfExportSizeMode::Pixels => {
                let limit = f64::from(self.target_size.clamp(MIN_RENDER_DIM, MAX_RENDER_DIM));
                match self.resize_mode {
                    ResizeMode::Width => (limit, (limit * ratio).round().max(1.0)),
                    ResizeMode::Height => ((limit / ratio).round().max(1.0), limit),
                    ResizeMode::MaxSide => {
                        if page_width_pt >= page_height_pt {
                            (limit, (limit * ratio).round().max(1.0))
                        } else {
                            ((limit / ratio).round().max(1.0), limit)
                        }
                    }
                }
            }
        };
        let max_dim = f64::from(MAX_RENDER_DIM);
        let cap = (max_dim / raw_width).min(max_dim / raw_height).min(1.0);
        let width_px = ((raw_width * cap).round() as u32).clamp(1, MAX_RENDER_DIM);
        let height_px = ((raw_height * cap).round() as u32).clamp(1, MAX_RENDER_DIM);
        (width_px, height_px)
    }

    #[must_use]
    pub fn tiff_output_dimensions(&self, page_size: (u32, u32)) -> (u32, u32) {
        let (src_w, src_h) = (page_size.0.max(1), page_size.1.max(1));
        if self.size_mode != PdfExportSizeMode::Pixels {
            return (src_w, src_h);
        }
        let limit = self.target_size.clamp(MIN_RENDER_DIM, MAX_RENDER_DIM);
        match self.resize_mode {
            ResizeMode::Width => {
                if src_w <= limit {
                    (src_w, src_h)
                } else {
                    let scaled_h = ((f64::from(src_h) * f64::from(limit)) / f64::from(src_w))
                        .round()
                        .max(1.0) as u32;
                    (limit, scaled_h)
                }
            }
            ResizeMode::Height => {
                if src_h <= limit {
                    (src_w, src_h)
                } else {
                    let scaled_w = ((f64::from(src_w) * f64::from(limit)) / f64::from(src_h))
                        .round()
                        .max(1.0) as u32;
                    (scaled_w, limit)
                }
            }
            ResizeMode::MaxSide => {
                let longest = src_w.max(src_h);
                if longest <= limit {
                    (src_w, src_h)
                } else {
                    let ratio = f64::from(limit) / f64::from(longest);
                    let scaled_w = ((f64::from(src_w) * ratio).round() as u32).clamp(1, src_w);
                    let scaled_h = ((f64::from(src_h) * ratio).round() as u32).clamp(1, src_h);
                    (scaled_w, scaled_h)
                }
            }
        }
    }

    #[must_use]
    pub fn render_width_for_metric(&self, metric: PdfPageMetric) -> u32 {
        match self.size_mode {
            PdfExportSizeMode::Dpi | PdfExportSizeMode::Original => self
                .output_dimensions(metric)
                .0
                .clamp(MIN_RENDER_DIM, MAX_RENDER_DIM),
            PdfExportSizeMode::Pixels => compute_render_width(
                self.target_size,
                self.resize_mode,
                metric.width_pt,
                metric.height_pt,
            )
            .clamp(MIN_RENDER_DIM, MAX_RENDER_DIM),
        }
    }

    #[must_use]
    pub fn build_page_jobs(
        &self,
        pages: &[PdfPageMetric],
        current_page: usize,
    ) -> Vec<PdfExportPageJob> {
        let indices: Vec<usize> = match self.scope {
            PdfExportScope::CurrentPage => {
                if pages.is_empty() {
                    Vec::new()
                } else {
                    vec![current_page.min(pages.len() - 1)]
                }
            }
            PdfExportScope::AllPages => (0..pages.len()).collect(),
        };
        indices
            .into_iter()
            .map(|idx| PdfExportPageJob {
                page_index: idx,
                render_width: self.render_width_for_metric(pages[idx]),
            })
            .collect()
    }

    #[must_use]
    pub fn suggested_single_file_name(&self, source_path: &Path, page_index: usize) -> String {
        let stem = source_path.file_stem().map_or_else(
            || "document".to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        let ext = self.format.extension();
        if self.page_count <= 1 {
            format!("{stem}.{ext}")
        } else {
            format_page_filename(&stem, page_index + 1, self.page_count, ext)
        }
    }
}

struct ExportWorkerShared<'a> {
    rx: &'a Mutex<mpsc::Receiver<Result<PdfRgbaPage, PdfError>>>,
    reserved: &'a Mutex<HashSet<String>>,
    single_written: &'a Mutex<Option<PathBuf>>,
    out_dir: Option<&'a Path>,
    stem: &'a str,
    cfg: &'a PdfExportRunConfig,
    encode_settings: &'a ResizerSettings,
    cancel: &'a AtomicBool,
    failed: &'a AtomicBool,
}

fn resolve_page_output_path(shared: &ExportWorkerShared<'_>, page_index: usize) -> PathBuf {
    match &shared.cfg.target {
        PdfExportTarget::SingleFile(path) => path.clone(),
        PdfExportTarget::Directory { use_subfolder, .. } => {
            let dir = shared.out_dir.unwrap_or_else(|| Path::new(""));
            let ext = shared.cfg.format.extension();
            let page_num = page_index + 1;
            if shared.cfg.expected_pages > 1 && *use_subfolder {
                dir.join(format_page_filename(
                    shared.stem,
                    page_num,
                    shared.cfg.total_doc_pages,
                    ext,
                ))
            } else if shared.cfg.expected_pages == 1 && shared.cfg.total_doc_pages <= 1 {
                reserve_named_output_path(dir, shared.stem, ext, shared.reserved)
            } else {
                let page_stem = format_page_stem(shared.stem, page_num, shared.cfg.total_doc_pages);
                reserve_named_output_path(dir, &page_stem, ext, shared.reserved)
            }
        }
    }
}

fn encode_and_save_page(
    shared: &ExportWorkerShared<'_>,
    page: &PdfRgbaPage,
) -> Result<u64, String> {
    let out_path = resolve_page_output_path(shared, page.page_index);
    let rgb = rgba_bytes_to_rgb_image(page.width as usize, page.height as usize, &page.pixels)?;
    let rendered = DynamicImage::ImageRgb8(rgb);
    let prepared = match shared.cfg.size_mode {
        PdfExportSizeMode::Dpi | PdfExportSizeMode::Original => rendered,
        PdfExportSizeMode::Pixels => resize_to_target(
            rendered,
            shared.encode_settings.target_width,
            shared.encode_settings.resize_mode,
            true,
        ),
    };
    let written = with_file_save_lock(&out_path, || {
        save_image_atomic(
            &prepared,
            &out_path,
            shared.encode_settings,
            shared.cfg.locale,
        )
        .map_err(|err| err.to_string())
    })?;
    if shared.cfg.expected_pages == 1 {
        let mut slot = shared
            .single_written
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *slot = Some(out_path);
    }
    Ok(written)
}

fn run_export_worker(shared: &ExportWorkerShared<'_>, done_tx: &mpsc::Sender<Result<u64, String>>) {
    loop {
        if shared.cancel.load(Ordering::Relaxed) || shared.failed.load(Ordering::Relaxed) {
            break;
        }
        let next_item = shared
            .rx
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .recv();
        let Ok(page_res) = next_item else {
            break;
        };
        if shared.cancel.load(Ordering::Relaxed) || shared.failed.load(Ordering::Relaxed) {
            break;
        }
        let result = match page_res {
            Ok(page) => {
                match panic::catch_unwind(AssertUnwindSafe(|| encode_and_save_page(shared, &page)))
                {
                    Ok(res) => res,
                    Err(payload) => Err(format!(
                        "{}: {}",
                        shared
                            .cfg
                            .locale
                            .pick("Внутренняя ошибка", "Internal error"),
                        panic_message(payload.as_ref())
                    )),
                }
            }
            Err(err) => Err(err.to_string()),
        };
        if result.is_err() {
            shared.failed.store(true, Ordering::Relaxed);
            shared.cancel.store(true, Ordering::Relaxed);
        }
        let _ = done_tx.send(result);
    }
}

fn prepare_export_directory(
    cfg: &PdfExportRunConfig,
    stem: &str,
    reserved: &Mutex<HashSet<String>>,
) -> Result<(Option<PathBuf>, Option<PathBuf>), String> {
    match &cfg.target {
        PdfExportTarget::SingleFile(path) => {
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
            {
                fs::create_dir_all(to_fs_path(parent)).map_err(|err| err.to_string())?;
            }
            Ok((None, None))
        }
        PdfExportTarget::Directory {
            base_dir,
            use_subfolder,
        } => {
            if cfg.expected_pages > 1 && *use_subfolder {
                let anchor = base_dir.join(format!("{stem}.pdf"));
                let created = reserve_output_dir(&anchor, reserved, cfg.locale)?;
                Ok((Some(created.clone()), Some(created)))
            } else {
                fs::create_dir_all(to_fs_path(base_dir)).map_err(|err| err.to_string())?;
                Ok((Some(base_dir.clone()), None))
            }
        }
    }
}

fn cleanup_empty_dir(created_dir: Option<&Path>) {
    if let Some(dir) = created_dir {
        let _ = fs::remove_dir(to_fs_path(dir));
    }
}

pub fn consume_pdf_export_stream<F>(
    rx: mpsc::Receiver<Result<PdfRgbaPage, PdfError>>,
    cfg: &PdfExportRunConfig,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<Option<PdfExportOutcome>, String>
where
    F: FnMut(u8),
{
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    on_progress(2);
    let stem = cfg.source_path.file_stem().map_or_else(
        || "document".to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let reserved = Mutex::new(HashSet::new());
    let (out_dir, created_dir) = prepare_export_directory(cfg, &stem, &reserved)?;
    let encode_settings = ResizerSettings {
        format: cfg.format,
        target_width: cfg.target_size.max(1),
        resize_mode: cfg.resize_mode,
        no_upscale: true,
        quality: cfg.quality.clamp(1, 100),
        ..ResizerSettings::default()
    };
    let rx_mutex = Mutex::new(rx);
    let single_written = Mutex::new(None);
    let failed = AtomicBool::new(false);
    let shared = ExportWorkerShared {
        rx: &rx_mutex,
        reserved: &reserved,
        single_written: &single_written,
        out_dir: out_dir.as_deref(),
        stem: &stem,
        cfg,
        encode_settings: &encode_settings,
        cancel,
        failed: &failed,
    };
    let workers = std::thread::available_parallelism()
        .map_or(2, usize::from)
        .clamp(1, 6)
        .min(cfg.expected_pages.max(1));
    let (done_tx, done_rx) = mpsc::channel();
    let mut pages_exported = 0usize;
    let mut output_bytes = 0u64;
    let mut first_error: Option<String> = None;

    std::thread::scope(|scope| {
        for _ in 0..workers {
            let tx_clone = done_tx.clone();
            let shared_ref = &shared;
            scope.spawn(move || run_export_worker(shared_ref, &tx_clone));
        }
        drop(done_tx);
        for res in done_rx {
            match res {
                Ok(bytes) => {
                    pages_exported += 1;
                    output_bytes = output_bytes.saturating_add(bytes);
                    let pct = ((pages_exported * 96) / cfg.expected_pages.max(1)) as u8 + 2;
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

    if let Some(err) = first_error {
        cleanup_empty_dir(created_dir.as_deref());
        return Err(err);
    }
    if cancel.load(Ordering::Relaxed) {
        cleanup_empty_dir(created_dir.as_deref());
        return Ok(None);
    }
    if pages_exported == 0 {
        cleanup_empty_dir(created_dir.as_deref());
        return Err(cfg
            .locale
            .pick(
                "Не удалось экспортировать страницы PDF",
                "Failed to export PDF pages",
            )
            .to_string());
    }

    on_progress(100);
    let output_location = match &cfg.target {
        PdfExportTarget::SingleFile(path) => path.clone(),
        PdfExportTarget::Directory { .. } => single_written
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner)
            .or(out_dir)
            .unwrap_or_default(),
    };
    Ok(Some(PdfExportOutcome {
        output_location,
        pages_exported,
        output_bytes,
    }))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::mpsc;

    use kadrj_pdf::{PdfError, PdfPageMetric, PdfRgbaPage};
    use kadrj_platform::{ResizerConfig, ResizerFormat, ResizerResizeMode};
    use kadrj_resizer::{MessageLocale, OutputFormat, ResizeMode};

    use super::{
        DocExportKind, PdfExportRunConfig, PdfExportScope, PdfExportSession, PdfExportSizeMode,
        PdfExportTarget, consume_pdf_export_stream,
    };

    static EXPORT_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = EXPORT_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kadrj_pdf_export_test_{label}_{}_{seq}",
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

    fn sample_rgba_page(page_index: usize, width: u32, height: u32) -> PdfRgbaPage {
        let pixels = [200u8, 80, 40, 255].repeat((width * height) as usize);
        PdfRgbaPage {
            page_index,
            width,
            height,
            pixels: pixels.into(),
        }
    }

    #[test]
    fn pdf_export_session_computes_dimensions_jobs_and_config_sync() {
        let mut cfg = ResizerConfig {
            format: ResizerFormat::Webp,
            target_width: 1200,
            resize_mode: ResizerResizeMode::Height,
            quality: 84,
            pdf_multipage_folder: true,
            ..ResizerConfig::default()
        };
        let mut session = PdfExportSession::new(3, &cfg);
        assert!(session.is_default());
        assert_eq!(session.scope(), PdfExportScope::AllPages);
        assert!(session.is_multipage_export());
        assert!(session.save_next_to_source());
        assert_eq!(session.format(), OutputFormat::Webp);

        let a4 = PdfPageMetric::sanitized(0, 595.28, 841.89);
        let (dpi_width, dpi_height) = session.output_dimensions(a4);
        assert!((1650..=1658).contains(&dpi_width));
        assert!((2335..=2343).contains(&dpi_height));

        session.set_size_mode(PdfExportSizeMode::Pixels);
        let (px_width, px_height) = session.output_dimensions(a4);
        assert_eq!(px_height, 1200);
        assert!((846..=852).contains(&px_width));

        session.set_scope(PdfExportScope::CurrentPage);
        let pages = vec![a4, a4, a4];
        let jobs = session.build_page_jobs(&pages, 1);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].page_index, 1);
        assert_eq!(
            session.suggested_single_file_name(Path::new("report.pdf"), 1),
            "report_002.webp"
        );

        session.set_format(OutputFormat::Png);
        assert!(!session.supports_quality());
        session.set_target_size(1600);
        session.set_use_subfolder(false);
        session.apply_to_config(&mut cfg);
        assert_eq!(cfg.format, ResizerFormat::Png);
        assert_eq!(cfg.target_width, 1600);
        assert!(!cfg.pdf_multipage_folder);
        session.sync_defaults_from_config(&cfg);
        session.reset();
        assert!(session.is_default());
        session.set_dpi(300);
        assert!(!session.is_default());
        session.apply_to_config(&mut cfg);
        assert_eq!(cfg.pdf_export_dpi, 300);
        session.sync_defaults_from_config(&cfg);
        assert!(session.is_default());

        let mut tiff_session = PdfExportSession::new_for_kind(DocExportKind::Tiff, 4, &cfg);
        assert_eq!(tiff_session.kind(), DocExportKind::Tiff);
        assert_eq!(tiff_session.size_mode(), PdfExportSizeMode::Original);
        assert!(tiff_session.save_next_to_source());
        assert_eq!(
            tiff_session.tiff_output_dimensions((1600, 2400)),
            (1600, 2400)
        );
        tiff_session.set_size_mode(PdfExportSizeMode::Pixels);
        assert_eq!(
            tiff_session.tiff_output_dimensions((1600, 2400)),
            (1067, 1600)
        );
        assert_eq!(tiff_session.tiff_output_dimensions((600, 400)), (600, 400));
        assert!(!tiff_session.is_default());
    }

    #[test]
    fn consume_pdf_export_stream_writes_single_file_subfolder_and_cancel() {
        let dir = TempDir::new("stream");
        let source_pdf = dir.path.join("lesson.pdf");

        let single_out = dir.path.join("page1.png");
        let (single_tx, single_rx) = mpsc::sync_channel::<Result<PdfRgbaPage, PdfError>>(2);
        single_tx.send(Ok(sample_rgba_page(0, 64, 48))).unwrap();
        drop(single_tx);
        let single_cfg = PdfExportRunConfig {
            source_path: source_pdf.clone(),
            total_doc_pages: 2,
            expected_pages: 1,
            format: OutputFormat::Png,
            quality: 90,
            size_mode: PdfExportSizeMode::Dpi,
            target_size: 1024,
            resize_mode: ResizeMode::Width,
            target: PdfExportTarget::SingleFile(single_out.clone()),
            locale: MessageLocale::En,
        };
        let cancel = AtomicBool::new(false);
        let mut steps = Vec::new();
        let single_res =
            consume_pdf_export_stream(single_rx, &single_cfg, &cancel, |pct| steps.push(pct))
                .unwrap()
                .expect("single export should succeed");
        assert_eq!(single_res.pages_exported, 1);
        assert_eq!(single_res.output_location, single_out);
        assert!(single_out.is_file());
        assert_eq!(steps.last().copied(), Some(100));
        assert!(steps.windows(2).all(|win| win[0] <= win[1]));

        let (multi_tx, multi_rx) = mpsc::sync_channel::<Result<PdfRgbaPage, PdfError>>(4);
        multi_tx.send(Ok(sample_rgba_page(0, 80, 60))).unwrap();
        multi_tx.send(Ok(sample_rgba_page(1, 80, 60))).unwrap();
        drop(multi_tx);
        let multi_cfg = PdfExportRunConfig {
            source_path: source_pdf,
            total_doc_pages: 2,
            expected_pages: 2,
            format: OutputFormat::Jpg,
            quality: 85,
            size_mode: PdfExportSizeMode::Pixels,
            target_size: 40,
            resize_mode: ResizeMode::Width,
            target: PdfExportTarget::Directory {
                base_dir: dir.path.clone(),
                use_subfolder: true,
            },
            locale: MessageLocale::En,
        };
        let multi_res = consume_pdf_export_stream(multi_rx, &multi_cfg, &cancel, |_| {})
            .unwrap()
            .expect("multi export should succeed");
        assert_eq!(multi_res.pages_exported, 2);
        assert_eq!(multi_res.output_location, dir.path.join("lesson"));
        assert!(dir.path.join("lesson").join("lesson_001.jpg").is_file());
        assert!(dir.path.join("lesson").join("lesson_002.jpg").is_file());

        let (_unused_tx, cancel_rx) = mpsc::sync_channel::<Result<PdfRgbaPage, PdfError>>(1);
        let aborted = AtomicBool::new(true);
        let cancel_res =
            consume_pdf_export_stream(cancel_rx, &multi_cfg, &aborted, |_| {}).unwrap();
        assert!(cancel_res.is_none());

        let (err_tx, err_rx) = mpsc::sync_channel::<Result<PdfRgbaPage, PdfError>>(2);
        err_tx
            .send(Err(PdfError::InvalidDocument("broken page".to_string())))
            .unwrap();
        drop(err_tx);
        let err_cancel = AtomicBool::new(false);
        let err_res = consume_pdf_export_stream(err_rx, &multi_cfg, &err_cancel, |_| {});
        assert!(err_res.is_err());
        assert!(err_cancel.load(Ordering::Relaxed));
    }
}
