//! System UI language detection (`Win32` `GetUserDefaultUILanguage` / Linux POSIX & KDE env vars).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LanguageMode {
    #[default]
    Auto,
    Ru,
    En,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ResolvedLanguage {
    Ru,
    En,
}

impl ResolvedLanguage {
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Ru => "ru",
            Self::En => "en",
        }
    }
}

impl LanguageMode {
    #[must_use]
    pub fn resolve(self) -> ResolvedLanguage {
        match self {
            Self::Auto => detect_system_language(),
            Self::Ru => ResolvedLanguage::Ru,
            Self::En => ResolvedLanguage::En,
        }
    }

    #[must_use]
    pub fn from_config_str(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "ru" => Some(Self::Ru),
            "en" => Some(Self::En),
            _ => None,
        }
    }
}

#[must_use]
pub fn parse_locale_tag(tag: &str) -> ResolvedLanguage {
    let lower = tag.trim().to_ascii_lowercase();
    if lower == "ru"
        || lower.starts_with("ru_")
        || lower.starts_with("ru-")
        || lower.starts_with("ru.")
    {
        ResolvedLanguage::Ru
    } else {
        ResolvedLanguage::En
    }
}

#[must_use]
pub fn detect_locale_from_env<F>(get_var: F) -> ResolvedLanguage
where
    F: Fn(&str) -> Option<String>,
{
    if let Some(lc_all) = get_var("LC_ALL").filter(|val| !val.trim().is_empty()) {
        return parse_locale_tag(&lc_all);
    }

    if let Some(language) = get_var("LANGUAGE")
        && let Some(first) = language
            .split(':')
            .map(str::trim)
            .find(|entry| !entry.is_empty())
    {
        return parse_locale_tag(first);
    }

    for key in ["LC_MESSAGES", "LANG"] {
        if let Some(val) = get_var(key).filter(|entry| !entry.trim().is_empty()) {
            return parse_locale_tag(&val);
        }
    }

    ResolvedLanguage::En
}

#[cfg(windows)]
#[must_use]
pub fn detect_system_language() -> ResolvedLanguage {
    // SAFETY: GetUserDefaultUILanguage takes no pointers and has no preconditions.
    let lang_id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
    if (lang_id & 0x03FF) == 0x19 {
        ResolvedLanguage::Ru
    } else {
        ResolvedLanguage::En
    }
}

#[cfg(not(windows))]
#[must_use]
pub fn detect_system_language() -> ResolvedLanguage {
    detect_locale_from_env(|key| std::env::var(key).ok())
}

#[cfg(test)]
mod tests {
    use super::{LanguageMode, ResolvedLanguage, detect_locale_from_env, parse_locale_tag};

    #[test]
    fn detect_locale_respects_kde_language_list() {
        let kde_ru = |key: &str| match key {
            "LANGUAGE" => Some("ru_RU:en_US".to_string()),
            "LANG" => Some("en_US.UTF-8".to_string()),
            _ => None,
        };
        assert_eq!(detect_locale_from_env(kde_ru), ResolvedLanguage::Ru);

        let lc_all_override = |key: &str| match key {
            "LC_ALL" => Some("C.UTF-8".to_string()),
            "LANGUAGE" => Some("ru_RU:en_US".to_string()),
            _ => None,
        };
        assert_eq!(
            detect_locale_from_env(lc_all_override),
            ResolvedLanguage::En
        );
    }

    #[test]
    fn detect_locale_falls_back_through_lc_messages_and_lang() {
        let via_messages = |key: &str| match key {
            "LC_ALL" => Some("   ".to_string()),
            "LANGUAGE" => Some(":".to_string()),
            "LC_MESSAGES" => Some("ru_RU.UTF-8".to_string()),
            "LANG" => Some("en_US.UTF-8".to_string()),
            _ => None,
        };
        assert_eq!(detect_locale_from_env(via_messages), ResolvedLanguage::Ru);

        let via_lang = |key: &str| match key {
            "LANG" => Some("ru_RU.UTF-8".to_string()),
            _ => None,
        };
        assert_eq!(detect_locale_from_env(via_lang), ResolvedLanguage::Ru);

        assert_eq!(detect_locale_from_env(|_| None), ResolvedLanguage::En);
    }

    #[test]
    fn parse_locale_tag_handles_variants_and_rejects_unrelated_prefixes() {
        assert_eq!(parse_locale_tag("ru"), ResolvedLanguage::Ru);
        assert_eq!(parse_locale_tag("ru_RU.UTF-8"), ResolvedLanguage::Ru);
        assert_eq!(parse_locale_tag("ru-RU"), ResolvedLanguage::Ru);
        assert_eq!(parse_locale_tag("RU.UTF-8"), ResolvedLanguage::Ru);
        assert_eq!(parse_locale_tag("en_US.UTF-8"), ResolvedLanguage::En);
        assert_eq!(parse_locale_tag("C.UTF-8"), ResolvedLanguage::En);
        assert_eq!(parse_locale_tag("run"), ResolvedLanguage::En);
    }

    #[test]
    fn language_mode_resolves_explicit_values_and_codes() {
        assert_eq!(LanguageMode::Ru.resolve(), ResolvedLanguage::Ru);
        assert_eq!(LanguageMode::En.resolve(), ResolvedLanguage::En);
        assert_eq!(ResolvedLanguage::Ru.code(), "ru");
        assert_eq!(ResolvedLanguage::En.code(), "en");
        assert_eq!(LanguageMode::from_config_str("RU"), Some(LanguageMode::Ru));
        assert_eq!(LanguageMode::from_config_str("fr"), None);
    }
}
