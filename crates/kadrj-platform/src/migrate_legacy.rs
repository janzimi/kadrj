//! One-time read-only migration of all 17 settings from `ImageResizerJ` `0.5.0` `config.json`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use directories::ProjectDirs;
use serde::Deserialize;

use crate::config::{
    CURRENT_CONFIG_VERSION, KadrjConfig, ResizerConfig, ResizerFormat, ResizerResizeMode,
    deserialize_lenient_enum,
};
use crate::locale::LanguageMode;
use crate::notification_config::NotificationConfig;
use crate::system_prefs::ThemePreference;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
struct LegacyImageResizerConfig {
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    format: ResizerFormat,
    target_width: u32,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    resize_mode: ResizerResizeMode,
    no_upscale: bool,
    quality: u8,
    delete_originals: bool,
    pdf_multipage_folder: bool,
    delete_pdf_originals: bool,
    pdf_compress_dpi: u32,
    pdf_compress_quality: u8,
    pdf_compress_replace: bool,
    enable_images_to_pdf: bool,
    images_to_pdf_use_originals: bool,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    theme: ThemePreference,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    language: LanguageMode,
    show_notifications: bool,
    hint_dismissed: bool,
}

impl Default for LegacyImageResizerConfig {
    fn default() -> Self {
        let resizer = ResizerConfig::default();
        Self {
            format: resizer.format,
            target_width: resizer.target_width,
            resize_mode: resizer.resize_mode,
            no_upscale: resizer.no_upscale,
            quality: resizer.quality,
            delete_originals: resizer.delete_originals,
            pdf_multipage_folder: resizer.pdf_multipage_folder,
            delete_pdf_originals: resizer.delete_pdf_originals,
            pdf_compress_dpi: resizer.pdf_compress_dpi,
            pdf_compress_quality: resizer.pdf_compress_quality,
            pdf_compress_replace: resizer.pdf_compress_replace,
            enable_images_to_pdf: resizer.enable_images_to_pdf,
            images_to_pdf_use_originals: resizer.images_to_pdf_use_originals,
            theme: ThemePreference::System,
            language: LanguageMode::Auto,
            show_notifications: true,
            hint_dismissed: false,
        }
    }
}

#[must_use]
pub fn legacy_imageresizerj_config_path() -> Option<PathBuf> {
    ProjectDirs::from("", "", "ImageResizerJ").map(|dirs| dirs.config_dir().join("config.json"))
}

pub fn parse_legacy_json(raw_text: &str) -> Result<KadrjConfig, String> {
    let clean = raw_text.strip_prefix('\u{feff}').unwrap_or(raw_text);
    let legacy: LegacyImageResizerConfig =
        serde_json::from_str(clean).map_err(|err| err.to_string())?;

    let cfg = KadrjConfig {
        version: CURRENT_CONFIG_VERSION,
        theme: legacy.theme,
        language: legacy.language,
        show_notifications: legacy.show_notifications,
        hint_dismissed: legacy.hint_dismissed,
        resizer: ResizerConfig {
            format: legacy.format,
            target_width: legacy.target_width,
            resize_mode: legacy.resize_mode,
            no_upscale: legacy.no_upscale,
            quality: legacy.quality,
            delete_originals: legacy.delete_originals,
            pdf_multipage_folder: legacy.pdf_multipage_folder,
            delete_pdf_originals: legacy.delete_pdf_originals,
            pdf_compress_dpi: legacy.pdf_compress_dpi,
            pdf_export_dpi: 200,
            pdf_compress_quality: legacy.pdf_compress_quality,
            pdf_compress_replace: legacy.pdf_compress_replace,
            enable_images_to_pdf: legacy.enable_images_to_pdf,
            images_to_pdf_use_originals: legacy.images_to_pdf_use_originals,
            enable_tiff_to_pdf: true,
            other: BTreeMap::new(),
        },
        notifications: NotificationConfig::from_legacy_enabled(legacy.show_notifications),
        ..KadrjConfig::default()
    };

    Ok(cfg.normalized())
}

pub fn import_legacy_file(legacy_path: &Path) -> Result<KadrjConfig, String> {
    let text = fs::read_to_string(legacy_path).map_err(|err| err.to_string())?;
    parse_legacy_json(&text)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::config::{ConfigLoadSource, KadrjConfig, ResizerFormat, ResizerResizeMode};
    use crate::locale::LanguageMode;
    use crate::system_prefs::ThemePreference;

    use super::parse_legacy_json;

    static LEGACY_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = LEGACY_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kadrj_legacy_test_{label}_{}_{seq}",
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

    #[test]
    fn migrates_all_17_fields_from_real_imageresizerj_0_5_0_json_without_modifying_source() {
        let dir = TempDir::new("full_17");
        let legacy_path = dir.path().join("legacy_config.json");
        let kadrj_path = dir.path().join("kadrj_config.json");

        let legacy_json = "\u{feff}{\n\
  \"format\": \"webp\",\n\
  \"target_width\": 1600,\n\
  \"resize_mode\": \"max_side\",\n\
  \"no_upscale\": false,\n\
  \"quality\": 82,\n\
  \"delete_originals\": false,\n\
  \"pdf_multipage_folder\": false,\n\
  \"delete_pdf_originals\": true,\n\
  \"pdf_compress_dpi\": 200,\n\
  \"pdf_compress_quality\": 68,\n\
  \"pdf_compress_replace\": true,\n\
  \"enable_images_to_pdf\": false,\n\
  \"images_to_pdf_use_originals\": true,\n\
  \"theme\": \"dark\",\n\
  \"language\": \"ru\",\n\
  \"show_notifications\": false,\n\
  \"hint_dismissed\": true\n\
}";
        fs::write(&legacy_path, legacy_json).unwrap();

        let report = KadrjConfig::load_or_create_at(&kadrj_path, Some(&legacy_path));
        assert_eq!(
            report.source,
            ConfigLoadSource::MigratedLegacy {
                legacy_path: legacy_path.clone(),
            }
        );

        let cfg = report.config;
        assert_eq!(cfg.resizer.format, ResizerFormat::Webp);
        assert_eq!(cfg.resizer.target_width, 1600);
        assert_eq!(cfg.resizer.resize_mode, ResizerResizeMode::Height);
        assert!(!cfg.resizer.no_upscale);
        assert_eq!(cfg.resizer.quality, 82);
        assert!(!cfg.resizer.delete_originals);
        assert!(!cfg.resizer.pdf_multipage_folder);
        assert!(cfg.resizer.delete_pdf_originals);
        assert_eq!(cfg.resizer.pdf_compress_dpi, 200);
        assert_eq!(cfg.resizer.pdf_compress_quality, 68);
        assert!(cfg.resizer.pdf_compress_replace);
        assert!(!cfg.resizer.enable_images_to_pdf);
        assert!(cfg.resizer.images_to_pdf_use_originals);
        assert_eq!(cfg.theme, ThemePreference::Dark);
        assert_eq!(cfg.language, LanguageMode::Ru);
        assert!(!cfg.show_notifications);
        assert!(!cfg.notifications.in_app_enabled);
        assert!(!cfg.notifications.native_background_enabled);
        assert!(!cfg.notifications.os_context_menu_enabled);
        assert!(cfg.hint_dismissed);

        // Source file must remain completely untouched.
        assert_eq!(fs::read_to_string(&legacy_path).unwrap(), legacy_json);
        assert!(kadrj_path.is_file());

        // Subsequent startups must read KadrJ config, never re-importing legacy.
        let second_report = KadrjConfig::load_or_create_at(&kadrj_path, Some(&legacy_path));
        assert_eq!(second_report.source, ConfigLoadSource::Existing);
    }

    #[test]
    fn legacy_migration_normalizes_out_of_range_values_and_unknown_enums() {
        let json = r#"{
            "format": "bmp",
            "target_width": 0,
            "resize_mode": "diagonal",
            "quality": 250,
            "pdf_compress_dpi": 10,
            "pdf_compress_quality": 0,
            "theme": "sepia",
            "language": "jp"
        }"#;

        let migrated = parse_legacy_json(json).unwrap();
        assert_eq!(migrated.resizer.format, ResizerFormat::Jpg);
        assert_eq!(migrated.resizer.target_width, 1);
        assert_eq!(migrated.resizer.resize_mode, ResizerResizeMode::Width);
        assert_eq!(migrated.resizer.quality, 100);
        assert_eq!(migrated.resizer.pdf_compress_dpi, 36);
        assert_eq!(migrated.resizer.pdf_compress_quality, 1);
        assert_eq!(migrated.theme, ThemePreference::System);
        assert_eq!(migrated.language, LanguageMode::Auto);
    }

    #[test]
    fn broken_legacy_file_is_ignored_without_modification() {
        let dir = TempDir::new("broken_legacy");
        let legacy_path = dir.path().join("legacy_config.json");
        let kadrj_path = dir.path().join("kadrj_config.json");
        let broken = "{ broken legacy";
        fs::write(&legacy_path, broken).unwrap();

        let report = KadrjConfig::load_or_create_at(&kadrj_path, Some(&legacy_path));
        assert_eq!(report.source, ConfigLoadSource::CreatedDefault);
        assert_eq!(report.config, KadrjConfig::default());
        assert_eq!(fs::read_to_string(&legacy_path).unwrap(), broken);
    }
}
