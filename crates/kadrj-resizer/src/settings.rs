//! Pure serializable settings and batch types for `kadrj-resizer` (no OS paths or UI coupling).

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutputFormat {
    #[default]
    Jpg,
    Png,
    Webp,
    Avif,
}

impl OutputFormat {
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Jpg => "jpg",
            Self::Png => "png",
            Self::Webp => "webp",
            Self::Avif => "avif",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResizeMode {
    #[default]
    Width,
    Height,
    MaxSide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchMode {
    #[default]
    Convert,
    PdfCompress,
    ImagesToPdf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageLocale {
    Ru,
    #[default]
    En,
}

impl MessageLocale {
    #[must_use]
    pub const fn pick(self, ru: &'static str, en: &'static str) -> &'static str {
        match self {
            Self::Ru => ru,
            Self::En => en,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResizerSettings {
    pub format: OutputFormat,
    pub target_width: u32,
    pub resize_mode: ResizeMode,
    pub no_upscale: bool,
    pub quality: u8,
    pub delete_originals: bool,
    pub pdf_multipage_folder: bool,
    pub delete_pdf_originals: bool,
    pub pdf_compress_dpi: u32,
    pub pdf_compress_quality: u8,
    pub pdf_compress_replace: bool,
    pub enable_images_to_pdf: bool,
    pub images_to_pdf_use_originals: bool,
}

impl Default for ResizerSettings {
    fn default() -> Self {
        Self {
            format: OutputFormat::Jpg,
            target_width: 1024,
            resize_mode: ResizeMode::Width,
            no_upscale: true,
            quality: 90,
            delete_originals: true,
            pdf_multipage_folder: true,
            delete_pdf_originals: false,
            pdf_compress_dpi: 144,
            pdf_compress_quality: 75,
            pdf_compress_replace: false,
            enable_images_to_pdf: true,
            images_to_pdf_use_originals: false,
        }
    }
}

impl ResizerSettings {
    #[must_use]
    pub fn normalized(mut self) -> Self {
        self.target_width = self.target_width.max(1);
        self.quality = self.quality.clamp(1, 100);
        self.pdf_compress_dpi = self.pdf_compress_dpi.clamp(36, 600);
        self.pdf_compress_quality = self.pdf_compress_quality.clamp(1, 100);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BatchOptions {
    pub settings: ResizerSettings,
    pub locale: MessageLocale,
    pub fallback_log_dir: Option<PathBuf>,
}

impl BatchOptions {
    #[must_use]
    pub fn new(settings: ResizerSettings, locale: MessageLocale) -> Self {
        Self {
            settings: settings.normalized(),
            locale,
            fallback_log_dir: None,
        }
    }

    #[must_use]
    pub fn with_fallback_log_dir(mut self, dir: PathBuf) -> Self {
        self.fallback_log_dir = Some(dir);
        self
    }
}

#[derive(Debug, Clone)]
pub struct BatchSummary {
    pub total: usize,
    pub succeeded: usize,
    pub skipped: usize,
    pub failed: usize,
    pub warnings: usize,
    pub bytes_before: u64,
    pub bytes_after: u64,
    pub elapsed: Duration,
    pub errors: Vec<String>,
    pub log_path: Option<PathBuf>,
}

#[cfg(test)]
mod tests {
    use super::{OutputFormat, ResizeMode, ResizerSettings};

    #[test]
    fn output_format_extensions_match() {
        assert_eq!(OutputFormat::Jpg.extension(), "jpg");
        assert_eq!(OutputFormat::Png.extension(), "png");
        assert_eq!(OutputFormat::Webp.extension(), "webp");
        assert_eq!(OutputFormat::Avif.extension(), "avif");
    }

    #[test]
    fn partial_json_uses_serde_defaults() {
        let cfg: ResizerSettings = serde_json::from_str(r#"{"format": "webp"}"#).unwrap();
        assert_eq!(cfg.format, OutputFormat::Webp);
        assert_eq!(cfg.target_width, 1024);
        assert_eq!(cfg.resize_mode, ResizeMode::Width);
        assert_eq!(cfg.quality, 90);
        assert!(cfg.no_upscale);
        assert!(cfg.delete_originals);
        assert!(cfg.pdf_multipage_folder);
        assert!(!cfg.delete_pdf_originals);
        assert_eq!(cfg.pdf_compress_dpi, 144);
        assert_eq!(cfg.pdf_compress_quality, 75);
        assert!(!cfg.pdf_compress_replace);
        assert!(cfg.enable_images_to_pdf);
        assert!(!cfg.images_to_pdf_use_originals);
    }

    #[test]
    fn normalized_clamps_image_and_pdf_bounds() {
        let low: ResizerSettings = serde_json::from_str(
            r#"{"target_width": 0, "quality": 0, "pdf_compress_dpi": 0, "pdf_compress_quality": 0}"#,
        )
        .unwrap();
        let low = low.normalized();
        assert_eq!(low.target_width, 1);
        assert_eq!(low.quality, 1);
        assert_eq!(low.pdf_compress_dpi, 36);
        assert_eq!(low.pdf_compress_quality, 1);

        let high: ResizerSettings = serde_json::from_str(
            r#"{"quality": 250, "pdf_compress_dpi": 2400, "pdf_compress_quality": 250, "pdf_compress_replace": true}"#,
        )
        .unwrap();
        let high = high.normalized();
        assert_eq!(high.quality, 100);
        assert_eq!(high.pdf_compress_dpi, 600);
        assert_eq!(high.pdf_compress_quality, 100);
        assert!(high.pdf_compress_replace);
    }

    #[test]
    fn resize_mode_roundtrips_max_side() {
        let cfg = ResizerSettings {
            resize_mode: ResizeMode::MaxSide,
            ..ResizerSettings::default()
        };
        let json = serde_json::to_string(&cfg).unwrap();
        let loaded: ResizerSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded.resize_mode, ResizeMode::MaxSide);

        let by_height = ResizerSettings {
            resize_mode: ResizeMode::Height,
            ..ResizerSettings::default()
        };
        let height_json = serde_json::to_string(&by_height).unwrap();
        let height_loaded: ResizerSettings = serde_json::from_str(&height_json).unwrap();
        assert_eq!(height_loaded.resize_mode, ResizeMode::Height);
    }

    #[test]
    fn images_to_pdf_options_roundtrip() {
        let cfg = ResizerSettings {
            enable_images_to_pdf: false,
            images_to_pdf_use_originals: true,
            ..ResizerSettings::default()
        };
        let json = serde_json::to_string(&cfg).unwrap();
        let loaded: ResizerSettings = serde_json::from_str(&json).unwrap();
        assert!(!loaded.enable_images_to_pdf);
        assert!(loaded.images_to_pdf_use_originals);
    }
}
