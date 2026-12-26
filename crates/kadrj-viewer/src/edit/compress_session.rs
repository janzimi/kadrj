//! Headless unified resize & live compression session: config conversion, exact `W × H`
//! resizing (`px`/`mm`/`%`), Explorer preset syncing, quick-badge formatting, and size deltas.

use std::cmp::Ordering;

use kadrj_platform::{ResizerConfig, ResizerFormat, ResizerResizeMode};
use kadrj_resizer::{MessageLocale, OutputFormat, ResizeMode, ResizerSettings};

use super::{ResizePreset, ResizePresetAxis, ResizeSession, ResizeUnits};

pub const MAX_COMPRESS_SIDE: u32 = 16_384;

#[must_use]
pub const fn resizer_format_to_output(format: ResizerFormat) -> OutputFormat {
    match format {
        ResizerFormat::Jpg => OutputFormat::Jpg,
        ResizerFormat::Png => OutputFormat::Png,
        ResizerFormat::Webp => OutputFormat::Webp,
        ResizerFormat::Avif => OutputFormat::Avif,
    }
}

#[must_use]
pub const fn output_to_resizer_format(format: OutputFormat) -> ResizerFormat {
    match format {
        OutputFormat::Jpg => ResizerFormat::Jpg,
        OutputFormat::Png => ResizerFormat::Png,
        OutputFormat::Webp => ResizerFormat::Webp,
        OutputFormat::Avif => ResizerFormat::Avif,
    }
}

#[must_use]
pub const fn resizer_mode_to_resize_mode(mode: ResizerResizeMode) -> ResizeMode {
    match mode {
        ResizerResizeMode::Width => ResizeMode::Width,
        ResizerResizeMode::Height => ResizeMode::Height,
    }
}

#[must_use]
pub const fn resize_mode_to_resizer_mode(mode: ResizeMode) -> ResizerResizeMode {
    match mode {
        ResizeMode::Width => ResizerResizeMode::Width,
        ResizeMode::Height | ResizeMode::MaxSide => ResizerResizeMode::Height,
    }
}

const fn preset_axis_from_resize_mode(mode: ResizeMode) -> ResizePresetAxis {
    match mode {
        ResizeMode::Width => ResizePresetAxis::Width,
        ResizeMode::Height | ResizeMode::MaxSide => ResizePresetAxis::Height,
    }
}

#[must_use]
pub const fn output_format_label(format: OutputFormat) -> &'static str {
    match format {
        OutputFormat::Jpg => "JPG",
        OutputFormat::Png => "PNG",
        OutputFormat::Webp => "WebP",
        OutputFormat::Avif => "AVIF",
    }
}

#[must_use]
pub fn resizer_config_to_settings(cfg: &ResizerConfig) -> ResizerSettings {
    ResizerSettings {
        format: resizer_format_to_output(cfg.format),
        target_width: cfg.target_width,
        resize_mode: resizer_mode_to_resize_mode(cfg.resize_mode),
        no_upscale: cfg.no_upscale,
        quality: cfg.quality,
        delete_originals: cfg.delete_originals,
        pdf_multipage_folder: cfg.pdf_multipage_folder,
        delete_pdf_originals: cfg.delete_pdf_originals,
        pdf_compress_dpi: cfg.pdf_compress_dpi,
        pdf_compress_quality: cfg.pdf_compress_quality,
        pdf_compress_replace: cfg.pdf_compress_replace,
        enable_images_to_pdf: cfg.enable_images_to_pdf,
        images_to_pdf_use_originals: cfg.images_to_pdf_use_originals,
    }
    .normalized()
}

#[must_use]
pub fn format_quick_badge(cfg: &ResizerConfig) -> String {
    let fmt = resizer_format_to_output(cfg.format);
    let size = cfg.target_width.max(1);
    if fmt == OutputFormat::Png {
        format!("{} · {size}px", output_format_label(fmt))
    } else {
        format!(
            "{} · {size}px · {}%",
            output_format_label(fmt),
            cfg.quality.clamp(1, 100)
        )
    }
}

#[must_use]
pub fn format_delta_percent(bytes_before: u64, bytes_after: u64) -> Option<i32> {
    if bytes_before == 0 {
        return None;
    }
    let diff = bytes_after as f64 - bytes_before as f64;
    Some(((diff / bytes_before as f64) * 100.0).round() as i32)
}

#[must_use]
pub fn format_delta_label(bytes_before: u64, bytes_after: u64) -> Option<String> {
    let pct = format_delta_percent(bytes_before, bytes_after)?;
    match pct.cmp(&0) {
        Ordering::Less => Some(format!("−{}%", pct.unsigned_abs())),
        Ordering::Greater => Some(format!("+{pct}%")),
        Ordering::Equal => Some("0%".to_string()),
    }
}

#[must_use]
pub fn format_bytes_compact(bytes: u64, locale: MessageLocale) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

    if bytes < 1024 {
        format!("{bytes} {}", locale.pick("Б", "B"))
    } else if bytes < 1024 * 1024 {
        format!("{:.1} {}", bytes as f64 / KIB, locale.pick("КБ", "KB"))
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.2} {}", bytes as f64 / MIB, locale.pick("МБ", "MB"))
    } else {
        format!("{:.2} {}", bytes as f64 / GIB, locale.pick("ГБ", "GB"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompressSourceInfo {
    pub dimensions: (u32, u32),
    pub original_bytes: Option<u64>,
    pub can_replace_original: bool,
    pub from_edit_flow: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompressSession {
    source: CompressSourceInfo,
    defaults: ResizerSettings,
    resize: ResizeSession,
    format: OutputFormat,
    quality: u8,
    replace_original: bool,
    save_next_to_source: bool,
}

impl CompressSession {
    #[must_use]
    pub fn new(source: CompressSourceInfo, config: &ResizerConfig) -> Self {
        let defaults = resizer_config_to_settings(config);
        let mut resize = ResizeSession::new(source.dimensions.0, source.dimensions.1);
        resize.set_no_upscale(defaults.no_upscale);
        resize.set_preset_axis(preset_axis_from_resize_mode(defaults.resize_mode));
        Self {
            source,
            resize,
            format: defaults.format,
            quality: defaults.quality,
            // Inside KadrJ, replace original by default for editable formats (with Ctrl+Z undo).
            replace_original: source.can_replace_original,
            save_next_to_source: false,
            defaults,
        }
    }

    #[must_use]
    pub const fn resize(&self) -> &ResizeSession {
        &self.resize
    }

    #[must_use]
    pub const fn source_size(&self) -> (u32, u32) {
        self.source.dimensions
    }

    #[must_use]
    pub const fn original_bytes(&self) -> Option<u64> {
        self.source.original_bytes
    }

    #[must_use]
    pub const fn format(&self) -> OutputFormat {
        self.format
    }

    #[must_use]
    pub const fn units(&self) -> ResizeUnits {
        self.resize.units()
    }

    #[must_use]
    pub const fn preset_axis(&self) -> ResizePresetAxis {
        self.resize.preset_axis()
    }

    #[must_use]
    pub const fn lock_aspect(&self) -> bool {
        self.resize.lock_aspect()
    }

    #[must_use]
    pub const fn no_upscale(&self) -> bool {
        self.resize.no_upscale()
    }

    #[must_use]
    pub const fn quality(&self) -> u8 {
        self.quality
    }

    #[must_use]
    pub const fn replace_original(&self) -> bool {
        self.replace_original
    }

    #[must_use]
    pub const fn can_replace_original(&self) -> bool {
        self.source.can_replace_original
    }

    #[must_use]
    pub const fn save_next_to_source(&self) -> bool {
        self.save_next_to_source
    }

    #[must_use]
    pub const fn from_edit_flow(&self) -> bool {
        self.source.from_edit_flow
    }

    #[must_use]
    pub const fn supports_quality(&self) -> bool {
        !matches!(self.format, OutputFormat::Png)
    }

    #[must_use]
    pub fn output_dimensions(&self) -> (u32, u32) {
        self.resize.effective_dimensions()
    }

    #[must_use]
    pub fn has_size_change(&self) -> bool {
        !self.resize.is_unchanged()
    }

    #[must_use]
    pub fn display_values(&self) -> (f64, f64) {
        self.resize.display_values()
    }

    #[must_use]
    pub fn target_display_values(&self) -> (f64, f64) {
        self.resize.target_display_values()
    }

    #[must_use]
    pub fn encode_key(&self) -> (u32, u32, OutputFormat, u8) {
        let (out_w, out_h) = self.output_dimensions();
        let eff_q = if self.supports_quality() {
            self.quality
        } else {
            100
        };
        (out_w, out_h, self.format, eff_q)
    }

    #[must_use]
    pub fn is_preset_available(&self, preset: ResizePreset) -> bool {
        self.resize.is_preset_available(preset)
    }

    #[must_use]
    pub fn is_default(&self) -> bool {
        self.resize.is_unchanged()
            && self.resize.lock_aspect()
            && self.resize.no_upscale() == self.defaults.no_upscale
            && self.resize.preset_axis() == preset_axis_from_resize_mode(self.defaults.resize_mode)
            && self.format == self.defaults.format
            && self.quality == self.defaults.quality
            && self.replace_original == self.source.can_replace_original
            && !self.save_next_to_source
    }

    pub fn set_format(&mut self, format: OutputFormat) -> bool {
        if self.format == format {
            return false;
        }
        self.format = format;
        true
    }

    pub const fn set_units(&mut self, units: ResizeUnits) {
        self.resize.set_units(units);
    }

    pub const fn set_preset_axis(&mut self, axis: ResizePresetAxis) {
        self.resize.set_preset_axis(axis);
    }

    pub fn set_lock_aspect(&mut self, locked: bool) -> bool {
        let before = self.output_dimensions();
        self.resize.set_lock_aspect(locked);
        self.output_dimensions() != before
    }

    pub fn set_no_upscale(&mut self, enabled: bool) -> bool {
        let before = self.output_dimensions();
        self.resize.set_no_upscale(enabled);
        self.output_dimensions() != before
    }

    pub fn set_width_px(&mut self, width: u32) -> bool {
        let before = self.output_dimensions();
        self.resize.set_width_px(width);
        self.output_dimensions() != before
    }

    pub fn set_height_px(&mut self, height: u32) -> bool {
        let before = self.output_dimensions();
        self.resize.set_height_px(height);
        self.output_dimensions() != before
    }

    pub fn set_width_mm(&mut self, mm: f64) -> bool {
        let before = self.output_dimensions();
        self.resize.set_width_mm(mm);
        self.output_dimensions() != before
    }

    pub fn set_height_mm(&mut self, mm: f64) -> bool {
        let before = self.output_dimensions();
        self.resize.set_height_mm(mm);
        self.output_dimensions() != before
    }

    pub fn set_width_percent(&mut self, pct: f64) -> bool {
        let before = self.output_dimensions();
        self.resize.set_width_percent(pct);
        self.output_dimensions() != before
    }

    pub fn set_height_percent(&mut self, pct: f64) -> bool {
        let before = self.output_dimensions();
        self.resize.set_height_percent(pct);
        self.output_dimensions() != before
    }

    pub fn apply_preset(&mut self, preset: ResizePreset) -> bool {
        if !self.resize.is_preset_available(preset) {
            return false;
        }
        let before = self.output_dimensions();
        self.resize.apply_preset(preset);
        self.output_dimensions() != before
    }

    pub fn set_quality(&mut self, quality: u8) -> bool {
        let clamped = quality.clamp(1, 100);
        if self.quality == clamped {
            return false;
        }
        self.quality = clamped;
        true
    }

    pub fn set_replace_original(&mut self, replace: bool) -> bool {
        let effective = self.source.can_replace_original && replace;
        if self.replace_original == effective {
            return false;
        }
        self.replace_original = effective;
        true
    }

    pub const fn set_save_next_to_source(&mut self, enabled: bool) -> bool {
        if self.save_next_to_source == enabled {
            return false;
        }
        self.save_next_to_source = enabled;
        true
    }

    pub fn reset(&mut self) -> bool {
        if self.is_default() {
            return false;
        }
        self.resize.reset();
        self.resize.set_no_upscale(self.defaults.no_upscale);
        self.resize
            .set_preset_axis(preset_axis_from_resize_mode(self.defaults.resize_mode));
        self.format = self.defaults.format;
        self.quality = self.defaults.quality;
        self.replace_original = self.source.can_replace_original;
        self.save_next_to_source = false;
        true
    }

    pub fn apply_to_explorer_config(&self, cfg: &mut ResizerConfig) {
        let (out_w, out_h) = self.output_dimensions();
        let (target_px, mode) = match self.resize.preset_axis() {
            ResizePresetAxis::Width => (out_w, ResizerResizeMode::Width),
            ResizePresetAxis::Height => (out_h, ResizerResizeMode::Height),
        };
        cfg.format = output_to_resizer_format(self.format);
        cfg.target_width = target_px.clamp(1, MAX_COMPRESS_SIDE);
        cfg.resize_mode = mode;
        cfg.quality = self.quality.clamp(1, 100);
        cfg.no_upscale = self.resize.no_upscale();
    }

    pub fn sync_defaults_from_config(&mut self, config: &ResizerConfig) {
        self.defaults = resizer_config_to_settings(config);
    }
}

#[cfg(test)]
mod tests {
    use crate::edit::{ResizePreset, ResizePresetAxis};
    use kadrj_platform::{ResizerConfig, ResizerFormat, ResizerResizeMode};
    use kadrj_resizer::{MessageLocale, OutputFormat, ResizeMode};

    use super::{
        CompressSession, CompressSourceInfo, format_bytes_compact, format_delta_label,
        format_quick_badge, resizer_config_to_settings,
    };

    #[test]
    fn quick_badge_and_config_conversion_handle_all_formats() {
        let mut cfg = ResizerConfig::default();
        assert_eq!(format_quick_badge(&cfg), "JPG · 1024px · 90%");

        cfg.format = ResizerFormat::Png;
        cfg.target_width = 1600;
        assert_eq!(format_quick_badge(&cfg), "PNG · 1600px");

        cfg.format = ResizerFormat::Webp;
        cfg.resize_mode = ResizerResizeMode::Height;
        cfg.quality = 82;
        assert_eq!(format_quick_badge(&cfg), "WebP · 1600px · 82%");
        let settings = resizer_config_to_settings(&cfg);
        assert_eq!(settings.format, OutputFormat::Webp);
        assert_eq!(settings.resize_mode, ResizeMode::Height);
        assert_eq!(settings.quality, 82);
    }

    #[test]
    fn session_starts_at_source_size_keeps_replace_off_and_syncs_explorer_config() {
        let cfg = ResizerConfig {
            format: ResizerFormat::Jpg,
            target_width: 1024,
            resize_mode: ResizerResizeMode::Width,
            no_upscale: true,
            quality: 90,
            delete_originals: true,
            ..ResizerConfig::default()
        };
        let source = CompressSourceInfo {
            dimensions: (1200, 2400),
            original_bytes: Some(2_000_000),
            can_replace_original: false,
            from_edit_flow: false,
        };
        let mut session = CompressSession::new(source, &cfg);
        assert!(!session.replace_original());
        assert!(!session.set_replace_original(true));
        assert!(!session.save_next_to_source());
        assert!(session.set_save_next_to_source(true));
        assert!(!session.is_default());
        assert!(session.reset());
        assert!(!session.save_next_to_source());
        assert_eq!(session.output_dimensions(), (1200, 2400));
        assert!(!session.has_size_change());
        assert!(session.is_default());

        let editable_source = CompressSourceInfo {
            can_replace_original: true,
            ..source
        };
        let mut editable = CompressSession::new(editable_source, &cfg);
        assert!(editable.replace_original());
        assert!(editable.is_default());
        assert!(editable.set_replace_original(false));
        assert!(!editable.is_default());
        assert!(editable.reset() && editable.replace_original());
        assert!(session.is_preset_available(ResizePreset::Px1024));
        assert!(!session.is_preset_available(ResizePreset::Px1600));

        assert!(session.apply_preset(ResizePreset::Px1024));
        assert_eq!(session.output_dimensions(), (1024, 2048));
        assert!(session.has_size_change());

        session.set_preset_axis(ResizePresetAxis::Height);
        assert!(session.is_preset_available(ResizePreset::Px1920));
        assert!(session.apply_preset(ResizePreset::Px1920));
        assert_eq!(session.output_dimensions(), (960, 1920));

        assert!(session.set_format(OutputFormat::Png));
        assert!(!session.supports_quality());
        let key_before = session.encode_key();
        assert!(session.set_quality(60));
        assert_eq!(session.encode_key(), key_before);

        let mut explorer_cfg = ResizerConfig {
            delete_originals: false,
            resize_mode: ResizerResizeMode::Width,
            ..ResizerConfig::default()
        };
        session.apply_to_explorer_config(&mut explorer_cfg);
        assert_eq!(explorer_cfg.format, ResizerFormat::Png);
        assert_eq!(explorer_cfg.target_width, 1920);
        assert_eq!(explorer_cfg.resize_mode, ResizerResizeMode::Height);
        assert_eq!(explorer_cfg.quality, 60);
        assert!(!explorer_cfg.delete_originals);

        assert!(!session.is_default());
        assert!(session.reset());
        assert!(session.is_default());
    }

    #[test]
    fn format_bytes_and_delta_labels_cover_savings_and_growth() {
        assert_eq!(format_delta_label(0, 500), None);
        assert_eq!(format_delta_label(1000, 250), Some("−75%".to_string()));
        assert_eq!(format_delta_label(1000, 1200), Some("+20%".to_string()));
        assert_eq!(format_delta_label(1000, 1000), Some("0%".to_string()));

        assert_eq!(format_bytes_compact(512, MessageLocale::Ru), "512 Б");
        assert_eq!(format_bytes_compact(2048, MessageLocale::En), "2.0 KB");
        assert_eq!(
            format_bytes_compact(1_572_864, MessageLocale::Ru),
            "1.50 МБ"
        );
    }

    #[test]
    fn session_initializes_and_resets_preset_axis_from_config() {
        let cfg = ResizerConfig {
            resize_mode: ResizerResizeMode::Height,
            ..ResizerConfig::default()
        };
        let source = CompressSourceInfo {
            dimensions: (1600, 1200),
            original_bytes: Some(500_000),
            can_replace_original: true,
            from_edit_flow: false,
        };
        let mut session = CompressSession::new(source, &cfg);
        assert_eq!(session.preset_axis(), ResizePresetAxis::Height);
        assert!(session.is_default());
        session.set_preset_axis(ResizePresetAxis::Width);
        assert!(!session.is_default());
        assert!(session.reset());
        assert_eq!(session.preset_axis(), ResizePresetAxis::Height);
        assert!(session.is_default());
    }
}
