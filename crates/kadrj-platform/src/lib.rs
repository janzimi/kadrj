//! Cross-platform OS integration, versioned config, and window placement for KadrJ.

pub mod clipboard;
pub mod config;
pub mod config_store;
pub mod file_state;
pub mod fm_sort;
pub mod fs_open;
pub mod locale;
pub mod migrate_legacy;
pub mod native_notify;
pub mod notification_config;
pub mod signature_store;
pub mod sys_mem;
pub mod system_prefs;
pub mod taskbar;
pub mod trash_ops;
pub mod viewer_config;
pub mod win_chrome;
pub mod window_place;

#[cfg(windows)]
mod win_com;

pub use clipboard::{
    ClipboardError, ClipboardRgba, copy_rgba_image, copy_text, paste_rgba_image, paste_text,
};
pub use config::{
    CURRENT_CONFIG_VERSION, ConfigLoadReport, ConfigLoadSource, ConfigMigration, KadrjConfig,
    MIGRATIONS, ResizerConfig, ResizerFormat, ResizerResizeMode,
};
pub use config_store::{ConfigStore, SAVE_DEBOUNCE, STARTUP_WAIT, StartupConfigLoader};
pub use file_state::{
    FileStateStore, FileViewState, MAX_FILE_STATES, SavedZoomMode, normalize_file_state_key,
};
pub use fm_sort::{
    FileManagerSort, FileManagerSortField, map_windows_sort_column, normalize_dir_key,
    parse_dolphin_directory_ini, query_folder_sort, query_folder_sort_async,
};
pub use fs_open::{
    DEFAULT_ALLOWED_URL_HOSTS, OpenError, open_allowed_url, open_local_path,
    open_url_with_whitelist, validate_allowed_url, validate_local_path, validate_url,
};
pub use locale::{LanguageMode, ResolvedLanguage, detect_system_language};
pub use migrate_legacy::{import_legacy_file, legacy_imageresizerj_config_path, parse_legacy_json};
pub use native_notify::{
    NativeToastDelta, NativeToastPayload, NativeToastTone, TOAST_CLI_FLAG, ToastWindowPlacement,
    append_app_log, apply_toast_window_styles, compute_rect_anchor, compute_toast_window_placement,
    default_app_log_path, dispatch_native_toast, native_toast_position_supported,
    parse_toast_cli_args, resolve_toast_binary, take_toast_cli_args,
};
pub use notification_config::{
    AppNotificationMode, DEFAULT_TOAST_DURATION_SECS, MAX_TOAST_DURATION_SECS,
    MIN_ALERT_TOAST_DURATION_SECS, MIN_TOAST_DURATION_SECS, NotificationCategories,
    NotificationCategory, NotificationConfig, ToastCardPreset, ToastPosition, ToastSize,
    ToastTextSize, ToastTextStyle, ToastTextWrap,
};
pub use signature_store::{
    DEFAULT_STAMP_FONT_SCALE_PCT, DEFAULT_STAMP_WIDTH_RATIO, MAX_STAMP_FONT_SCALE_PCT,
    MIN_STAMP_FONT_SCALE_PCT, SIGNATURE_BUNDLE_VERSION, SIGNATURE_LIBRARY_BUNDLE_VERSION,
    SignatureBundleEntryInfo, SignatureConfig, SignatureKind, SignatureLibraryBundle,
    SignatureProfile, SignatureProfileBundle, SignatureStore, StampFields, StampTemplate,
    current_signing_timestamp, default_signed_copy_suffix,
};
pub use sys_mem::{
    BUDGET_HIGH_RAM_BYTES, BUDGET_LOW_RAM_BYTES, BUDGET_MID_RAM_BYTES, BUDGET_UNKNOWN_RAM_BYTES,
    PDF_CACHE_HIGH_RAM_BYTES, PDF_CACHE_LOW_RAM_BYTES, PDF_CACHE_MID_RAM_BYTES,
    PDF_CACHE_UNKNOWN_RAM_BYTES, PDF_MAX_SIDE_HIGH_RAM, PDF_MAX_SIDE_LOW_RAM,
    PDF_RENDERED_HIGH_RAM_BYTES, PDF_RENDERED_LOW_RAM_BYTES, detect_pdf_cache_budget_bytes,
    detect_pdf_max_interactive_side, detect_pdf_rendered_budget_bytes,
    detect_preloader_budget_bytes, parse_proc_meminfo_mib, recommended_pdf_cache_budget_bytes,
    recommended_pdf_max_interactive_side, recommended_pdf_rendered_budget_bytes,
    recommended_preloader_budget_bytes, total_memory_mib,
};
pub use system_prefs::{
    DarkVariant, SystemPrefs, SystemTheme, ThemePreference, detect_reduced_motion,
    detect_system_prefs, detect_system_theme,
};
pub use taskbar::{
    TaskbarProgress, TaskbarState, folder_position_state, normalize_progress, progress_fraction,
};
pub use trash_ops::{TrashError, move_to_trash};
pub use viewer_config::{
    ActionPlacement, AnnotateThicknessPref, AnnotateToolPref, AnnotateUnsavedBehavior,
    BackdropMode, BottomBarBlockId, BottomBarStyle, DEFAULT_ANNOTATE_COLOR,
    DEFAULT_EDGE_NAV_SIZE_PX, DEFAULT_FIXED_WINDOW_HEIGHT, DEFAULT_FIXED_WINDOW_WIDTH,
    DEFAULT_SIDEBAR_WIDTH_PX, DEFAULT_SLIDESHOW_INTERVAL_SECS, DEFAULT_TITLE_TEMPLATE,
    EdgeNavIconStyle, EdgeNavMode, EditPanelPosition, FallbackSortField, FileNavBoundaryMode,
    FilmstripThumbSize, FloatingBarOrientation, FullscreenClickNav, ImageDefaultZoom, KeymapConfig,
    KeymapPreset, MAX_BINDINGS_PER_ACTION, MAX_EDGE_NAV_SIZE_PX, MAX_FIXED_WINDOW_HEIGHT,
    MAX_FIXED_WINDOW_WIDTH, MAX_FLOATING_AUTOHIDE_SECS, MAX_SIDEBAR_WIDTH_PX, MIN_EDGE_NAV_SIZE_PX,
    MIN_FIXED_WINDOW_HEIGHT, MIN_FIXED_WINDOW_WIDTH, MIN_SIDEBAR_WIDTH_PX, PdfDefaultZoom,
    PdfModeSwitcherStyle, PdfReadingMode, PdfTextSelectMode, PdfViewMode, SidebarDefaultTab,
    SidebarDocAutoOpen, UiLayoutConfig, UiShadowLevel, ViewerConfig, WheelAction,
    WindowBehaviorMode,
};
pub use win_chrome::{ChromeHitZone, Win32Chrome, Win32ChromeMetrics};
pub use window_place::{
    DisplayBackend, MonitorWorkArea, PhysicalRect, RestoredWindowPlacement, SavedWindowPlacement,
    always_on_top_supported, capture_window_placement, detect_display_backend, query_monitors,
    restore_window_placement,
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
