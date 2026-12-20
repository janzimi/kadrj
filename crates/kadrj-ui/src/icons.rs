//! Local 24x24 linear SVG icon registry loaded via `include_bytes!` and cached with `LazyLock`.

use std::sync::LazyLock;

use iced::widget::svg;
use iced::{Color, Length};

const SVG_SUN: &[u8] = include_bytes!("../assets/icons/sun.svg");
const SVG_MOON: &[u8] = include_bytes!("../assets/icons/moon.svg");
const SVG_MONITOR: &[u8] = include_bytes!("../assets/icons/monitor.svg");
const SVG_SETTINGS: &[u8] = include_bytes!("../assets/icons/settings.svg");
const SVG_CHECK: &[u8] = include_bytes!("../assets/icons/check.svg");
const SVG_CLOSE: &[u8] = include_bytes!("../assets/icons/close.svg");
const SVG_PLUS: &[u8] = include_bytes!("../assets/icons/plus.svg");
const SVG_MINUS: &[u8] = include_bytes!("../assets/icons/minus.svg");
const SVG_CHEVRON_DOWN: &[u8] = include_bytes!("../assets/icons/chevron-down.svg");
const SVG_CHEVRON_LEFT: &[u8] = include_bytes!("../assets/icons/chevron-left.svg");
const SVG_CHEVRON_RIGHT: &[u8] = include_bytes!("../assets/icons/chevron-right.svg");
const SVG_FOLDER_OPEN: &[u8] = include_bytes!("../assets/icons/folder-open.svg");
const SVG_IMAGE: &[u8] = include_bytes!("../assets/icons/image.svg");
const SVG_FILE_PDF: &[u8] = include_bytes!("../assets/icons/file-pdf.svg");
const SVG_ROTATE_CW: &[u8] = include_bytes!("../assets/icons/rotate-cw.svg");
const SVG_ROTATE_CCW: &[u8] = include_bytes!("../assets/icons/rotate-ccw.svg");
const SVG_CROP: &[u8] = include_bytes!("../assets/icons/crop.svg");
const SVG_ZOOM_IN: &[u8] = include_bytes!("../assets/icons/zoom-in.svg");
const SVG_ZOOM_OUT: &[u8] = include_bytes!("../assets/icons/zoom-out.svg");
const SVG_FIT_SCREEN: &[u8] = include_bytes!("../assets/icons/fit-screen.svg");
const SVG_INFO: &[u8] = include_bytes!("../assets/icons/info.svg");
const SVG_WARNING: &[u8] = include_bytes!("../assets/icons/warning.svg");
const SVG_TRASH: &[u8] = include_bytes!("../assets/icons/trash.svg");
const SVG_SLIDERS: &[u8] = include_bytes!("../assets/icons/sliders.svg");
const SVG_COPY: &[u8] = include_bytes!("../assets/icons/copy.svg");
const SVG_REFRESH: &[u8] = include_bytes!("../assets/icons/refresh.svg");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum IconName {
    Sun = 0,
    Moon,
    Monitor,
    Settings,
    Check,
    Close,
    Plus,
    Minus,
    ChevronDown,
    ChevronLeft,
    ChevronRight,
    FolderOpen,
    Image,
    FilePdf,
    RotateCw,
    RotateCcw,
    Crop,
    ZoomIn,
    ZoomOut,
    FitScreen,
    Info,
    Warning,
    Trash,
    Sliders,
    Copy,
    Refresh,
}

impl IconName {
    pub const ALL: &'static [Self] = &[
        Self::Sun,
        Self::Moon,
        Self::Monitor,
        Self::Settings,
        Self::Check,
        Self::Close,
        Self::Plus,
        Self::Minus,
        Self::ChevronDown,
        Self::ChevronLeft,
        Self::ChevronRight,
        Self::FolderOpen,
        Self::Image,
        Self::FilePdf,
        Self::RotateCw,
        Self::RotateCcw,
        Self::Crop,
        Self::ZoomIn,
        Self::ZoomOut,
        Self::FitScreen,
        Self::Info,
        Self::Warning,
        Self::Trash,
        Self::Sliders,
        Self::Copy,
        Self::Refresh,
    ];

    #[must_use]
    pub const fn svg_bytes(self) -> &'static [u8] {
        match self {
            Self::Sun => SVG_SUN,
            Self::Moon => SVG_MOON,
            Self::Monitor => SVG_MONITOR,
            Self::Settings => SVG_SETTINGS,
            Self::Check => SVG_CHECK,
            Self::Close => SVG_CLOSE,
            Self::Plus => SVG_PLUS,
            Self::Minus => SVG_MINUS,
            Self::ChevronDown => SVG_CHEVRON_DOWN,
            Self::ChevronLeft => SVG_CHEVRON_LEFT,
            Self::ChevronRight => SVG_CHEVRON_RIGHT,
            Self::FolderOpen => SVG_FOLDER_OPEN,
            Self::Image => SVG_IMAGE,
            Self::FilePdf => SVG_FILE_PDF,
            Self::RotateCw => SVG_ROTATE_CW,
            Self::RotateCcw => SVG_ROTATE_CCW,
            Self::Crop => SVG_CROP,
            Self::ZoomIn => SVG_ZOOM_IN,
            Self::ZoomOut => SVG_ZOOM_OUT,
            Self::FitScreen => SVG_FIT_SCREEN,
            Self::Info => SVG_INFO,
            Self::Warning => SVG_WARNING,
            Self::Trash => SVG_TRASH,
            Self::Sliders => SVG_SLIDERS,
            Self::Copy => SVG_COPY,
            Self::Refresh => SVG_REFRESH,
        }
    }

    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }

    #[must_use]
    pub fn handle(self) -> svg::Handle {
        ICON_HANDLES[self.index()].clone()
    }
}

static ICON_HANDLES: LazyLock<[svg::Handle; IconName::ALL.len()]> = LazyLock::new(|| {
    std::array::from_fn(|idx| svg::Handle::from_memory(IconName::ALL[idx].svg_bytes()))
});

#[must_use]
pub fn icon<'a>(name: IconName, size: f32, color: Color) -> svg::Svg<'a> {
    svg::Svg::new(name.handle())
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .style(move |_theme, _status| svg::Style { color: Some(color) })
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::IconName;

    #[test]
    fn all_builtin_icons_are_valid_unique_24x24_svgs() {
        let mut seen = HashSet::new();
        for (idx, &entry) in IconName::ALL.iter().enumerate() {
            assert_eq!(entry.index(), idx);
            let bytes = entry.svg_bytes();
            let text = std::str::from_utf8(bytes)
                .expect("icon SVG must be valid UTF-8")
                .trim();
            assert!(
                text.starts_with("<svg ") && text.ends_with("</svg>"),
                "malformed SVG wrapper for {entry:?}"
            );
            assert!(
                text.contains(r#"viewBox="0 0 24 24""#),
                "icon {entry:?} must use 24x24 viewBox"
            );
            assert!(
                text.contains(r#"stroke-width="1.75""#),
                "icon {entry:?} must use unified stroke-width 1.75"
            );
            assert!(
                seen.insert(bytes),
                "duplicate SVG payload detected for {entry:?}"
            );
            let _ = entry.handle();
        }
        assert_eq!(seen.len(), IconName::ALL.len());
    }
}