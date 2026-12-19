//! Cross-platform OS integration, versioned config, and window placement for KadrJ.

pub mod config;
pub mod config_store;
pub mod fs_open;
pub mod locale;
pub mod migrate_legacy;
pub mod system_prefs;
pub mod window_place;

pub use config::{
    CURRENT_CONFIG_VERSION, ConfigLoadReport, ConfigLoadSource, ConfigMigration, KadrjConfig,
    MIGRATIONS, ResizerConfig, ResizerFormat, ResizerResizeMode,
};
pub use config_store::{ConfigStore, SAVE_DEBOUNCE, STARTUP_WAIT, StartupConfigLoader};
pub use fs_open::{
    DEFAULT_ALLOWED_URL_HOSTS, OpenError, open_allowed_url, open_local_path,
    open_url_with_whitelist, validate_allowed_url, validate_local_path, validate_url,
};
pub use locale::{LanguageMode, ResolvedLanguage, detect_system_language};
pub use migrate_legacy::{import_legacy_file, legacy_imageresizerj_config_path, parse_legacy_json};
pub use system_prefs::{
    DarkVariant, SystemPrefs, SystemTheme, ThemePreference, detect_reduced_motion,
    detect_system_prefs, detect_system_theme,
};
pub use window_place::{
    DisplayBackend, MonitorWorkArea, PhysicalRect, RestoredWindowPlacement, SavedWindowPlacement,
    capture_window_placement, detect_display_backend, restore_window_placement,
};

pub const CRATE_NAME: &str = "kadrj-platform";

#[cfg(test)]
mod tests {
    use super::CRATE_NAME;

    #[test]
    fn crate_name_matches() {
        assert_eq!(CRATE_NAME, "kadrj-platform");
    }
}
