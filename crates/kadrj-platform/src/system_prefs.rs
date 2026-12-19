//! System appearance (Light / Dark) and reduced-motion detection across Windows and Linux KDE/GTK.

use std::env;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DarkVariant {
    #[default]
    Dark,
    Gray,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SystemTheme {
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SystemPrefs {
    pub theme: SystemTheme,
    pub reduced_motion: bool,
}

impl ThemePreference {
    #[must_use]
    pub fn resolve(self, system_theme: SystemTheme) -> SystemTheme {
        match self {
            Self::System => system_theme,
            Self::Light => SystemTheme::Light,
            Self::Dark => SystemTheme::Dark,
        }
    }

    #[must_use]
    pub fn from_config_str(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "system" => Some(Self::System),
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            _ => None,
        }
    }
}

impl DarkVariant {
    #[must_use]
    pub fn from_config_str(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "dark" => Some(Self::Dark),
            "gray" => Some(Self::Gray),
            _ => None,
        }
    }
}

fn parse_rgb_triplet(value: &str) -> Option<(u8, u8, u8)> {
    let mut parts = value.split(',').map(|part| part.trim().parse::<u8>().ok());
    let red = parts.next()??;
    let green = parts.next()??;
    let blue = parts.next()??;
    if parts.next().is_some() {
        return None;
    }
    Some((red, green, blue))
}

#[must_use]
pub fn parse_kdeglobals_theme(content: &str) -> Option<SystemTheme> {
    let clean = content.strip_prefix('\u{feff}').unwrap_or(content);
    let mut current_section = "";
    let mut bg_theme = None;
    let mut scheme_theme = None;

    for raw_line in clean.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if let Some(section) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            current_section = section.trim();
            continue;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();

        if current_section == "Colors:Window" && key == "BackgroundNormal" {
            if let Some((red, green, blue)) = parse_rgb_triplet(value) {
                let luma_scaled =
                    299 * u32::from(red) + 587 * u32::from(green) + 114 * u32::from(blue);
                bg_theme = Some(if luma_scaled < 128_000 {
                    SystemTheme::Dark
                } else {
                    SystemTheme::Light
                });
            }
        } else if current_section == "General" && key == "ColorScheme" && !value.is_empty() {
            scheme_theme = Some(if value.to_ascii_lowercase().contains("dark") {
                SystemTheme::Dark
            } else {
                SystemTheme::Light
            });
        }
    }

    bg_theme.or(scheme_theme)
}

#[must_use]
pub fn parse_gtk_theme_env(value: &str) -> Option<SystemTheme> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.ends_with(":dark") || lower.contains("dark") {
        Some(SystemTheme::Dark)
    } else {
        Some(SystemTheme::Light)
    }
}

#[must_use]
pub fn parse_kdeglobals_reduced_motion(content: &str) -> Option<bool> {
    let clean = content.strip_prefix('\u{feff}').unwrap_or(content);
    let mut current_section = "";

    for raw_line in clean.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if let Some(section) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            current_section = section.trim();
            continue;
        }
        if current_section != "KDE" {
            continue;
        }
        if let Some((key, value)) = trimmed.split_once('=')
            && key.trim() == "AnimationDurationFactor"
            && let Ok(factor) = value.trim().parse::<f32>()
            && factor.is_finite()
        {
            return Some(factor <= 0.0);
        }
    }

    None
}

#[must_use]
pub fn parse_gtk_ini_reduced_motion(content: &str) -> Option<bool> {
    let clean = content.strip_prefix('\u{feff}').unwrap_or(content);
    let mut current_section = "";

    for raw_line in clean.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if let Some(section) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            current_section = section.trim();
            continue;
        }
        if current_section != "Settings" {
            continue;
        }
        if let Some((key, value)) = trimmed.split_once('=')
            && key.trim() == "gtk-enable-animations"
        {
            match value.trim().to_ascii_lowercase().as_str() {
                "0" | "false" | "no" => return Some(true),
                "1" | "true" | "yes" => return Some(false),
                _ => {}
            }
        }
    }

    None
}

fn parse_env_reduced_motion_override(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" => Some(true),
        "0" | "false" | "no" => Some(false),
        _ => None,
    }
}

#[cfg(not(windows))]
fn linux_config_home() -> Option<std::path::PathBuf> {
    if let Some(xdg) = env::var_os("XDG_CONFIG_HOME").filter(|val| !val.is_empty()) {
        return Some(std::path::PathBuf::from(xdg));
    }
    env::var_os("HOME")
        .filter(|val| !val.is_empty())
        .map(|home| std::path::PathBuf::from(home).join(".config"))
}

#[cfg(windows)]
#[must_use]
pub fn detect_system_theme() -> SystemTheme {
    use std::ffi::c_void;

    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::core::w;

    let mut apps_use_light_theme: u32 = 1;
    let mut data_size: u32 = size_of::<u32>() as u32;

    // SAFETY: Output pointers point to valid, aligned stack locals with matching byte length.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut apps_use_light_theme).cast::<c_void>()),
            Some(&raw mut data_size),
        )
    };

    if status == ERROR_SUCCESS && apps_use_light_theme == 0 {
        SystemTheme::Dark
    } else {
        SystemTheme::Light
    }
}

#[cfg(not(windows))]
#[must_use]
pub fn detect_system_theme() -> SystemTheme {
    if let Some(config_home) = linux_config_home()
        && let Ok(content) = std::fs::read_to_string(config_home.join("kdeglobals"))
        && let Some(theme) = parse_kdeglobals_theme(&content)
    {
        return theme;
    }

    if let Ok(gtk_theme) = env::var("GTK_THEME")
        && let Some(theme) = parse_gtk_theme_env(&gtk_theme)
    {
        return theme;
    }

    SystemTheme::Light
}

#[cfg(windows)]
fn detect_os_reduced_motion() -> bool {
    use std::ffi::c_void;

    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };

    let mut animations_enabled: i32 = 1;

    // SAFETY: pvparam points to a valid 32-bit BOOL-compatible stack local for SPI_GETCLIENTAREAANIMATION.
    let res = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut animations_enabled).cast::<c_void>()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };

    res.is_ok() && animations_enabled == 0
}

#[cfg(not(windows))]
fn detect_os_reduced_motion() -> bool {
    if let Some(config_home) = linux_config_home() {
        if let Ok(content) = std::fs::read_to_string(config_home.join("kdeglobals"))
            && let Some(reduced) = parse_kdeglobals_reduced_motion(&content)
        {
            return reduced;
        }
        for rel in ["gtk-4.0/settings.ini", "gtk-3.0/settings.ini"] {
            if let Ok(content) = std::fs::read_to_string(config_home.join(rel))
                && let Some(reduced) = parse_gtk_ini_reduced_motion(&content)
            {
                return reduced;
            }
        }
    }

    false
}

#[must_use]
pub fn detect_reduced_motion() -> bool {
    if let Ok(override_val) = env::var("KADRJ_REDUCED_MOTION")
        && let Some(parsed) = parse_env_reduced_motion_override(&override_val)
    {
        return parsed;
    }

    detect_os_reduced_motion()
}

#[must_use]
pub fn detect_system_prefs() -> SystemPrefs {
    SystemPrefs {
        theme: detect_system_theme(),
        reduced_motion: detect_reduced_motion(),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DarkVariant, SystemTheme, ThemePreference, parse_gtk_ini_reduced_motion,
        parse_gtk_theme_env, parse_kdeglobals_reduced_motion, parse_kdeglobals_theme,
    };

    #[test]
    fn parse_kdeglobals_theme_prefers_window_background_luma() {
        let dark_cfg = "\
[Colors:Window]
BackgroundNormal=30,34,42

[General]
ColorScheme=CustomSlate
";
        assert_eq!(parse_kdeglobals_theme(dark_cfg), Some(SystemTheme::Dark));

        let light_cfg = "\
[Colors:Window]
BackgroundNormal=239,240,241

[General]
ColorScheme=BreezeLight
";
        assert_eq!(parse_kdeglobals_theme(light_cfg), Some(SystemTheme::Light));
    }

    #[test]
    fn parse_kdeglobals_theme_falls_back_to_color_scheme_name() {
        let scheme_only = "\
[General]
ColorScheme=BreezeDark
";
        assert_eq!(parse_kdeglobals_theme(scheme_only), Some(SystemTheme::Dark));

        let light_scheme = "\
[General]
ColorScheme=BreezeClassic
";
        assert_eq!(
            parse_kdeglobals_theme(light_scheme),
            Some(SystemTheme::Light)
        );
        assert_eq!(parse_kdeglobals_theme("[General]\n"), None);
    }

    #[test]
    fn parse_gtk_theme_env_detects_dark_suffix_and_name() {
        assert_eq!(parse_gtk_theme_env("Adwaita:dark"), Some(SystemTheme::Dark));
        assert_eq!(parse_gtk_theme_env("Breeze-Dark"), Some(SystemTheme::Dark));
        assert_eq!(parse_gtk_theme_env("Adwaita"), Some(SystemTheme::Light));
        assert_eq!(parse_gtk_theme_env("   "), None);
    }

    #[test]
    fn parse_kdeglobals_reduced_motion_handles_zero_and_positive_factors() {
        let instant = "\
[KDE]
AnimationDurationFactor=0
";
        assert_eq!(parse_kdeglobals_reduced_motion(instant), Some(true));

        let smooth = "\
[KDE]
AnimationDurationFactor=0.5
";
        assert_eq!(parse_kdeglobals_reduced_motion(smooth), Some(false));
        assert_eq!(parse_kdeglobals_reduced_motion("[General]\n"), None);
    }

    #[test]
    fn parse_gtk_ini_reduced_motion_reads_settings_section() {
        let disabled = "\
[Settings]
gtk-enable-animations=0
";
        assert_eq!(parse_gtk_ini_reduced_motion(disabled), Some(true));

        let enabled = "\
[Settings]
gtk-enable-animations=true
";
        assert_eq!(parse_gtk_ini_reduced_motion(enabled), Some(false));
    }

    #[test]
    fn theme_preference_resolves_and_parses_config_strings() {
        assert_eq!(
            ThemePreference::System.resolve(SystemTheme::Dark),
            SystemTheme::Dark
        );
        assert_eq!(
            ThemePreference::Light.resolve(SystemTheme::Dark),
            SystemTheme::Light
        );
        assert_eq!(
            ThemePreference::Dark.resolve(SystemTheme::Light),
            SystemTheme::Dark
        );
        assert_eq!(
            ThemePreference::from_config_str("DARK"),
            Some(ThemePreference::Dark)
        );
        assert_eq!(ThemePreference::from_config_str("sepia"), None);
        assert_eq!(
            DarkVariant::from_config_str("gray"),
            Some(DarkVariant::Gray)
        );
        assert_eq!(DarkVariant::from_config_str("oled"), None);
    }
}
