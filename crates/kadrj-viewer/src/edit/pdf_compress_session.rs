//! Headless PDF compression session and streaming multi-page `TIFF -> compressed PDF` export.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use kadrj_platform::ResizerConfig;
use kadrj_resizer::fs_ops::reserve_named_output_path;
use kadrj_resizer::{
    MessageLocale, PdfCompressOptions, TiffToPdfRequest, export_tiff_to_pdf_with_progress,
    format_compressed_stem,
};

use crate::decode::LazyTiffDocument;

use super::with_file_save_lock;

pub const MIN_PDF_COMPRESS_DPI: u32 = 36;
pub const MAX_PDF_COMPRESS_DPI: u32 = 600;
pub const PDF_DPI_PRESETS: &[u32] = &[96, 144, 200, 300];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfQualityProfile {
    Default,
    Screen,
    Print,
    HighQuality,
}

impl PdfQualityProfile {
    pub const ALL: &'static [Self] = &[Self::Default, Self::Screen, Self::Print, Self::HighQuality];

    #[must_use]
    pub const fn fixed_params(self) -> Option<(u32, u8)> {
        match self {
            Self::Default => None,
            Self::Screen => Some((150, 75)),
            Self::Print => Some((200, 82)),
            Self::HighQuality => Some((300, 88)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PdfSaveMode {
    #[default]
    SaveAs,
    SaveNextTo,
    ReplaceOriginal,
}

fn match_profile(
    dpi: u32,
    quality: u8,
    default_dpi: u32,
    default_quality: u8,
) -> Option<PdfQualityProfile> {
    if dpi == default_dpi && quality == default_quality {
        return Some(PdfQualityProfile::Default);
    }
    PdfQualityProfile::ALL
        .iter()
        .copied()
        .find(|profile| profile.fixed_params() == Some((dpi, quality)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PdfCompressSourceInfo {
    pub original_bytes: Option<u64>,
    pub page_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfCompressSession {
    source: PdfCompressSourceInfo,
    default_dpi: u32,
    default_quality: u8,
    dpi: u32,
    quality: u8,
    save_mode: PdfSaveMode,
}

impl PdfCompressSession {
    #[must_use]
    pub fn new(source: PdfCompressSourceInfo, config: &ResizerConfig) -> Self {
        let dpi = config
            .pdf_compress_dpi
            .clamp(MIN_PDF_COMPRESS_DPI, MAX_PDF_COMPRESS_DPI);
        let quality = config.pdf_compress_quality.clamp(1, 100);
        Self {
            source,
            default_dpi: dpi,
            default_quality: quality,
            dpi,
            quality,
            save_mode: PdfSaveMode::SaveAs,
        }
    }

    #[must_use]
    pub const fn original_bytes(&self) -> Option<u64> {
        self.source.original_bytes
    }

    #[must_use]
    pub const fn page_count(&self) -> usize {
        self.source.page_count
    }

    #[must_use]
    pub const fn dpi(&self) -> u32 {
        self.dpi
    }

    #[must_use]
    pub const fn quality(&self) -> u8 {
        self.quality
    }

    #[must_use]
    pub const fn default_params(&self) -> (u32, u8) {
        (self.default_dpi, self.default_quality)
    }

    #[must_use]
    pub fn active_profile(&self) -> Option<PdfQualityProfile> {
        match_profile(
            self.dpi,
            self.quality,
            self.default_dpi,
            self.default_quality,
        )
    }

    #[must_use]
    pub const fn save_mode(&self) -> PdfSaveMode {
        self.save_mode
    }

    #[must_use]
    pub const fn replace_original(&self) -> bool {
        matches!(self.save_mode, PdfSaveMode::ReplaceOriginal)
    }

    #[must_use]
    pub const fn options(&self) -> PdfCompressOptions {
        PdfCompressOptions {
            dpi: self.dpi,
            quality: self.quality,
        }
    }

    #[must_use]
    pub const fn cache_key(&self) -> (u32, u8) {
        (self.dpi, self.quality)
    }

    #[must_use]
    pub const fn is_default(&self) -> bool {
        self.dpi == self.default_dpi
            && self.quality == self.default_quality
            && matches!(self.save_mode, PdfSaveMode::SaveAs)
    }

    pub const fn apply_profile(&mut self, profile: PdfQualityProfile) -> bool {
        let (next_dpi, next_quality) = match profile.fixed_params() {
            Some(pair) => pair,
            None => (self.default_dpi, self.default_quality),
        };
        let changed = self.dpi != next_dpi || self.quality != next_quality;
        self.dpi = next_dpi;
        self.quality = next_quality;
        changed
    }

    pub fn set_dpi(&mut self, dpi: u32) -> bool {
        let clamped = dpi.clamp(MIN_PDF_COMPRESS_DPI, MAX_PDF_COMPRESS_DPI);
        if self.dpi == clamped {
            return false;
        }
        self.dpi = clamped;
        true
    }

    pub fn set_quality(&mut self, quality: u8) -> bool {
        let clamped = quality.clamp(1, 100);
        if self.quality == clamped {
            return false;
        }
        self.quality = clamped;
        true
    }

    pub const fn set_save_mode(&mut self, mode: PdfSaveMode) -> bool {
        if matches!(
            (self.save_mode, mode),
            (PdfSaveMode::SaveAs, PdfSaveMode::SaveAs)
                | (PdfSaveMode::SaveNextTo, PdfSaveMode::SaveNextTo)
                | (PdfSaveMode::ReplaceOriginal, PdfSaveMode::ReplaceOriginal)
        ) {
            return false;
        }
        self.save_mode = mode;
        true
    }

    pub const fn set_replace_original(&mut self, replace: bool) -> bool {
        let mode = if replace {
            PdfSaveMode::ReplaceOriginal
        } else {
            PdfSaveMode::SaveNextTo
        };
        self.set_save_mode(mode)
    }

    pub const fn reset(&mut self) -> bool {
        if self.is_default() {
            return false;
        }
        self.dpi = self.default_dpi;
        self.quality = self.default_quality;
        self.save_mode = PdfSaveMode::SaveAs;
        true
    }

    pub fn apply_to_config(&self, cfg: &mut ResizerConfig) {
        cfg.pdf_compress_dpi = self.dpi.clamp(MIN_PDF_COMPRESS_DPI, MAX_PDF_COMPRESS_DPI);
        cfg.pdf_compress_quality = self.quality.clamp(1, 100);
    }

    pub fn sync_defaults_from_config(&mut self, cfg: &ResizerConfig) {
        self.default_dpi = cfg
            .pdf_compress_dpi
            .clamp(MIN_PDF_COMPRESS_DPI, MAX_PDF_COMPRESS_DPI);
        self.default_quality = cfg.pdf_compress_quality.clamp(1, 100);
    }

    #[must_use]
    pub fn suggested_save_as_name(&self, source_path: &Path) -> String {
        let stem = source_path.file_stem().map_or_else(
            || "document".to_string(),
            |s| s.to_string_lossy().into_owned(),
        );
        format!(
            "{}.pdf",
            format_compressed_stem(&stem, self.dpi, self.quality)
        )
    }

    #[must_use]
    pub fn resolve_output_path(&self, source_path: &Path) -> PathBuf {
        if self.replace_original() {
            return source_path.to_path_buf();
        }
        let parent = source_path.parent().unwrap_or_else(|| Path::new(""));
        let stem = source_path.file_stem().map_or_else(
            || "document".to_string(),
            |s| s.to_string_lossy().into_owned(),
        );
        let out_stem = format_compressed_stem(&stem, self.dpi, self.quality);
        let reserved = Mutex::new(HashSet::new());
        reserve_named_output_path(parent, &out_stem, "pdf", &reserved)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TiffPdfExportPreset {
    #[default]
    Default,
    Dpi200,
    Dpi300,
    Custom,
}

impl TiffPdfExportPreset {
    pub const ALL: &'static [Self] = &[Self::Default, Self::Dpi200, Self::Dpi300, Self::Custom];
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TiffPdfExportSession {
    page_count: usize,
    default_dpi: u32,
    default_quality: u8,
    preset: TiffPdfExportPreset,
    custom_dpi: u32,
    custom_quality: u8,
    save_next_to_source: bool,
}

impl TiffPdfExportSession {
    #[must_use]
    pub fn new(page_count: usize, config: &ResizerConfig) -> Self {
        let default_dpi = config
            .pdf_compress_dpi
            .clamp(MIN_PDF_COMPRESS_DPI, MAX_PDF_COMPRESS_DPI);
        let default_quality = config.pdf_compress_quality.clamp(1, 100);
        Self {
            page_count: page_count.max(1),
            default_dpi,
            default_quality,
            preset: TiffPdfExportPreset::Default,
            custom_dpi: default_dpi,
            custom_quality: default_quality,
            save_next_to_source: false,
        }
    }

    #[must_use]
    pub const fn page_count(&self) -> usize {
        self.page_count
    }

    #[must_use]
    pub const fn preset(&self) -> TiffPdfExportPreset {
        self.preset
    }

    #[must_use]
    pub const fn default_params(&self) -> (u32, u8) {
        (self.default_dpi, self.default_quality)
    }

    #[must_use]
    pub fn active_profile(&self) -> Option<PdfQualityProfile> {
        match_profile(
            self.effective_dpi(),
            self.effective_quality(),
            self.default_dpi,
            self.default_quality,
        )
    }

    #[must_use]
    pub const fn effective_dpi(&self) -> u32 {
        match self.preset {
            TiffPdfExportPreset::Default => self.default_dpi,
            TiffPdfExportPreset::Dpi200 => 200,
            TiffPdfExportPreset::Dpi300 => 300,
            TiffPdfExportPreset::Custom => self.custom_dpi,
        }
    }

    #[must_use]
    pub const fn effective_quality(&self) -> u8 {
        match self.preset {
            TiffPdfExportPreset::Custom => self.custom_quality,
            TiffPdfExportPreset::Default
            | TiffPdfExportPreset::Dpi200
            | TiffPdfExportPreset::Dpi300 => self.default_quality,
        }
    }

    #[must_use]
    pub const fn save_next_to_source(&self) -> bool {
        self.save_next_to_source
    }

    #[must_use]
    pub const fn is_default(&self) -> bool {
        self.effective_dpi() == self.default_dpi
            && self.effective_quality() == self.default_quality
            && !self.save_next_to_source
    }

    pub const fn apply_profile(&mut self, profile: PdfQualityProfile) -> bool {
        let (next_dpi, next_quality) = match profile.fixed_params() {
            Some(pair) => pair,
            None => (self.default_dpi, self.default_quality),
        };
        let changed = self.effective_dpi() != next_dpi || self.effective_quality() != next_quality;
        self.custom_dpi = next_dpi;
        self.custom_quality = next_quality;
        self.preset = if matches!(profile, PdfQualityProfile::Default) {
            TiffPdfExportPreset::Default
        } else {
            TiffPdfExportPreset::Custom
        };
        changed
    }

    pub const fn set_preset(&mut self, preset: TiffPdfExportPreset) {
        self.preset = preset;
        match preset {
            TiffPdfExportPreset::Default => {
                self.custom_dpi = self.default_dpi;
                self.custom_quality = self.default_quality;
            }
            TiffPdfExportPreset::Dpi200 => {
                self.custom_dpi = 200;
                self.custom_quality = self.default_quality;
            }
            TiffPdfExportPreset::Dpi300 => {
                self.custom_dpi = 300;
                self.custom_quality = self.default_quality;
            }
            TiffPdfExportPreset::Custom => {}
        }
    }

    pub fn set_custom_dpi(&mut self, dpi: u32) {
        self.custom_dpi = dpi.clamp(MIN_PDF_COMPRESS_DPI, MAX_PDF_COMPRESS_DPI);
        self.preset = TiffPdfExportPreset::Custom;
    }

    pub fn set_custom_quality(&mut self, quality: u8) {
        self.custom_quality = quality.clamp(1, 100);
        self.preset = TiffPdfExportPreset::Custom;
    }

    pub const fn set_save_next_to_source(&mut self, enabled: bool) -> bool {
        if self.save_next_to_source == enabled {
            return false;
        }
        self.save_next_to_source = enabled;
        true
    }

    pub fn apply_to_config(&self, cfg: &mut ResizerConfig) {
        cfg.pdf_compress_dpi = self
            .effective_dpi()
            .clamp(MIN_PDF_COMPRESS_DPI, MAX_PDF_COMPRESS_DPI);
        cfg.pdf_compress_quality = self.effective_quality().clamp(1, 100);
    }

    pub fn sync_defaults_from_config(&mut self, cfg: &ResizerConfig) {
        self.default_dpi = cfg
            .pdf_compress_dpi
            .clamp(MIN_PDF_COMPRESS_DPI, MAX_PDF_COMPRESS_DPI);
        self.default_quality = cfg.pdf_compress_quality.clamp(1, 100);
    }

    #[must_use]
    pub fn suggested_save_as_name(source_path: &Path) -> String {
        let stem = source_path.file_stem().map_or_else(
            || "document".to_string(),
            |s| s.to_string_lossy().into_owned(),
        );
        format!("{stem}.pdf")
    }

    pub const fn reset(&mut self) {
        self.set_preset(TiffPdfExportPreset::Default);
        self.save_next_to_source = false;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TiffPdfExportOutcome {
    pub output_path: PathBuf,
    pub pages_exported: usize,
    pub original_bytes: u64,
    pub output_bytes: u64,
}

pub fn export_tiff_to_compressed_pdf(
    doc: &LazyTiffDocument,
    target_path: Option<&Path>,
    dpi: u32,
    quality: u8,
    locale: MessageLocale,
) -> Result<TiffPdfExportOutcome, String> {
    let lock_path = target_path.unwrap_or_else(|| doc.path());
    let req = TiffToPdfRequest {
        source_path: doc.path(),
        target_path,
        dpi,
        quality,
        locale,
    };
    let never_cancel = AtomicBool::new(false);
    let outcome = with_file_save_lock(lock_path, || {
        export_tiff_to_pdf_with_progress(&req, &never_cancel, |_| {})
    })?
    .ok_or_else(|| {
        locale
            .pick("Операция отменена", "Operation cancelled")
            .to_string()
    })?;

    Ok(TiffPdfExportOutcome {
        output_path: outcome.output_path,
        pages_exported: outcome.pages_exported,
        original_bytes: outcome.original_bytes,
        output_bytes: outcome.output_bytes,
    })
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use kadrj_platform::ResizerConfig;
    use kadrj_resizer::MessageLocale;
    use tiff::encoder::TiffEncoder;
    use tiff::encoder::colortype::RGB8;

    use crate::decode::LazyTiffDocument;

    use super::{
        MAX_PDF_COMPRESS_DPI, MIN_PDF_COMPRESS_DPI, PdfCompressSession, PdfCompressSourceInfo,
        PdfQualityProfile, PdfSaveMode, TiffPdfExportPreset, TiffPdfExportSession,
        export_tiff_to_compressed_pdf,
    };

    static SESSION_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = SESSION_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kadrj_pdf_sess_test_{label}_{}_{seq}",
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
    fn pdf_compress_session_clamps_tracks_defaults_and_resolves_output_path() {
        let mut cfg = ResizerConfig {
            pdf_compress_dpi: 144,
            pdf_compress_quality: 75,
            pdf_compress_replace: false,
            ..ResizerConfig::default()
        };
        let src = PdfCompressSourceInfo {
            original_bytes: Some(500_000),
            page_count: 12,
        };
        let mut session = PdfCompressSession::new(src, &cfg);
        assert!(session.is_default());
        assert_eq!(session.cache_key(), (144, 75));
        assert_eq!(session.page_count(), 12);
        assert_eq!(session.save_mode(), PdfSaveMode::SaveAs);
        assert_eq!(session.active_profile(), Some(PdfQualityProfile::Default));

        assert!(session.apply_profile(PdfQualityProfile::Print));
        assert_eq!(session.cache_key(), (200, 82));
        assert_eq!(session.active_profile(), Some(PdfQualityProfile::Print));

        assert!(session.set_dpi(10));
        assert_eq!(session.dpi(), MIN_PDF_COMPRESS_DPI);
        assert!(session.set_dpi(999));
        assert_eq!(session.dpi(), MAX_PDF_COMPRESS_DPI);
        assert!(session.set_quality(60));
        assert_eq!(session.active_profile(), None);
        assert!(!session.is_default());

        session.apply_to_config(&mut cfg);
        assert_eq!(cfg.pdf_compress_dpi, MAX_PDF_COMPRESS_DPI);
        assert_eq!(cfg.pdf_compress_quality, 60);
        session.sync_defaults_from_config(&cfg);
        assert!(session.is_default());

        let dir = TempDir::new("resolve");
        let input = dir.path.join("report.pdf");
        assert_eq!(
            session.resolve_output_path(&input),
            dir.path.join("report_600_60.pdf")
        );
        assert_eq!(session.suggested_save_as_name(&input), "report_600_60.pdf");
        assert!(session.set_save_mode(PdfSaveMode::ReplaceOriginal));
        assert_eq!(session.resolve_output_path(&input), input);
        assert!(!cfg.pdf_compress_replace);
    }

    #[test]
    fn tiff_pdf_export_session_presets_and_multipage_export_work() {
        let cfg = ResizerConfig {
            pdf_compress_dpi: 144,
            pdf_compress_quality: 78,
            ..ResizerConfig::default()
        };
        let mut session = TiffPdfExportSession::new(3, &cfg);
        assert_eq!(session.effective_dpi(), 144);
        assert_eq!(session.effective_quality(), 78);
        assert!(session.is_default());
        assert!(!session.save_next_to_source());
        assert!(session.apply_profile(PdfQualityProfile::HighQuality));
        assert_eq!(
            (session.effective_dpi(), session.effective_quality()),
            (300, 88)
        );
        assert_eq!(
            session.active_profile(),
            Some(PdfQualityProfile::HighQuality)
        );
        assert!(session.set_save_next_to_source(true));

        session.set_preset(TiffPdfExportPreset::Dpi200);
        assert_eq!(session.effective_dpi(), 200);
        assert_eq!(session.effective_quality(), 78);

        session.set_preset(TiffPdfExportPreset::Dpi300);
        assert_eq!(session.effective_dpi(), 300);

        session.set_custom_dpi(180);
        session.set_custom_quality(65);
        assert_eq!(session.preset(), TiffPdfExportPreset::Custom);
        assert_eq!(
            (session.effective_dpi(), session.effective_quality()),
            (180, 65)
        );

        let dir = TempDir::new("tiff_export");
        let tiff_path = dir.path.join("scans.tif");
        {
            let mut file = File::create(&tiff_path).unwrap();
            let mut enc = TiffEncoder::new(&mut file).unwrap();
            enc.write_image::<RGB8>(64, 96, &[200, 40, 40].repeat(64 * 96))
                .unwrap();
            enc.write_image::<RGB8>(96, 64, &[40, 200, 40].repeat(96 * 64))
                .unwrap();
        }
        let doc = LazyTiffDocument::open(&tiff_path).unwrap();
        let out = export_tiff_to_compressed_pdf(&doc, None, 200, 75, MessageLocale::En).unwrap();
        assert_eq!(out.pages_exported, 2);
        assert_eq!(out.output_path, dir.path.join("scans.pdf"));
        assert!(out.output_bytes > 0);
        let bytes = fs::read(&out.output_path).unwrap();
        assert!(bytes.starts_with(b"%PDF-"));
    }
}
