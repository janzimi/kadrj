//! KadrJ desktop application entry point.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod bottom_bar;
mod compress_flow;
mod compress_panel;
mod delete_flow;
mod edit_canvas;
mod edit_flow;
mod edit_panels;
mod input;
mod notifications;
mod overlays;
mod pdf_compress_flow;
mod pdf_compress_panel;
mod pdf_export_flow;
mod pdf_export_panel;
mod pdf_sign;
mod pdf_tools;
mod progress;
mod rotate_flow;
mod settings_sections;
mod settings_view;
mod sidebars;
mod thumb_worker;
mod toast_window;
mod top_bar;
mod undo_snapshot;
mod viewer_canvas;

use std::path::PathBuf;
use std::sync::Mutex;

use iced::{Point, Size, window};
use kadrj_platform::{
    ConfigStore, DisplayBackend, FileStateStore, KadrjConfig, MonitorWorkArea, STARTUP_WAIT,
    StartupConfigLoader, WindowBehaviorMode, detect_display_backend, query_monitors,
    restore_window_placement,
};

use crate::app::{AppBoot, KadrjApp};

rust_i18n::i18n!("locales", fallback = "en");

fn parse_cli_target() -> Option<PathBuf> {
    std::env::args_os()
        .skip(1)
        .find(|arg| !arg.to_string_lossy().starts_with('-'))
        .map(PathBuf::from)
}

fn startup_window_geometry(
    config: &KadrjConfig,
    monitors: &[MonitorWorkArea],
    backend: DisplayBackend,
) -> (Size, window::Position, bool) {
    let restored = restore_window_placement(config.window_placement.as_ref(), monitors, backend);
    let restored_size = Size::new(
        restored.logical_size.0 as f32,
        restored.logical_size.1 as f32,
    );
    let restored_pos = restored
        .position
        .map_or(window::Position::Centered, |(x, y)| {
            window::Position::Specific(Point::new(x as f32, y as f32))
        });

    match config.viewer.window_behavior {
        WindowBehaviorMode::RememberLast => (restored_size, restored_pos, restored.maximized),
        WindowBehaviorMode::AutoFitImage => (restored_size, restored_pos, false),
        WindowBehaviorMode::StartMaximized => (restored_size, restored_pos, true),
        WindowBehaviorMode::FixedSize => {
            let fixed = Size::new(
                config.viewer.fixed_window_width as f32,
                config.viewer.fixed_window_height as f32,
            );
            (fixed, window::Position::Centered, false)
        }
    }
}

fn main() -> iced::Result {
    if let Some(toast_arg) = kadrj_platform::take_toast_cli_args() {
        return match toast_arg {
            Ok(payload) => toast_window::run_toast_window(payload),
            Err(_) => Ok(()),
        };
    }
    let cli_target = parse_cli_target();

    let mut loader = StartupConfigLoader::spawn();
    let states_rx = FileStateStore::spawn_load_default();
    let (config, store, pending_loader) = if let Some(report) = loader.wait_for(STARTUP_WAIT) {
        let disk_config = report.config.clone();
        let store = ConfigStore::open(disk_config.clone());
        (disk_config, Some(store), None)
    } else {
        (KadrjConfig::default(), None, Some(loader))
    };

    let monitors = query_monitors();
    let backend = detect_display_backend();
    let (initial_size, position, initial_maximized) =
        startup_window_geometry(&config, &monitors, backend);

    #[cfg(windows)]
    let decorations = false;
    #[cfg(not(windows))]
    let decorations = config.viewer.linux_system_decorations;

    let win_settings = window::Settings {
        size: initial_size,
        position,
        min_size: Some(Size::new(320.0, 240.0)),
        decorations,
        maximized: initial_maximized,
        exit_on_close_request: false,
        ..window::Settings::default()
    };

    let boot_bundle = Mutex::new(Some(AppBoot {
        config,
        store,
        pending_loader,
        states_rx,
        initial_size,
        initial_maximized,
        cli_target,
    }));

    iced::application(
        move || {
            let boot = boot_bundle
                .lock()
                .expect("boot mutex poisoned")
                .take()
                .expect("application boot closure runs once");
            KadrjApp::boot(boot)
        },
        KadrjApp::update,
        KadrjApp::view,
    )
    .title(KadrjApp::app_title)
    .theme(KadrjApp::theme)
    .subscription(KadrjApp::subscription)
    .window(win_settings)
    .run()
}

#[cfg(test)]
mod tests {
    use iced::Size;
    use kadrj_platform::{DisplayBackend, KadrjConfig, LanguageMode, WindowBehaviorMode};

    use super::startup_window_geometry;
    use crate::app::apply_locale;

    #[test]
    fn locale_switch_updates_rust_i18n_strings() {
        apply_locale(LanguageMode::En);
        assert_eq!(rust_i18n::t!("menu.file"), "File");

        apply_locale(LanguageMode::Ru);
        assert_eq!(rust_i18n::t!("menu.file"), "Файл");
    }

    #[test]
    fn startup_window_geometry_respects_behavior_modes() {
        let mut cfg = KadrjConfig::default();
        cfg.viewer.window_behavior = WindowBehaviorMode::StartMaximized;
        let (_, _, maximized) = startup_window_geometry(&cfg, &[], DisplayBackend::Standard);
        assert!(maximized);

        cfg.viewer.window_behavior = WindowBehaviorMode::FixedSize;
        cfg.viewer.fixed_window_width = 1280;
        cfg.viewer.fixed_window_height = 720;
        let (size, _, fixed_max) = startup_window_geometry(&cfg, &[], DisplayBackend::Standard);
        assert_eq!(size, Size::new(1280.0, 720.0));
        assert!(!fixed_max);

        cfg.viewer.window_behavior = WindowBehaviorMode::AutoFitImage;
        let (_, _, autofit_max) = startup_window_geometry(&cfg, &[], DisplayBackend::Standard);
        assert!(!autofit_max);
    }
}
