//! Versioned JSON configuration with schema migrations, lenient enum fallback,
//! unknown-key preservation, UTF-8 BOM stripping, atomic writes, and `.unreadable` backups.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use directories::ProjectDirs;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::locale::{LanguageMode, ResolvedLanguage};
use crate::migrate_legacy::{import_legacy_file, legacy_imageresizerj_config_path};
use crate::notification_config::NotificationConfig;
use crate::signature_store::SignatureConfig;
use crate::system_prefs::{DarkVariant, ThemePreference};
use crate::viewer_config::{KeymapConfig, UiLayoutConfig, ViewerConfig};
use crate::window_place::SavedWindowPlacement;

pub const CURRENT_CONFIG_VERSION: u32 = 2;
pub const MIN_UI_SCALE_PERCENT: u16 = 80;
pub const MAX_UI_SCALE_PERCENT: u16 = 150;
pub const DEFAULT_UI_SCALE_PERCENT: u16 = 100;

static CONFIG_TMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

pub type MigrationFn = fn(&mut Map<String, Value>);

#[derive(Debug, Clone, Copy)]
pub struct ConfigMigration {
    pub from_version: u32,
    pub to_version: u32,
    pub apply: MigrationFn,
}

fn migrate_v0_to_v1(root: &mut Map<String, Value>) {
    root.insert("version".to_string(), Value::from(1u32));
}

fn migrate_v1_to_v2(root: &mut Map<String, Value>) {
    root.insert("version".to_string(), Value::from(2u32));
}

pub const MIGRATIONS: &[ConfigMigration] = &[
    ConfigMigration {
        from_version: 0,
        to_version: 1,
        apply: migrate_v0_to_v1,
    },
    ConfigMigration {
        from_version: 1,
        to_version: 2,
        apply: migrate_v1_to_v2,
    },
];

pub(crate) fn deserialize_lenient_enum<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    let raw = Value::deserialize(deserializer)?;
    let normalized = match raw {
        Value::String(text) => Value::String(text.trim().to_ascii_lowercase()),
        other => other,
    };
    Ok(T::deserialize(normalized).unwrap_or_default())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ResizerFormat {
    #[default]
    Jpg,
    Png,
    Webp,
    Avif,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResizerResizeMode {
    #[default]
    Width,
    #[serde(alias = "max_side")]
    Height,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResizerConfig {
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub format: ResizerFormat,
    pub target_width: u32,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub resize_mode: ResizerResizeMode,
    pub no_upscale: bool,
    pub quality: u8,
    pub delete_originals: bool,
    pub pdf_multipage_folder: bool,
    pub delete_pdf_originals: bool,
    pub pdf_compress_dpi: u32,
    pub pdf_export_dpi: u32,
    pub pdf_compress_quality: u8,
    pub pdf_compress_replace: bool,
    pub enable_images_to_pdf: bool,
    pub images_to_pdf_use_originals: bool,
    pub enable_tiff_to_pdf: bool,
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

impl Default for ResizerConfig {
    fn default() -> Self {
        Self {
            format: ResizerFormat::Jpg,
            target_width: 1024,
            resize_mode: ResizerResizeMode::Width,
            no_upscale: true,
            quality: 90,
            delete_originals: true,
            pdf_multipage_folder: true,
            delete_pdf_originals: false,
            pdf_compress_dpi: 144,
            pdf_export_dpi: 200,
            pdf_compress_quality: 75,
            pdf_compress_replace: false,
            enable_images_to_pdf: true,
            images_to_pdf_use_originals: false,
            enable_tiff_to_pdf: true,
            other: BTreeMap::new(),
        }
    }
}

impl ResizerConfig {
    #[must_use]
    pub fn normalized(mut self) -> Self {
        self.target_width = self.target_width.max(1);
        self.quality = self.quality.clamp(1, 100);
        self.pdf_compress_dpi = self.pdf_compress_dpi.clamp(36, 600);
        self.pdf_export_dpi = self.pdf_export_dpi.clamp(36, 600);
        self.pdf_compress_quality = self.pdf_compress_quality.clamp(1, 100);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KadrjConfig {
    pub version: u32,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub theme: ThemePreference,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub dark_variant: DarkVariant,
    #[serde(deserialize_with = "deserialize_lenient_enum")]
    pub language: LanguageMode,
    pub ui_scale_percent: u16,
    pub accent_color: Option<String>,
    pub background_tint: u8,
    pub show_notifications: bool,
    pub show_hints: bool,
    pub hint_dismissed: bool,
    pub window_placement: Option<SavedWindowPlacement>,
    pub viewer: ViewerConfig,
    pub ui_layout: UiLayoutConfig,
    pub keymap: KeymapConfig,
    pub resizer: ResizerConfig,
    pub notifications: NotificationConfig,
    pub signatures: SignatureConfig,
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

impl Default for KadrjConfig {
    fn default() -> Self {
        Self {
            version: CURRENT_CONFIG_VERSION,
            theme: ThemePreference::System,
            dark_variant: DarkVariant::Dark,
            language: LanguageMode::Auto,
            ui_scale_percent: DEFAULT_UI_SCALE_PERCENT,
            accent_color: None,
            background_tint: 0,
            show_notifications: true,
            show_hints: true,
            hint_dismissed: false,
            window_placement: None,
            viewer: ViewerConfig::default(),
            ui_layout: UiLayoutConfig::default(),
            keymap: KeymapConfig::default(),
            resizer: ResizerConfig::default(),
            notifications: NotificationConfig::default(),
            signatures: SignatureConfig::default(),
            other: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigLoadSource {
    Existing,
    MigratedSchema { from_version: u32, to_version: u32 },
    MigratedLegacy { legacy_path: PathBuf },
    CreatedDefault,
    BackedUpCorrupted { backup_path: Option<PathBuf> },
    FallbackDefault,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConfigLoadReport {
    pub config: KadrjConfig,
    pub source: ConfigLoadSource,
}

fn clear_readonly(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    let mut perms = meta.permissions();
    if !perms.readonly() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        perms.set_mode(perms.mode() | 0o200);
    }
    #[cfg(not(unix))]
    {
        #[expect(
            clippy::permissions_set_readonly_false,
            reason = "Windows Read-Only attribute must be cleared before atomically replacing config.json"
        )]
        perms.set_readonly(false);
    }
    fs::set_permissions(path, perms).is_ok()
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |dur| dur.as_secs())
}

fn backup_unreadable_file(path: &Path) -> Option<PathBuf> {
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("config.json");
    let unix_secs = current_unix_secs();

    let mut suffix = 0u32;
    loop {
        let candidate_name = if suffix == 0 {
            format!("{file_name}.unreadable-{unix_secs}")
        } else {
            format!("{file_name}.unreadable-{unix_secs}-{suffix}")
        };
        let candidate = parent.join(candidate_name);
        if !candidate.exists() {
            if fs::rename(path, &candidate).is_ok() {
                return Some(candidate);
            }
            if clear_readonly(path) && fs::rename(path, &candidate).is_ok() {
                return Some(candidate);
            }
            return None;
        }
        suffix = suffix.saturating_add(1);
        if suffix == u32::MAX {
            return None;
        }
    }
}

pub fn apply_migrations(root: &mut Map<String, Value>) -> Option<(u32, u32)> {
    let initial_version = root
        .get("version")
        .and_then(Value::as_u64)
        .and_then(|val| u32::try_from(val).ok())
        .unwrap_or(0);

    let mut version = initial_version;
    while version < CURRENT_CONFIG_VERSION {
        let Some(migration) = MIGRATIONS.iter().find(|step| step.from_version == version) else {
            break;
        };
        (migration.apply)(root);
        version = migration.to_version;
        root.insert("version".to_string(), Value::from(version));
    }

    if version == initial_version {
        None
    } else {
        Some((initial_version, version))
    }
}

pub fn parse_config_str(raw_text: &str) -> Result<(KadrjConfig, Option<(u32, u32)>), String> {
    let clean = raw_text.strip_prefix('\u{feff}').unwrap_or(raw_text);
    let parsed: Value = serde_json::from_str(clean).map_err(|err| err.to_string())?;
    let Value::Object(mut map) = parsed else {
        return Err("config root must be a JSON object".to_string());
    };

    let migrated = apply_migrations(&mut map);
    if let Some(Value::Object(viewer)) = map.get_mut("viewer")
        && !viewer.contains_key("window_behavior")
        && viewer
            .get("auto_fit_window")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    {
        viewer.insert(
            "window_behavior".to_string(),
            Value::String("auto_fit_image".to_string()),
        );
    }
    if !map.contains_key("notifications")
        && map.get("show_notifications").and_then(Value::as_bool) == Some(false)
    {
        let mut notif = Map::new();
        notif.insert("in_app_enabled".to_string(), Value::Bool(false));
        notif.insert("native_background_enabled".to_string(), Value::Bool(false));
        notif.insert("os_context_menu_enabled".to_string(), Value::Bool(false));
        map.insert("notifications".to_string(), Value::Object(notif));
    }
    let config = serde_json::from_value::<KadrjConfig>(Value::Object(map))
        .map(KadrjConfig::normalized)
        .map_err(|err| err.to_string())?;
    Ok((config, migrated))
}

impl KadrjConfig {
    #[must_use]
    pub fn resolved_language(&self) -> ResolvedLanguage {
        self.language.resolve()
    }

    #[must_use]
    pub fn normalized(mut self) -> Self {
        if self.version == 0 {
            self.version = CURRENT_CONFIG_VERSION;
        }
        self.ui_scale_percent = self
            .ui_scale_percent
            .clamp(MIN_UI_SCALE_PERCENT, MAX_UI_SCALE_PERCENT);
        self.background_tint = self.background_tint.min(100);
        self.accent_color = self
            .accent_color
            .take()
            .map(|val| val.trim().to_string())
            .filter(|val| !val.is_empty());
        self.viewer = self.viewer.normalized();
        self.ui_layout = self.ui_layout.normalized();
        self.keymap = self.keymap.normalized();
        self.resizer = self.resizer.normalized();
        self.notifications = self.notifications.normalized();
        self.signatures = self.signatures.normalized();
        self.show_notifications = self.notifications.any_enabled();
        self
    }

    #[must_use]
    pub fn config_path() -> PathBuf {
        if let Some(dirs) = ProjectDirs::from("", "", "KadrJ") {
            dirs.config_dir().join("config.json")
        } else {
            PathBuf::from("config.json")
        }
    }

    #[must_use]
    pub fn data_local_dir(subdir: &str) -> PathBuf {
        let base = if let Some(dirs) = ProjectDirs::from("", "", "KadrJ") {
            dirs.data_local_dir().to_path_buf()
        } else {
            std::env::temp_dir().join("KadrJ")
        };
        let dir = base.join(subdir);
        let _ = fs::create_dir_all(&dir);
        dir
    }

    #[must_use]
    pub fn load_or_create() -> ConfigLoadReport {
        let legacy = legacy_imageresizerj_config_path();
        Self::load_or_create_at(&Self::config_path(), legacy.as_deref())
    }

    #[must_use]
    pub fn load_or_create_at(path: &Path, legacy_path: Option<&Path>) -> ConfigLoadReport {
        match fs::read(path) {
            Ok(bytes) => {
                let parsed = String::from_utf8(bytes)
                    .ok()
                    .and_then(|text| parse_config_str(&text).ok());
                match parsed {
                    Some((config, Some((from_version, to_version)))) => {
                        let _ = config.save_to(path);
                        ConfigLoadReport {
                            config,
                            source: ConfigLoadSource::MigratedSchema {
                                from_version,
                                to_version,
                            },
                        }
                    }
                    Some((config, None)) => ConfigLoadReport {
                        config,
                        source: ConfigLoadSource::Existing,
                    },
                    None => {
                        let backup_path = backup_unreadable_file(path);
                        let default_cfg = Self::default();
                        if backup_path.is_some() {
                            let _ = default_cfg.save_to(path);
                        }
                        ConfigLoadReport {
                            config: default_cfg,
                            source: ConfigLoadSource::BackedUpCorrupted { backup_path },
                        }
                    }
                }
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                if let Some(legacy) = legacy_path
                    && legacy.is_file()
                    && let Ok(migrated) = import_legacy_file(legacy)
                {
                    let _ = migrated.save_to(path);
                    return ConfigLoadReport {
                        config: migrated,
                        source: ConfigLoadSource::MigratedLegacy {
                            legacy_path: legacy.to_path_buf(),
                        },
                    };
                }
                let default_cfg = Self::default();
                let _ = default_cfg.save_to(path);
                ConfigLoadReport {
                    config: default_cfg,
                    source: ConfigLoadSource::CreatedDefault,
                }
            }
            Err(_) => ConfigLoadReport {
                config: Self::default(),
                source: ConfigLoadSource::FallbackDefault,
            },
        }
    }

    pub fn save(&self) -> io::Result<()> {
        self.save_to(&Self::config_path())
    }

    pub fn save_to(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }

        let normalized = self.clone().normalized();
        let json = serde_json::to_string_pretty(&normalized)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;

        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("config.json");
        let seq = CONFIG_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_name = format!(".{file_name}.tmp.{}.{seq}", std::process::id());
        let tmp_path = match path.parent() {
            Some(parent) => parent.join(tmp_name),
            None => PathBuf::from(tmp_name),
        };

        if let Err(err) = fs::write(&tmp_path, json) {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
        if let Err(err) = fs::rename(&tmp_path, path) {
            let retry = if err.kind() == io::ErrorKind::PermissionDenied && clear_readonly(path) {
                fs::rename(&tmp_path, path)
            } else {
                Err(err)
            };
            if let Err(final_err) = retry {
                let _ = fs::remove_file(&tmp_path);
                return Err(final_err);
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    use serde_json::Value;

    use crate::locale::LanguageMode;
    use crate::system_prefs::{DarkVariant, ThemePreference};

    use super::{
        CURRENT_CONFIG_VERSION, ConfigLoadSource, KadrjConfig, ResizerFormat, ResizerResizeMode,
    };

    static CFG_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = CFG_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kadrj_cfg_test_{label}_{}_{seq}",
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
    fn load_or_create_writes_default_when_missing() {
        let dir = TempDir::new("missing");
        let cfg_path = dir.path().join("nested").join("config.json");

        let report = KadrjConfig::load_or_create_at(&cfg_path, None);
        assert_eq!(report.source, ConfigLoadSource::CreatedDefault);
        assert_eq!(report.config, KadrjConfig::default());
        assert!(cfg_path.is_file());

        let reloaded = KadrjConfig::load_or_create_at(&cfg_path, None);
        assert_eq!(reloaded.source, ConfigLoadSource::Existing);
        assert_eq!(reloaded.config, KadrjConfig::default());
    }

    #[test]
    fn corrupted_json_is_backed_up_to_unreadable_and_replaced_with_defaults() {
        let dir = TempDir::new("corrupted");
        let cfg_path = dir.path().join("config.json");
        let broken = "{ not valid json";
        fs::write(&cfg_path, broken).unwrap();

        let report = KadrjConfig::load_or_create_at(&cfg_path, None);
        assert_eq!(report.config, KadrjConfig::default());

        let ConfigLoadSource::BackedUpCorrupted {
            backup_path: Some(backup),
        } = report.source
        else {
            panic!("expected BackedUpCorrupted with backup path");
        };
        let backup_name = backup.file_name().unwrap().to_string_lossy();
        assert!(backup_name.starts_with("config.json.unreadable-"));
        assert_eq!(fs::read_to_string(&backup).unwrap(), broken);

        let reloaded = KadrjConfig::load_or_create_at(&cfg_path, None);
        assert_eq!(reloaded.source, ConfigLoadSource::Existing);
        assert_eq!(reloaded.config, KadrjConfig::default());
    }

    #[test]
    fn unknown_keys_are_preserved_across_roundtrip_and_unknown_enums_fall_back() {
        let dir = TempDir::new("unknown_keys");
        let cfg_path = dir.path().join("config.json");
        let raw = r#"{
            "version": 2,
            "theme": "future_neon",
            "dark_variant": "oled_black",
            "language": "de",
            "ui_scale_percent": 240,
            "background_tint": 180,
            "future_feature_flag": true,
            "future_nested": { "slots": [1, 2, 3] },
            "resizer": {
                "format": "jxl",
                "resize_mode": "smart_crop",
                "quality": 0,
                "future_resizer_hint": "fast"
            }
        }"#;
        fs::write(&cfg_path, raw).unwrap();

        let report = KadrjConfig::load_or_create_at(&cfg_path, None);
        assert_eq!(report.source, ConfigLoadSource::Existing);
        assert_eq!(report.config.theme, ThemePreference::System);
        assert_eq!(report.config.dark_variant, DarkVariant::Dark);
        assert_eq!(report.config.language, LanguageMode::Auto);
        assert_eq!(report.config.ui_scale_percent, 150);
        assert_eq!(report.config.background_tint, 100);
        assert_eq!(report.config.resizer.format, ResizerFormat::Jpg);
        assert_eq!(report.config.resizer.resize_mode, ResizerResizeMode::Width);
        assert_eq!(report.config.resizer.quality, 1);
        assert_eq!(report.config.resizer.pdf_export_dpi, 200);
        assert!(report.config.resizer.enable_tiff_to_pdf);

        report.config.save_to(&cfg_path).unwrap();
        let saved_val: Value =
            serde_json::from_str(&fs::read_to_string(&cfg_path).unwrap()).unwrap();
        assert_eq!(saved_val["future_feature_flag"], Value::Bool(true));
        assert_eq!(saved_val["future_nested"]["slots"][2], Value::from(3));
        assert_eq!(
            saved_val["resizer"]["future_resizer_hint"],
            Value::String("fast".to_string())
        );
    }

    #[test]
    fn bom_is_stripped_and_v0_schema_migrates_to_current_version() {
        let dir = TempDir::new("bom_v0");
        let cfg_path = dir.path().join("config.json");
        fs::write(
            &cfg_path,
            "\u{feff}{\"theme\": \"dark\", \"ui_scale_percent\": 50}",
        )
        .unwrap();

        let report = KadrjConfig::load_or_create_at(&cfg_path, None);
        assert_eq!(
            report.source,
            ConfigLoadSource::MigratedSchema {
                from_version: 0,
                to_version: CURRENT_CONFIG_VERSION,
            }
        );
        assert_eq!(report.config.version, CURRENT_CONFIG_VERSION);
        assert_eq!(report.config.theme, ThemePreference::Dark);
        assert_eq!(report.config.ui_scale_percent, 80);

        let disk_text = fs::read_to_string(&cfg_path).unwrap();
        assert!(!disk_text.starts_with('\u{feff}'));
        let disk_json: Value = serde_json::from_str(&disk_text).unwrap();
        assert_eq!(disk_json["version"], Value::from(CURRENT_CONFIG_VERSION));
    }

    #[test]
    fn save_to_replaces_atomically_without_temp_leftovers() {
        let dir = TempDir::new("atomic");
        let cfg_path = dir.path().join("config.json");

        let first_cfg = KadrjConfig {
            theme: ThemePreference::Light,
            ui_scale_percent: 115,
            ..KadrjConfig::default()
        };
        first_cfg.save_to(&cfg_path).unwrap();

        let second_cfg = KadrjConfig {
            theme: ThemePreference::Dark,
            dark_variant: DarkVariant::Gray,
            ui_scale_percent: 125,
            hint_dismissed: true,
            ..KadrjConfig::default()
        };
        second_cfg.save_to(&cfg_path).unwrap();

        let loaded = KadrjConfig::load_or_create_at(&cfg_path, None);
        assert_eq!(loaded.config.theme, ThemePreference::Dark);
        assert_eq!(loaded.config.dark_variant, DarkVariant::Gray);
        assert_eq!(loaded.config.ui_scale_percent, 125);
        assert!(loaded.config.hint_dismissed);

        let entries: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0], "config.json");
    }

    #[test]
    fn v1_schema_migrates_to_v2_preserving_existing_fields_and_adding_viewer_defaults() {
        let dir = TempDir::new("migrate_v1_v2");
        let cfg_path = dir.path().join("config.json");
        let v1_json = r#"{
            "version": 1,
            "theme": "dark",
            "dark_variant": "gray",
            "ui_scale_percent": 115,
            "custom_v1_flag": "kept",
            "resizer": {
                "format": "webp",
                "quality": 85
            }
        }"#;
        fs::write(&cfg_path, v1_json).unwrap();

        let report = KadrjConfig::load_or_create_at(&cfg_path, None);
        assert_eq!(
            report.source,
            ConfigLoadSource::MigratedSchema {
                from_version: 1,
                to_version: CURRENT_CONFIG_VERSION,
            }
        );
        assert_eq!(report.config.version, CURRENT_CONFIG_VERSION);
        assert_eq!(report.config.theme, ThemePreference::Dark);
        assert_eq!(report.config.dark_variant, DarkVariant::Gray);
        assert_eq!(report.config.ui_scale_percent, 115);
        assert_eq!(report.config.resizer.format, ResizerFormat::Webp);
        assert_eq!(report.config.resizer.quality, 85);
        assert_eq!(
            report.config.other.get("custom_v1_flag"),
            Some(&Value::String("kept".to_string()))
        );
        assert_eq!(
            report.config.viewer,
            crate::viewer_config::ViewerConfig::default()
        );
        assert_eq!(
            report.config.ui_layout,
            crate::viewer_config::UiLayoutConfig::default()
        );
        assert_eq!(
            report.config.keymap,
            crate::viewer_config::KeymapConfig::default()
        );
    }

    #[test]
    fn legacy_autofit_flag_upgrades_to_autofit_window_behavior() {
        let raw = r#"{
            "version": 2,
            "viewer": { "auto_fit_window": true }
        }"#;
        let (cfg, _) = super::parse_config_str(raw).unwrap();
        assert_eq!(
            cfg.viewer.window_behavior,
            crate::viewer_config::WindowBehaviorMode::AutoFitImage
        );
        assert!(cfg.viewer.auto_fit_window);
    }

    #[test]
    fn legacy_show_notifications_false_upgrades_to_notifications_config() {
        let raw = r#"{
            "version": 2,
            "show_notifications": false
        }"#;
        let (cfg, _) = super::parse_config_str(raw).unwrap();
        assert!(!cfg.show_notifications);
        assert!(!cfg.notifications.in_app_enabled);
        assert!(!cfg.notifications.native_background_enabled);
        assert!(!cfg.notifications.os_context_menu_enabled);
    }
}
