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
const SVG_MENU: &[u8] = include_bytes!("../assets/icons/menu.svg");
const SVG_PIN: &[u8] = include_bytes!("../assets/icons/pin.svg");
const SVG_MINIMIZE: &[u8] = include_bytes!("../assets/icons/minimize.svg");
const SVG_MAXIMIZE: &[u8] = include_bytes!("../assets/icons/maximize.svg");
const SVG_MORE_HORIZONTAL: &[u8] = include_bytes!("../assets/icons/more-horizontal.svg");
const SVG_SIDEBAR_LEFT: &[u8] = include_bytes!("../assets/icons/sidebar-left.svg");
const SVG_FULLSCREEN: &[u8] = include_bytes!("../assets/icons/fullscreen.svg");
const SVG_PLAY: &[u8] = include_bytes!("../assets/icons/play.svg");
const SVG_PAUSE: &[u8] = include_bytes!("../assets/icons/pause.svg");
const SVG_PRINTER: &[u8] = include_bytes!("../assets/icons/printer.svg");
const SVG_PDF_SINGLE: &[u8] = include_bytes!("../assets/icons/pdf-single.svg");
const SVG_PDF_CONTINUOUS: &[u8] = include_bytes!("../assets/icons/pdf-continuous.svg");
const SVG_PDF_SPREAD: &[u8] = include_bytes!("../assets/icons/pdf-spread.svg");
const SVG_PDF_SPREAD_CONTINUOUS: &[u8] =
    include_bytes!("../assets/icons/pdf-spread-continuous.svg");
const SVG_CHECKERBOARD: &[u8] = include_bytes!("../assets/icons/checkerboard.svg");
const SVG_FLIP_HORIZONTAL: &[u8] = include_bytes!("../assets/icons/flip-horizontal.svg");
const SVG_FULLSCREEN_EXIT: &[u8] = include_bytes!("../assets/icons/fullscreen-exit.svg");
const SVG_GRIP_VERTICAL: &[u8] = include_bytes!("../assets/icons/grip-vertical.svg");
const SVG_LAYOUT_ORIENTATION: &[u8] = include_bytes!("../assets/icons/layout-orientation.svg");
const SVG_SEARCH: &[u8] = include_bytes!("../assets/icons/search.svg");
const SVG_ARROW_LEFT: &[u8] = include_bytes!("../assets/icons/arrow-left.svg");
const SVG_ARROW_RIGHT: &[u8] = include_bytes!("../assets/icons/arrow-right.svg");
const SVG_TRIANGLE_LEFT: &[u8] = include_bytes!("../assets/icons/triangle-left.svg");
const SVG_TRIANGLE_RIGHT: &[u8] = include_bytes!("../assets/icons/triangle-right.svg");
const SVG_CHEVRONS_LEFT: &[u8] = include_bytes!("../assets/icons/chevrons-left.svg");
const SVG_CHEVRONS_RIGHT: &[u8] = include_bytes!("../assets/icons/chevrons-right.svg");
const SVG_FLIP_VERTICAL: &[u8] = include_bytes!("../assets/icons/flip-vertical.svg");
const SVG_HORIZON: &[u8] = include_bytes!("../assets/icons/horizon.svg");
const SVG_RESIZE: &[u8] = include_bytes!("../assets/icons/resize.svg");
const SVG_SAVE: &[u8] = include_bytes!("../assets/icons/save.svg");
const SVG_UNDO: &[u8] = include_bytes!("../assets/icons/undo.svg");
const SVG_REDO: &[u8] = include_bytes!("../assets/icons/redo.svg");
const SVG_ARROWS_HORIZONTAL: &[u8] = include_bytes!("../assets/icons/arrows-horizontal.svg");
const SVG_ARROWS_VERTICAL: &[u8] = include_bytes!("../assets/icons/arrows-vertical.svg");
const SVG_COMPRESS: &[u8] = include_bytes!("../assets/icons/compress.svg");
const SVG_BELL: &[u8] = include_bytes!("../assets/icons/bell.svg");
const SVG_TYPE: &[u8] = include_bytes!("../assets/icons/type.svg");
const SVG_OUTLINE: &[u8] = include_bytes!("../assets/icons/outline.svg");
const SVG_USER_ROUND_PLUS: &[u8] = include_bytes!("../assets/icons/user-round-plus.svg");
const SVG_PEN: &[u8] = include_bytes!("../assets/icons/pen.svg");
const SVG_HIGHLIGHTER: &[u8] = include_bytes!("../assets/icons/highlighter.svg");
const SVG_ERASER: &[u8] = include_bytes!("../assets/icons/eraser.svg");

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
    Menu,
    Pin,
    Minimize,
    Maximize,
    MoreHorizontal,
    SidebarLeft,
    Fullscreen,
    Play,
    Pause,
    Printer,
    PdfSingle,
    PdfContinuous,
    PdfSpread,
    PdfSpreadContinuous,
    Checkerboard,
    FlipHorizontal,
    FullscreenExit,
    GripVertical,
    LayoutOrientation,
    Search,
    ArrowLeft,
    ArrowRight,
    TriangleLeft,
    TriangleRight,
    ChevronsLeft,
    ChevronsRight,
    FlipVertical,
    Horizon,
    Resize,
    Save,
    Undo,
    Redo,
    ArrowsHorizontal,
    ArrowsVertical,
    Compress,
    Bell,
    Type,
    Outline,
    UserRoundPlus,
    Pen,
    Highlighter,
    Eraser,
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
        Self::Menu,
        Self::Pin,
        Self::Minimize,
        Self::Maximize,
        Self::MoreHorizontal,
        Self::SidebarLeft,
        Self::Fullscreen,
        Self::Play,
        Self::Pause,
        Self::Printer,
        Self::PdfSingle,
        Self::PdfContinuous,
        Self::PdfSpread,
        Self::PdfSpreadContinuous,
        Self::Checkerboard,
        Self::FlipHorizontal,
        Self::FullscreenExit,
        Self::GripVertical,
        Self::LayoutOrientation,
        Self::Search,
        Self::ArrowLeft,
        Self::ArrowRight,
        Self::TriangleLeft,
        Self::TriangleRight,
        Self::ChevronsLeft,
        Self::ChevronsRight,
        Self::FlipVertical,
        Self::Horizon,
        Self::Resize,
        Self::Save,
        Self::Undo,
        Self::Redo,
        Self::ArrowsHorizontal,
        Self::ArrowsVertical,
        Self::Compress,
        Self::Bell,
        Self::Type,
        Self::Outline,
        Self::UserRoundPlus,
        Self::Pen,
        Self::Highlighter,
        Self::Eraser,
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
            Self::Menu => SVG_MENU,
            Self::Pin => SVG_PIN,
            Self::Minimize => SVG_MINIMIZE,
            Self::Maximize => SVG_MAXIMIZE,
            Self::MoreHorizontal => SVG_MORE_HORIZONTAL,
            Self::SidebarLeft => SVG_SIDEBAR_LEFT,
            Self::Fullscreen => SVG_FULLSCREEN,
            Self::Play => SVG_PLAY,
            Self::Pause => SVG_PAUSE,
            Self::Printer => SVG_PRINTER,
            Self::PdfSingle => SVG_PDF_SINGLE,
            Self::PdfContinuous => SVG_PDF_CONTINUOUS,
            Self::PdfSpread => SVG_PDF_SPREAD,
            Self::PdfSpreadContinuous => SVG_PDF_SPREAD_CONTINUOUS,
            Self::Checkerboard => SVG_CHECKERBOARD,
            Self::FlipHorizontal => SVG_FLIP_HORIZONTAL,
            Self::FullscreenExit => SVG_FULLSCREEN_EXIT,
            Self::GripVertical => SVG_GRIP_VERTICAL,
            Self::LayoutOrientation => SVG_LAYOUT_ORIENTATION,
            Self::Search => SVG_SEARCH,
            Self::ArrowLeft => SVG_ARROW_LEFT,
            Self::ArrowRight => SVG_ARROW_RIGHT,
            Self::TriangleLeft => SVG_TRIANGLE_LEFT,
            Self::TriangleRight => SVG_TRIANGLE_RIGHT,
            Self::ChevronsLeft => SVG_CHEVRONS_LEFT,
            Self::ChevronsRight => SVG_CHEVRONS_RIGHT,
            Self::FlipVertical => SVG_FLIP_VERTICAL,
            Self::Horizon => SVG_HORIZON,
            Self::Resize => SVG_RESIZE,
            Self::Save => SVG_SAVE,
            Self::Undo => SVG_UNDO,
            Self::Redo => SVG_REDO,
            Self::ArrowsHorizontal => SVG_ARROWS_HORIZONTAL,
            Self::ArrowsVertical => SVG_ARROWS_VERTICAL,
            Self::Compress => SVG_COMPRESS,
            Self::Bell => SVG_BELL,
            Self::Type => SVG_TYPE,
            Self::Outline => SVG_OUTLINE,
            Self::UserRoundPlus => SVG_USER_ROUND_PLUS,
            Self::Pen => SVG_PEN,
            Self::Highlighter => SVG_HIGHLIGHTER,
            Self::Eraser => SVG_ERASER,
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
