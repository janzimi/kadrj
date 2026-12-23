//! Main KadrJ application state, non-blocking startup (`Window -> Image -> Navigation`),
//! worker polling, input dispatch, and window lifecycle.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use iced::alignment::{Horizontal, Vertical};
use iced::widget::image::{Allocation, Handle as ImageHandle, allocate as allocate_image};
use iced::widget::scrollable::{AbsoluteOffset, Viewport as ScrollViewport};
use iced::widget::{Canvas, Row, Space, column, container, operation, stack, text};
use iced::{
    Background, Border, Element, Event, Length, Padding, Point, Size, Subscription, Task, Theme,
    keyboard, time, window,
};
use kadrj_pdf::{
    DEFAULT_THUMB_WIDTH, MAX_REGION_DIM, PdfCacheEvent, PdfDocumentInfo, PdfDocumentLayout,
    PdfPageCache, PdfPageMetric, PdfRegionKey, PdfRenderKey, WIDTH_BUCKET_STEP, build_layout,
    spread_step_target,
};
use kadrj_platform::{
    ActionPlacement, BackdropMode, BottomBarStyle, ClipboardRgba, ConfigStore,
    DEFAULT_TITLE_TEMPLATE, DarkVariant, DisplayBackend, EdgeNavIconStyle, EdgeNavMode,
    FallbackSortField, FileManagerSort, FilmstripThumbSize, FloatingBarOrientation,
    FullscreenClickNav, KadrjConfig, KeymapConfig, KeymapPreset, LanguageMode, MAX_EDGE_NAV_SIZE_PX,
    MAX_SIDEBAR_WIDTH_PX, MIN_EDGE_NAV_SIZE_PX, MIN_SIDEBAR_WIDTH_PX, PdfViewMode, PhysicalRect,
    SidebarDefaultTab, StartupConfigLoader, SystemPrefs, SystemTheme, TaskbarProgress, TaskbarState,
    ThemePreference, WheelAction, Win32Chrome, always_on_top_supported, capture_window_placement,
    copy_rgba_image, copy_text, detect_display_backend, detect_preloader_budget_bytes,
    detect_system_prefs, folder_position_state, move_to_trash, open_allowed_url, open_local_path,
    paste_rgba_image, query_folder_sort_async,
};
use kadrj_ui::{
    ACCENT_PRESETS, ButtonTone, DEFAULT_ACCENT, IconName, MAX_UI_SCALE_PERCENT,
    MIN_UI_SCALE_PERCENT, ThemePalette, ThemeVariant, ToastTone, UiTheme, UiTokens, action_button,
    icon, toast_card,
};
use kadrj_viewer::{
    ActionId, Binding, CatalogSort, DEFAULT_SVG_MAX_RENDER_SIDE, DEFAULT_ZOOM_STEP, DecodedMedia,
    FolderCatalog, FolderWatcher, ImageFitter, InputMode, Keymap, MediaKind, MediaProperties,
    MouseButton, MouseInput, PhysicalKey, PreloadOutcome, Preloader, QatActionId, ReservedSpace,
    RgbaFrame, SizeUnits, TargetPage, TitleContext, TitleToken, ToolActionId, ViewportSize,
    WatchEvent, classify_path, decode_image_path, format_label_from_path, format_title,
    read_properties, reorder_tool_action, reset_bottom_bar_layout, set_action_placement,
    toggle_qat_action, toggle_token,
};
use rust_i18n::t;

use crate::bottom_bar::{view_bottom_bar, view_edit_ui_banner, view_fullscreen_capsule};
use crate::input::{map_modifiers, map_physical_key};
use crate::overlays::{view_active_popover, view_edge_nav_buttons, view_floating_toolbar};
use crate::settings_sections::parse_hex_accent;
use crate::settings_view::{
    SettingsTab, reset_tab_defaults, view_reset_all_confirm_dialog, view_settings_overlay,
};
use crate::sidebars::{
    filmstrip_item_span, filmstrip_scroll_id, view_left_filmstrip, view_properties_panel,
};
use crate::thumb_worker::{FileThumbWorker, MAX_FILE_THUMB_SIDE, downscale_rgba};
use crate::top_bar::{top_bar_chrome_metrics, view_top_bar};
use crate::viewer_canvas::{
    CanvasContent, CanvasEvent, EdgeHoverZone, PDF_VIEWPORT_PADDING, PdfDrawData, ViewTransform,
    ViewerCanvas, pdf_layout_origin, transform_rgba_frame,
};

const POLL_TICK_MS: u64 = 16;
const ACTIVE_POLL_MS: u64 = 33;
const IDLE_WATCHER_POLL_MS: u64 = 500;
const PDF_ZOOM_DEBOUNCE_MS: u64 = 180;
const PDF_INTERACTIVE_MAX_SIDE: u32 = 1920;
const PDF_REGION_DEBOUNCE_MS: u64 = 90;
const PDF_REGION_SUPERSAMPLE: f32 = 1.5;
const PDF_REGION_OVERSCAN_PX: f32 = 96.0;
const PDF_WHEEL_LINE_PX: f32 = 120.0;
const PDF_KEY_SCROLL_PX: f32 = 120.0;
const PDF_TOUCHPAD_GAIN: f32 = if cfg!(target_os = "linux") { 3.0 } else { 1.0 };
const SVG_RERENDER_DEBOUNCE_MS: u64 = 60;
const SVG_SUPERSAMPLE: f32 = 1.5;
const SVG_OVERSCAN_PX: f32 = 96.0;
const TIFF_THUMB_WINDOW_RADIUS: usize = 5;
const TIFF_THUMB_MAX_BATCH: usize = 14;
const WHEEL_PAGE_ACCUM_RESET_MS: u64 = 350;
const PDF_RESERVED: ReservedSpace = ReservedSpace::new(20.0, 20.0, 20.0, 20.0);
const FULLSCREEN_HIDE_SECS: u64 = 2;
const OSD_VISIBLE_MS: u64 = 1200;
const TOAST_VISIBLE_SECS: u64 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopoverKind {
    File,
    Qat,
    Zoom,
    More,
    Context,
    Help,
    SlideshowInterval,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilmstripTab {
    Pages,
    Files,
}

#[derive(Debug, Clone)]
pub enum Message {
    BootstrapTarget(Option<PathBuf>),
    WindowIdReady(Option<window::Id>),
    Tick(Instant),
    GlobalEvent(Event),
    Canvas(CanvasEvent),
    OpenFileDialog,
    FileDialogPicked(Option<PathBuf>),
    TriggerAction(ActionId),
    SelectCatalogIndex(usize),
    SelectPage(usize),
    PageInputChanged(String),
    PageInputSubmit,
    SetZoomPercent(u32),
    SetPdfViewMode(PdfViewMode),
    TogglePdfCoverSeparate,
    CycleBackdrop,
    ToggleFilmstrip,
    SetFilmstripTab(FilmstripTab),
    ToggleProperties,
    ToggleAlwaysOnTop,
    ToggleFullscreen,
    ToggleInlineMenu,
    OpenPopover(PopoverKind),
    CloseOverlays,
    ToggleEditUiMode,
    ResetBottomBarLayout,
    SetBottomBarStyle(BottomBarStyle),
    ToggleQat(QatActionId),
    SetActionPlacement(ToolActionId, ActionPlacement),
    MatrixDragStart(ToolActionId),
    MatrixDragOver(ToolActionId),
    ToggleFloatingToolbar,
    ToggleFloatingOrientation,
    SetFloatingOrientation(FloatingBarOrientation),
    RunToolAction(ToolActionId),
    ToggleSlideshow,
    SetSlideshowInterval(u16),
    CopyFilePath,
    OpenContainingFolder,
    WindowDrag,
    WindowMinimize,
    WindowToggleMaximize,
    WindowClose,
    DismissToast,
    OpenSettings,
    OpenSettingsTab(SettingsTab),
    CloseSettings,
    SelectSettingsTab(SettingsTab),
    SettingsSearchChanged(String),
    ResetSettingsTab(SettingsTab),
    SetLanguage(LanguageMode),
    ToggleAutoFitWindow,
    ToggleSingleInstance,
    ToggleLinuxDecorations,
    ToggleTaskbarProgress,
    ToggleFollowFmSort,
    SetFallbackSortField(FallbackSortField),
    ToggleFallbackSortDesc,
    ToggleLoopFolder,
    SetSlideshowIntervalInput(String),
    ToggleSlideshowLoop,
    OpenResetAllConfirm,
    CancelResetAllConfirm,
    ConfirmResetAllSettings,
    SetThemePreference(ThemePreference),
    SetDarkVariant(DarkVariant),
    SetAccentColor(Option<String>),
    ToggleAccentPicker,
    SettingsAccentHexChanged(String),
    SetBackgroundTint(u8),
    SetUiScalePercent(u16),
    SetBackdropMode(BackdropMode),
    ToggleTitleToken(TitleToken),
    SetTitleTemplate(String),
    ResetTitleTemplate,
    ToggleShowLeftFilmstrip,
    ToggleAutoOpenMultipageSidebar,
    SetSidebarWidth(u16),
    SetSidebarThumbSize(FilmstripThumbSize),
    ToggleSidebarShowLabels,
    ToggleSidebarAutoScroll,
    SetSidebarMultipageTab(SidebarDefaultTab),
    SetEdgeNavMode(EdgeNavMode),
    ToggleEdgeNavBackdrop,
    ToggleEdgeNavShadow,
    SetEdgeNavIconStyle(EdgeNavIconStyle),
    SetEdgeNavSize(u16),
    SetWheelImage(WheelAction),
    SetCtrlWheelImage(WheelAction),
    SetWheelPdf(WheelAction),
    SetCtrlWheelPdf(WheelAction),
    SetFullscreenClickNav(FullscreenClickNav),
    SetKeymapPreset(KeymapPreset),
    ResetKeymapDefaults,
    OpenExternalUrl(&'static str),
    OpenConfigFolder,
    CycleTheme,
    CycleAccentColor,
    ToggleTopPin,
    ToggleTopThemeToggle,
    ToggleTopAccentCycle,
    ShowPlannedFeature(&'static str),
    FilmstripScrolled(ScrollViewport),
    TiffPageDecoded {
        generation: u64,
        page_index: usize,
        frame: Result<RgbaFrame, String>,
    },
    SvgRerendered {
        generation: u64,
        region_uv: [f32; 4],
        frame: Result<RgbaFrame, String>,
    },
    SvgOverlayAllocated {
        generation: u64,
        region_uv: [f32; 4],
        handle: ImageHandle,
        allocation: Option<Allocation>,
    },
    PdfPageAllocated {
        generation: u64,
        key: PdfRenderKey,
        handle: ImageHandle,
        allocation: Option<Allocation>,
    },
    PdfRegionAllocated {
        generation: u64,
        key: PdfRegionKey,
        handle: ImageHandle,
        allocation: Option<Allocation>,
    },
    PropertiesLoaded {
        generation: u64,
        props: Option<MediaProperties>,
    },
}

struct BgScanResult {
    catalog: FolderCatalog,
}

struct ActiveToast {
    tone: ToastTone,
    title: String,
    body: Option<String>,
    created_at: Instant,
}

pub(crate) struct SvgOverlay {
    pub(crate) handle: ImageHandle,
    pub(crate) region_uv: [f32; 4],
    _allocation: Option<Allocation>,
}

pub struct KadrjApp {
    pub(crate) window_id: Option<window::Id>,
    pub(crate) backend: DisplayBackend,
    pub(crate) pending_loader: Option<StartupConfigLoader>,
    pub(crate) store: Option<ConfigStore>,
    pub(crate) user_modified: bool,
    pub(crate) config: KadrjConfig,
    pub(crate) system_prefs: SystemPrefs,
    pub(crate) keymap: Keymap,
    pub(crate) taskbar: TaskbarProgress,

    pub(crate) catalog: FolderCatalog,
    catalog_rx: Option<mpsc::Receiver<BgScanResult>>,
    pub(crate) fm_sort_rx: Option<mpsc::Receiver<Option<FileManagerSort>>>,
    pub(crate) watcher: Option<FolderWatcher>,
    pub(crate) preloader: Preloader<DecodedMedia>,
    pub(crate) pdf_cache: PdfPageCache,
    pub(crate) file_thumb_worker: FileThumbWorker,
    pub(crate) file_thumb_generation: u64,
    pub(crate) file_thumbs: HashMap<PathBuf, ImageHandle>,
    pub(crate) tiff_thumbs: HashMap<usize, ImageHandle>,

    pub(crate) active_path: Option<PathBuf>,
    pub(crate) active_media: Option<Arc<DecodedMedia>>,
    pub(crate) active_handle: Option<ImageHandle>,
    pub(crate) source_rgba: Option<RgbaFrame>,
    pub(crate) active_rgba: Option<RgbaFrame>,
    pub(crate) view_transform: ViewTransform,
    pub(crate) active_properties: Option<MediaProperties>,
    pub(crate) media_generation: u64,
    pub(crate) load_error: Option<String>,
    pub(crate) is_loading: bool,

    pub(crate) current_page: usize,
    pub(crate) pending_target_page: TargetPage,
    pub(crate) anim_frame_index: usize,
    pub(crate) anim_paused: bool,
    pub(crate) anim_last_step: Instant,
    pub(crate) svg_overlay: Option<SvgOverlay>,
    pub(crate) svg_last_region: Option<([i32; 4], u32, u32)>,
    pub(crate) svg_debounce: Option<Instant>,

    pub(crate) pdf_generation: u64,
    pub(crate) pdf_info: Option<PdfDocumentInfo>,
    pub(crate) pdf_layout: Option<PdfDocumentLayout>,
    pub(crate) pdf_rendered: HashMap<usize, ImageHandle>,
    pub(crate) pdf_rendered_allocs: HashMap<usize, Allocation>,
    pub(crate) pdf_rendered_widths: HashMap<usize, u32>,
    pub(crate) pdf_allocating: HashSet<PdfRenderKey>,
    pub(crate) pdf_regions: HashMap<usize, (ImageHandle, [f32; 4])>,
    pub(crate) pdf_region_allocs: HashMap<usize, Allocation>,
    pub(crate) pdf_last_region_request: Vec<PdfRegionKey>,
    pub(crate) pdf_region_allocating: HashSet<PdfRegionKey>,
    pub(crate) pdf_thumbs: HashMap<usize, ImageHandle>,
    pub(crate) pdf_last_request: Vec<PdfRenderKey>,
    pub(crate) pdf_zoom_debounce: Option<Instant>,
    pub(crate) pdf_region_debounce: Option<Instant>,
    pub(crate) pdf_wheel_accum: (f32, Instant),
    pub(crate) pdf_scroll_x: f32,
    pub(crate) pdf_scroll_y: f32,

    pub(crate) fitter: ImageFitter,
    pub(crate) viewport_size: ViewportSize,
    pub(crate) window_pos: (i32, i32),
    pub(crate) window_size: Size,
    pub(crate) window_maximized: bool,
    pub(crate) win_chrome: Win32Chrome,
    pub(crate) win_max_hovered: bool,
    pub(crate) fullscreen: bool,
    pub(crate) fullscreen_bar_visible: bool,
    pub(crate) last_pointer_move: Instant,
    pub(crate) drop_hovered: bool,

    pub(crate) slideshow_playing: bool,
    pub(crate) slideshow_elapsed: f32,
    pub(crate) last_tick: Instant,

    pub(crate) inline_menu_open: bool,
    pub(crate) active_popover: Option<PopoverKind>,
    pub(crate) edit_ui_mode: bool,
    pub(crate) matrix_drag_action: Option<ToolActionId>,
    pub(crate) settings_open: bool,
    pub(crate) settings_tab: SettingsTab,
    pub(crate) settings_search: String,
    pub(crate) settings_accent_hex: String,
    pub(crate) settings_accent_picker_open: bool,
    pub(crate) settings_reset_confirm: bool,
    pub(crate) filmstrip_visible: bool,
    pub(crate) filmstrip_tab: FilmstripTab,
    pub(crate) filmstrip_scroll_state: Option<(f32, f32)>,
    pub(crate) filmstrip_last_revealed: Option<(bool, usize)>,
    pub(crate) page_input_value: String,
    pub(crate) last_canvas_window_cursor: Option<Point>,
    pub(crate) context_menu_pos: Option<Point>,
    pub(crate) edge_nav_hover: EdgeHoverZone,

    pub(crate) held_modifiers: kadrj_viewer::Modifiers,
    pub(crate) space_held: bool,
    pub(crate) osd_message: Option<(String, Instant)>,
    toast: Option<ActiveToast>,
}

pub fn apply_locale(mode: LanguageMode) {
    rust_i18n::set_locale(mode.resolve().code());
}

impl KadrjApp {
    pub fn boot(
        initial_config: KadrjConfig,
        store: Option<ConfigStore>,
        pending_loader: Option<StartupConfigLoader>,
        initial_size: Size,
        cli_target: Option<PathBuf>,
    ) -> (Self, Task<Message>) {
        let system_prefs = detect_system_prefs();
        let backend = detect_display_backend();
        apply_locale(initial_config.language);

        let keymap = Keymap::from_config(&initial_config.keymap, &initial_config.viewer);
        let budget = detect_preloader_budget_bytes();
        let preloader = Preloader::spawn(budget, |path| {
            decode_image_path(path).map_err(|err| err.to_string())
        });
        let pdf_cache = PdfPageCache::spawn(budget);
        let taskbar = TaskbarProgress::new(initial_config.viewer.taskbar_progress);
        let initial_filmstrip = initial_config.ui_layout.show_left_filmstrip;
        let initial_accent_hex = initial_config
            .accent_color
            .clone()
            .unwrap_or_else(|| DEFAULT_ACCENT.to_hex());
        let now = Instant::now();

        let app = Self {
            window_id: None,
            backend,
            pending_loader,
            store,
            user_modified: false,
            config: initial_config,
            system_prefs,
            keymap,
            taskbar,
            catalog: FolderCatalog::default(),
            catalog_rx: None,
            fm_sort_rx: None,
            watcher: None,
            preloader,
            pdf_cache,
            file_thumb_worker: FileThumbWorker::spawn(),
            file_thumb_generation: 0,
            file_thumbs: HashMap::new(),
            tiff_thumbs: HashMap::new(),
            active_path: None,
            active_media: None,
            active_handle: None,
            source_rgba: None,
            active_rgba: None,
            view_transform: ViewTransform::IDENTITY,
            active_properties: None,
            media_generation: 0,
            load_error: None,
            is_loading: false,
            current_page: 0,
            pending_target_page: TargetPage::First,
            anim_frame_index: 0,
            anim_paused: false,
            anim_last_step: now,
            svg_overlay: None,
            svg_last_region: None,
            svg_debounce: None,
            pdf_generation: 0,
            pdf_info: None,
            pdf_layout: None,
            pdf_rendered: HashMap::new(),
            pdf_rendered_allocs: HashMap::new(),
            pdf_rendered_widths: HashMap::new(),
            pdf_allocating: HashSet::new(),
            pdf_regions: HashMap::new(),
            pdf_region_allocs: HashMap::new(),
            pdf_last_region_request: Vec::new(),
            pdf_region_allocating: HashSet::new(),
            pdf_thumbs: HashMap::new(),
            pdf_last_request: Vec::new(),
            pdf_zoom_debounce: None,
            pdf_region_debounce: None,
            pdf_wheel_accum: (0.0, now),
            pdf_scroll_x: 0.0,
            pdf_scroll_y: 0.0,
            fitter: ImageFitter::default(),
            viewport_size: ViewportSize::new(
                f64::from(initial_size.width),
                f64::from(initial_size.height),
            ),
            window_pos: (0, 0),
            window_size: initial_size,
            window_maximized: false,
            win_chrome: Win32Chrome::new(),
            win_max_hovered: false,
            fullscreen: false,
            fullscreen_bar_visible: true,
            last_pointer_move: now,
            drop_hovered: false,
            slideshow_playing: false,
            slideshow_elapsed: 0.0,
            last_tick: now,
            inline_menu_open: false,
            active_popover: None,
            edit_ui_mode: false,
            matrix_drag_action: None,
            settings_open: false,
            settings_tab: SettingsTab::General,
            settings_search: String::new(),
            settings_accent_hex: initial_accent_hex,
            settings_accent_picker_open: false,
            settings_reset_confirm: false,
            filmstrip_visible: initial_filmstrip,
            filmstrip_tab: FilmstripTab::Files,
            filmstrip_scroll_state: None,
            filmstrip_last_revealed: None,
            page_input_value: "1".to_string(),
            last_canvas_window_cursor: None,
            context_menu_pos: None,
            edge_nav_hover: EdgeHoverZone::None,
            held_modifiers: kadrj_viewer::Modifiers::NONE,
            space_held: false,
            osd_message: None,
            toast: None,
        };

        let init_tasks = Task::batch([
            window::oldest().map(Message::WindowIdReady),
            Task::done(Message::BootstrapTarget(cli_target)),
        ]);

        (app, init_tasks)
    }

    pub fn app_title(&self) -> String {
        if let Some(path) = &self.active_path
            && let Some(name) = path.file_name()
        {
            return format!("{} — KadrJ", name.to_string_lossy());
        }
        t!("app.name").into_owned()
    }

    pub fn resolved_variant(&self) -> ThemeVariant {
        match self.config.theme.resolve(self.system_prefs.theme) {
            SystemTheme::Light => ThemeVariant::Light,
            SystemTheme::Dark => match self.config.dark_variant {
                DarkVariant::Dark => ThemeVariant::Dark,
                DarkVariant::Gray => ThemeVariant::Gray,
            },
        }
    }

    pub fn ui_theme(&self) -> UiTheme {
        let palette = ThemePalette::from_hex(
            self.resolved_variant(),
            self.config.accent_color.as_deref(),
            self.config.background_tint,
        );
        let tokens = UiTokens::new(
            self.config.ui_scale_percent,
            self.system_prefs.reduced_motion,
        );
        UiTheme::new(palette, tokens)
    }

    pub fn theme(&self) -> Theme {
        let palette = self.ui_theme().palette.to_iced_palette();
        Theme::custom("KadrJ".to_string(), palette)
    }

    fn is_animation_playing(&self) -> bool {
        !self.anim_paused
            && self.active_media.as_ref().is_some_and(|media| {
                matches!(
                    media.as_ref(),
                    DecodedMedia::Animated(anim) if anim.frames.len() > 1
                )
            })
    }

    fn poll_interval_ms(&self) -> Option<u64> {
        if self.is_animation_playing() || self.slideshow_playing {
            return Some(POLL_TICK_MS);
        }
        let has_fast_work = self.is_loading
            || self.pending_loader.is_some()
            || self.catalog_rx.is_some()
            || self.fm_sort_rx.is_some()
            || self.pdf_zoom_debounce.is_some()
            || self.pdf_region_debounce.is_some()
            || self.svg_debounce.is_some()
            || self.osd_message.is_some()
            || self.toast.is_some()
            || (self.fullscreen && self.fullscreen_bar_visible)
            || self.pdf_cache.has_pending_work()
            || self.file_thumb_worker.has_pending_work();
        if has_fast_work {
            return Some(ACTIVE_POLL_MS);
        }
        self.watcher.is_some().then_some(IDLE_WATCHER_POLL_MS)
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let events = iced::event::listen_with(|event, status, _id| match event {
            Event::Window(
                window::Event::Resized(_)
                | window::Event::Moved(_)
                | window::Event::FileHovered(_)
                | window::Event::FilesHoveredLeft
                | window::Event::FileDropped(_)
                | window::Event::CloseRequested,
            )
            | Event::Mouse(
                iced::mouse::Event::CursorLeft
                    | iced::mouse::Event::ButtonReleased(iced::mouse::Button::Left),
            )
            | Event::Keyboard(
                keyboard::Event::ModifiersChanged(_) | keyboard::Event::KeyReleased { .. },
            ) => Some(Message::GlobalEvent(event)),
            Event::Keyboard(keyboard::Event::KeyPressed { .. })
                if status != iced::event::Status::Captured =>
            {
                Some(Message::GlobalEvent(event))
            }
            _ => None,
        });
        if let Some(interval_ms) = self.poll_interval_ms() {
            let ticker = time::every(Duration::from_millis(interval_ms)).map(Message::Tick);
            Subscription::batch([events, ticker])
        } else {
            events
        }
    }

    pub(crate) fn persist(&mut self) {
        self.user_modified = true;
        if self.store.is_none() {
            if let Some(mut loader) = self.pending_loader.take() {
                let _ = loader.wait_blocking();
            }
            self.store = Some(ConfigStore::open(self.config.clone()));
        }
        if let Some(store) = &self.store {
            let _ = store.schedule_save(self.config.clone());
        }
    }

    pub(crate) fn is_pdf_active(&self) -> bool {
        self.pdf_info.is_some()
            || self
                .active_path
                .as_deref()
                .is_some_and(|p| classify_path(p) == Some(MediaKind::Pdf))
    }

    pub(crate) fn is_multipage_active(&self) -> bool {
        self.total_pages() > 1
    }

    pub(crate) fn active_reserved_space(&self) -> ReservedSpace {
        if self.is_pdf_active() {
            PDF_RESERVED
        } else {
            ReservedSpace::default()
        }
    }

    pub(crate) fn total_pages(&self) -> usize {
        if let Some(info) = &self.pdf_info {
            return info.page_count.max(1);
        }
        if let Some(media) = &self.active_media {
            return media.page_count().max(1);
        }
        1
    }

    pub(crate) fn active_input_mode(&self) -> InputMode {
        if self.fullscreen {
            InputMode::Fullscreen
        } else if self.is_pdf_active() {
            InputMode::Pdf
        } else {
            InputMode::Viewer
        }
    }

    pub(crate) fn size_units(&self) -> SizeUnits {
        match self.config.resolved_language() {
            kadrj_platform::ResolvedLanguage::Ru => SizeUnits::RU,
            kadrj_platform::ResolvedLanguage::En => SizeUnits::EN,
        }
    }

    pub(crate) fn header_tech_info(&self) -> String {
        let Some(path) = &self.active_path else {
            return String::new();
        };
        let filename = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let folder_name = path
            .parent()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned());
        let dimensions = if let Some(info) = &self.pdf_info {
            info.pages.get(self.current_page).map(|p| {
                let (w, h) = p.logical_size_at_zoom(1.0);
                (w.round() as u32, h.round() as u32)
            })
        } else {
            self.active_media
                .as_ref()
                .map(|m| m.dimensions())
                .or_else(|| self.active_rgba.as_ref().map(|f| (f.width, f.height)))
        };
        let size_bytes = self
            .active_properties
            .as_ref()
            .map(|p| p.size_bytes)
            .or_else(|| self.catalog.current().map(|e| e.size_bytes));
        let zoom_percent = Some(
            self.fitter
                .zoom_percent(self.viewport_size, self.active_reserved_space()),
        );
        let total_pages = self.total_pages();
        let ctx = TitleContext {
            filename,
            index: self.catalog.current_index(),
            total: (!self.catalog.is_empty()).then_some(self.catalog.len()),
            dimensions,
            size_bytes,
            zoom_percent,
            page: (total_pages > 1).then_some((self.current_page, total_pages)),
            folder_name,
            format_label: format_label_from_path(path),
        };
        format_title(&self.config.viewer.title_template, &ctx, self.size_units())
    }

    pub(crate) fn show_toast(
        &mut self,
        tone: ToastTone,
        title: impl Into<String>,
        body: Option<String>,
    ) {
        self.toast = Some(ActiveToast {
            tone,
            title: title.into(),
            body,
            created_at: Instant::now(),
        });
    }

    pub(crate) fn show_osd(&mut self, text_msg: impl Into<String>) {
        self.osd_message = Some((text_msg.into(), Instant::now()));
    }

    fn sync_pending_loader(&mut self) {
        let Some(loader) = self.pending_loader.as_mut() else {
            return;
        };
        let Some(disk_config) = loader.try_poll().map(|report| report.config.clone()) else {
            return;
        };
        self.pending_loader = None;
        if self.user_modified {
            let store = ConfigStore::open(self.config.clone());
            let _ = store.schedule_save(self.config.clone());
            self.store = Some(store);
        } else {
            apply_locale(disk_config.language);
            self.keymap = Keymap::from_config(&disk_config.keymap, &disk_config.viewer);
            self.taskbar
                .set_enabled(disk_config.viewer.taskbar_progress, None);
            self.store = Some(ConfigStore::open(disk_config.clone()));
            self.settings_accent_hex = disk_config
                .accent_color
                .clone()
                .unwrap_or_else(|| DEFAULT_ACCENT.to_hex());
            self.config = disk_config;
        }
    }

    fn open_target_path(&mut self, path: PathBuf, rescan_folder: bool) -> Task<Message> {
        let (target_file, target_dir) = if path.is_dir() {
            (None, Some(path))
        } else {
            let parent = path.parent().map(Path::to_path_buf);
            (Some(path), parent)
        };

        self.active_popover = None;
        self.inline_menu_open = false;

        let mut tasks = Vec::new();
        if let Some(file_path) = target_file.clone() {
            tasks.push(self.begin_load_file(file_path, TargetPage::First));
        }

        if rescan_folder && let Some(dir) = target_dir {
            self.spawn_folder_scan(dir, target_file);
        }

        Task::batch(tasks)
    }

    fn spawn_folder_scan(&mut self, dir: PathBuf, target_file: Option<PathBuf>) {
        self.watcher = FolderWatcher::watch(&dir).ok();
        let fallback_sort = CatalogSort {
            field: self.config.viewer.fallback_sort_field.into(),
            descending: self.config.viewer.fallback_sort_descending,
        };
        if self.config.viewer.follow_file_manager_sort {
            self.fm_sort_rx = Some(query_folder_sort_async(dir.clone()));
        } else {
            self.fm_sort_rx = None;
        }

        let (tx, rx) = mpsc::channel();
        self.catalog_rx = Some(rx);
        let _ = thread::Builder::new()
            .name("kadrj-folder-scan".to_string())
            .spawn(move || {
                if let Ok(catalog) =
                    FolderCatalog::scan_dir(&dir, target_file.as_deref(), fallback_sort)
                {
                    let _ = tx.send(BgScanResult { catalog });
                }
            });
    }

    pub(crate) fn sync_page_input(&mut self) {
        let num = if self.is_multipage_active() && self.filmstrip_tab == FilmstripTab::Pages {
            self.current_page + 1
        } else {
            self.catalog.current_index().map_or(1, |idx| idx + 1)
        };
        self.page_input_value = num.to_string();
    }

    fn apply_filmstrip_auto_visibility(&mut self, is_multipage: bool) {
        if is_multipage {
            self.filmstrip_tab = match self.config.ui_layout.sidebar_multipage_tab {
                SidebarDefaultTab::Pages => FilmstripTab::Pages,
                SidebarDefaultTab::Files => FilmstripTab::Files,
            };
            self.filmstrip_visible = self.config.ui_layout.auto_open_multipage_sidebar
                || self.config.ui_layout.show_left_filmstrip;
        } else {
            self.filmstrip_tab = FilmstripTab::Files;
            self.filmstrip_visible = self.config.ui_layout.show_left_filmstrip;
        }
        self.sync_page_input();
    }

    fn ensure_filmstrip_item_visible(&mut self, force: bool) -> Task<Message> {
        if !self.filmstrip_visible || !self.config.ui_layout.sidebar_auto_scroll {
            return Task::none();
        }
        let is_pages = self.is_multipage_active() && self.filmstrip_tab == FilmstripTab::Pages;
        let Some(index) = (if is_pages {
            Some(self.current_page)
        } else {
            self.catalog.current_index()
        }) else {
            return Task::none();
        };
        if !force && self.filmstrip_last_revealed == Some((is_pages, index)) {
            return Task::none();
        }
        self.filmstrip_last_revealed = Some((is_pages, index));

        let ui = self.ui_theme();
        let (item_top, item_bottom) =
            filmstrip_item_span(&ui, &self.config.ui_layout, is_pages, index);
        let target_y = if let Some((cur_y, vp_h)) = self.filmstrip_scroll_state
            && vp_h > 1.0
        {
            if item_top >= cur_y + 4.0 && item_bottom <= cur_y + vp_h - 4.0 {
                return Task::none();
            }
            if item_top < cur_y + 4.0 {
                (item_top - 8.0).max(0.0)
            } else {
                (item_bottom - vp_h + 8.0).max(0.0)
            }
        } else {
            let est_h = (self.viewport_size.height as f32 - 68.0).max(120.0);
            (item_top - est_h * 0.35).max(0.0)
        };

        if let Some((_, vp_h)) = self.filmstrip_scroll_state {
            self.filmstrip_scroll_state = Some((target_y, vp_h));
        }
        let offset = AbsoluteOffset { x: Some(0.0), y: Some(target_y) };
        operation::scroll_to(filmstrip_scroll_id(), offset)
    }

    fn insert_tiff_thumb_from_frame(&mut self, page_index: usize, frame: &RgbaFrame) {
        let thumb = downscale_rgba(frame, MAX_FILE_THUMB_SIDE);
        self.tiff_thumbs.insert(
            page_index,
            ImageHandle::from_rgba(thumb.width, thumb.height, thumb.pixels),
        );
    }

    fn sync_tiff_page_thumbs(&mut self) {
        if !self.filmstrip_visible || self.filmstrip_tab != FilmstripTab::Pages {
            self.file_thumb_worker.clear_tiff_queue();
            return;
        }
        let Some(media) = &self.active_media else {
            return;
        };
        let DecodedMedia::MultiPageTiff(doc) = media.as_ref() else {
            return;
        };
        let page_count = doc.page_count();
        if page_count <= 1 {
            return;
        }
        let last_idx = page_count - 1;
        let (range_start, range_end, anchor) = if let Some((scroll_y, vp_h)) =
            self.filmstrip_scroll_state
            && vp_h > 1.0
        {
            let ui = self.ui_theme();
            let (first_top, _) = filmstrip_item_span(&ui, &self.config.ui_layout, true, 0);
            let (second_top, _) = filmstrip_item_span(&ui, &self.config.ui_layout, true, 1);
            let stride = (second_top - first_top).max(1.0);
            let first_vis = ((scroll_y - first_top).max(0.0) / stride).floor() as usize;
            let last_vis = (((scroll_y + vp_h - first_top).max(0.0) / stride).ceil() as usize)
                .min(last_idx);
            let center = usize::midpoint(first_vis, last_vis);
            (first_vis.saturating_sub(2), (last_vis + 2).min(last_idx), center)
        } else {
            (
                self.current_page.saturating_sub(TIFF_THUMB_WINDOW_RADIUS),
                (self.current_page + TIFF_THUMB_WINDOW_RADIUS).min(last_idx),
                self.current_page,
            )
        };
        let mut order: Vec<usize> = (range_start..=range_end)
            .filter(|idx| !self.tiff_thumbs.contains_key(idx))
            .collect();
        order.sort_by_key(|&idx| idx.abs_diff(anchor));
        order.truncate(TIFF_THUMB_MAX_BATCH);
        if order.is_empty() {
            self.file_thumb_worker.clear_tiff_queue();
        } else {
            self.file_thumb_worker
                .enqueue_tiff_pages(self.media_generation, doc.clone(), &order);
        }
    }

    fn clear_pdf_buffers(&mut self) {
        self.pdf_info = None;
        self.pdf_layout = None;
        self.pdf_rendered.clear();
        self.pdf_rendered_allocs.clear();
        self.pdf_rendered_widths.clear();
        self.pdf_allocating.clear();
        self.pdf_regions.clear();
        self.pdf_region_allocs.clear();
        self.pdf_last_region_request.clear();
        self.pdf_region_allocating.clear();
        self.pdf_thumbs.clear();
        self.pdf_last_request.clear();
        self.pdf_region_debounce = None;
    }

    fn begin_load_file(&mut self, path: PathBuf, target_page: TargetPage) -> Task<Message> {
        self.media_generation = self.media_generation.saturating_add(1);
        let generation = self.media_generation;
        self.active_path = Some(path.clone());
        self.load_error = None;
        self.active_properties = None;
        self.view_transform = ViewTransform::IDENTITY;
        self.pending_target_page = target_page;
        self.current_page = 0;
        self.anim_frame_index = 0;
        self.anim_paused = false;
        self.anim_last_step = Instant::now();
        self.svg_overlay = None;
        self.svg_last_region = None;
        self.svg_debounce = None;
        self.tiff_thumbs.clear();
        self.file_thumb_worker.reset_tiff_pages();
        self.filmstrip_last_revealed = None;
        self.pdf_zoom_debounce = None;
        self.pdf_scroll_x = 0.0;
        self.pdf_scroll_y = 0.0;

        let props_path = path.clone();
        let props_task = Task::perform(
            async move { read_properties(&props_path).ok() },
            move |props| Message::PropertiesLoaded { generation, props },
        );

        if classify_path(&path) == Some(MediaKind::Pdf) {
            self.active_media = None;
            self.active_handle = None;
            self.source_rgba = None;
            self.active_rgba = None;
            self.clear_pdf_buffers();
            self.filmstrip_tab = FilmstripTab::Pages;
            self.is_loading = true;
            self.pdf_generation = self.pdf_cache.open_document(path);
            return props_task;
        }

        self.pdf_cache.close_document();
        self.clear_pdf_buffers();

        if let Some(cached) = self.preloader.get_cached(&path) {
            let page_task = self.activate_decoded_media(&cached, target_page);
            self.refocus_preloader();
            return Task::batch([props_task, page_task]);
        }

        self.is_loading = true;
        if let Some(idx) = self.catalog.select_path(&path) {
            let paths: Vec<PathBuf> = self
                .catalog
                .entries()
                .iter()
                .map(|e| e.path.clone())
                .collect();
            self.preloader
                .set_focus(idx, &paths, self.config.viewer.loop_folder);
        } else {
            self.preloader
                .set_focus(0, std::slice::from_ref(&path), false);
        }
        let scroll_task = self.ensure_filmstrip_item_visible(true);
        Task::batch([props_task, scroll_task])
    }

    fn refocus_preloader(&mut self) {
        if let Some(idx) = self.catalog.current_index() {
            let paths: Vec<PathBuf> = self
                .catalog
                .entries()
                .iter()
                .map(|e| e.path.clone())
                .collect();
            self.preloader
                .set_focus(idx, &paths, self.config.viewer.loop_folder);
            self.update_taskbar_position();
        }
    }

    fn update_taskbar_position(&mut self) {
        if !self.config.viewer.taskbar_progress {
            self.taskbar.clear(None);
            return;
        }
        let state = match self.catalog.current_index() {
            Some(idx) => folder_position_state(idx, self.catalog.len()),
            None => TaskbarState::Hidden,
        };
        self.taskbar.set_state(None, state);
    }

    fn set_active_frame(&mut self, frame: &RgbaFrame) -> (u32, u32) {
        self.source_rgba = Some(frame.clone());
        let transformed = transform_rgba_frame(frame, self.view_transform);
        let dims = (transformed.width, transformed.height);
        self.active_handle = Some(ImageHandle::from_rgba(
            transformed.width,
            transformed.height,
            transformed.pixels.clone(),
        ));
        self.active_rgba = Some(transformed);
        dims
    }

    fn apply_view_transform_change(&mut self, update: fn(&mut ViewTransform)) {
        if self.is_pdf_active() {
            self.show_toast(
                ToastTone::Info,
                t!("msg.future_feature"),
                Some("v0.3".into()),
            );
            return;
        }
        let Some(src) = self.source_rgba.clone() else {
            return;
        };
        self.svg_overlay = None;
        self.svg_last_region = None;
        self.svg_debounce = None;
        update(&mut self.view_transform);
        let prev_dims = self.active_rgba.as_ref().map(|f| (f.width, f.height));
        let transformed = transform_rgba_frame(&src, self.view_transform);
        let next_dims = (transformed.width, transformed.height);
        if prev_dims != Some(next_dims) {
            self.fitter.set_content_size(next_dims.0, next_dims.1);
        }
        self.active_handle = Some(ImageHandle::from_rgba(
            transformed.width,
            transformed.height,
            transformed.pixels.clone(),
        ));
        self.active_rgba = Some(transformed);
        let deg = self.view_transform.degrees_cw();
        let osd = if self.view_transform.flip_x {
            format!("{deg}° ↔")
        } else {
            format!("{deg}°")
        };
        self.show_osd(osd);
    }

    fn activate_decoded_media(
        &mut self,
        media: &Arc<DecodedMedia>,
        target_page: TargetPage,
    ) -> Task<Message> {
        self.is_loading = false;
        self.load_error = None;
        let pages = media.page_count().max(1);
        let page_idx = match target_page {
            TargetPage::First => 0,
            TargetPage::Last => pages.saturating_sub(1),
            TargetPage::Exact(idx) => idx.min(pages.saturating_sub(1)),
        };
        self.current_page = page_idx;
        self.apply_filmstrip_auto_visibility(pages > 1);

        self.svg_overlay = None;
        self.svg_last_region = None;
        self.svg_debounce = None;
        let primary = media.primary_frame().clone();
        let (dim_w, dim_h) = self.set_active_frame(&primary);
        self.fitter.set_content_size(dim_w, dim_h);
        self.active_media = Some(Arc::clone(media));

        let mut tasks = vec![self.ensure_filmstrip_item_visible(true)];
        if let DecodedMedia::MultiPageTiff(doc) = media.as_ref() {
            let doc_clone = doc.clone();
            if doc_clone.page_count() > 1 {
                self.insert_tiff_thumb_from_frame(0, doc_clone.first_page());
                self.sync_tiff_page_thumbs();
            }
            if page_idx > 0 {
                tasks.push(self.request_tiff_page(doc_clone, page_idx));
            }
        } else if matches!(media.as_ref(), DecodedMedia::VectorSvg(_)) {
            tasks.push(self.maybe_rerender_svg());
        }
        Task::batch(tasks)
    }

    fn request_tiff_page(
        &self,
        doc: kadrj_viewer::LazyTiffDocument,
        page_index: usize,
    ) -> Task<Message> {
        let generation = self.media_generation;
        Task::perform(
            async move { doc.decode_page(page_index).map_err(|err| err.to_string()) },
            move |frame| Message::TiffPageDecoded {
                generation,
                page_index,
                frame,
            },
        )
    }

    fn schedule_svg_rerender(&mut self) {
        if self.view_transform.is_identity()
            && self
                .active_media
                .as_ref()
                .is_some_and(|media| matches!(media.as_ref(), DecodedMedia::VectorSvg(_)))
        {
            self.svg_debounce =
                Some(Instant::now() + Duration::from_millis(SVG_RERENDER_DEBOUNCE_MS));
        }
    }

    fn maybe_rerender_svg(&mut self) -> Task<Message> {
        if !self.view_transform.is_identity() {
            return Task::none();
        }
        let Some(media) = self.active_media.as_ref() else {
            return Task::none();
        };
        let DecodedMedia::VectorSvg(doc) = media.as_ref() else {
            return Task::none();
        };
        let vp_w = self.viewport_size.width as f32;
        let vp_h = self.viewport_size.height as f32;
        if vp_w < 2.0 || vp_h < 2.0 {
            return Task::none();
        }
        let fit = self
            .fitter
            .compute(self.viewport_size, ReservedSpace::default());
        let dest_w = (fit.display_width as f32).max(1.0);
        let dest_h = (fit.display_height as f32).max(1.0);
        let dest_x = (vp_w - dest_w) * 0.5 + fit.pan_x as f32;
        let dest_y = (vp_h - dest_h) * 0.5 + fit.pan_y as f32;

        let left = (dest_x.max(-SVG_OVERSCAN_PX)).max(dest_x);
        let top = (dest_y.max(-SVG_OVERSCAN_PX)).max(dest_y);
        let right = (dest_x + dest_w).min(vp_w + SVG_OVERSCAN_PX);
        let bottom = (dest_y + dest_h).min(vp_h + SVG_OVERSCAN_PX);
        if right <= left || bottom <= top {
            return Task::none();
        }

        let region_uv = [
            ((left - dest_x) / dest_w).clamp(0.0, 1.0),
            ((top - dest_y) / dest_h).clamp(0.0, 1.0),
            ((right - dest_x) / dest_w).clamp(0.0, 1.0),
            ((bottom - dest_y) / dest_h).clamp(0.0, 1.0),
        ];
        let raw_w = ((right - left) * SVG_SUPERSAMPLE).round().max(1.0);
        let raw_h = ((bottom - top) * SVG_SUPERSAMPLE).round().max(1.0);
        let cap = (DEFAULT_SVG_MAX_RENDER_SIDE as f32 / raw_w)
            .min(DEFAULT_SVG_MAX_RENDER_SIDE as f32 / raw_h)
            .min(1.0);
        let out_w = ((raw_w * cap).round() as u32).max(1);
        let out_h = ((raw_h * cap).round() as u32).max(1);
        let cache_key = (region_uv.map(|v| (v * 1000.0).round() as i32), out_w, out_h);
        if self.svg_last_region == Some(cache_key) {
            return Task::none();
        }
        self.svg_last_region = Some(cache_key);
        let doc_clone = doc.clone();
        let generation = self.media_generation;
        Task::perform(
            async move {
                doc_clone
                    .render_region(region_uv, out_w, out_h)
                    .map_err(|err| err.to_string())
            },
            move |frame| Message::SvgRerendered {
                generation,
                region_uv,
                frame,
            },
        )
    }

    fn sync_pdf_fitter_for_mode(&mut self) {
        let Some(info) = &self.pdf_info else {
            return;
        };
        let Some(metric) = info
            .pages
            .get(self.current_page)
            .or_else(|| info.pages.first())
        else {
            return;
        };
        let (w, h) = metric.logical_size_at_zoom(1.0);
        let is_spread = matches!(
            self.config.viewer.pdf_view_mode,
            PdfViewMode::Spread | PdfViewMode::ContinuousSpread
        ) && info.page_count > 1;
        let content_w = if is_spread {
            w * 2.0 + kadrj_pdf::DEFAULT_SPREAD_GAP
        } else {
            w
        };
        self.fitter
            .set_content_size(content_w.round() as u32, h.round() as u32);
    }

    fn clamp_pdf_scroll(&mut self) {
        let Some(layout) = &self.pdf_layout else {
            self.pdf_scroll_x = 0.0;
            self.pdf_scroll_y = 0.0;
            return;
        };
        let pad2 = PDF_VIEWPORT_PADDING * 2.0;
        let max_x = (layout.total_width + pad2 - self.viewport_size.width as f32).max(0.0);
        let max_y = (layout.total_height + pad2 - self.viewport_size.height as f32).max(0.0);
        self.pdf_scroll_x = self.pdf_scroll_x.clamp(0.0, max_x);
        self.pdf_scroll_y = self.pdf_scroll_y.clamp(0.0, max_y);
    }

    fn rebuild_pdf_layout_only(&mut self) {
        let Some(info) = &self.pdf_info else {
            return;
        };
        let zoom = self
            .fitter
            .effective_scale(self.viewport_size, PDF_RESERVED) as f32;
        let layout = build_layout(
            &info.pages,
            self.config.viewer.pdf_view_mode,
            self.current_page,
            zoom,
            self.config.viewer.pdf_cover_separate,
            kadrj_pdf::DEFAULT_PAGE_GAP,
            kadrj_pdf::DEFAULT_SPREAD_GAP,
        );
        self.pdf_layout = Some(layout);
    }

    fn refresh_pdf_view_mode(&mut self) -> Task<Message> {
        self.persist();
        self.sync_pdf_fitter_for_mode();
        self.pdf_scroll_x = 0.0;
        self.pdf_scroll_y = 0.0;
        self.pdf_zoom_debounce = None;
        self.pdf_region_debounce = None;
        self.pdf_regions.clear();
        self.pdf_region_allocs.clear();
        self.pdf_last_region_request.clear();
        self.pdf_region_allocating.clear();
        self.rebuild_pdf_layout_only();
        if let Some(top) = self
            .pdf_layout
            .as_ref()
            .and_then(|l| l.scroll_top_for_page(self.current_page))
        {
            self.pdf_scroll_y = top;
        }
        self.clamp_pdf_scroll();
        let pages_task = self.sync_pdf_visible_pages(true);
        self.sync_pdf_highres_regions();
        pages_task
    }

    fn find_pdf_anchor(&self, cursor: Point) -> Option<(usize, f32, f32)> {
        let layout = self.pdf_layout.as_ref()?;
        let bounds = Size::new(
            self.viewport_size.width as f32,
            self.viewport_size.height as f32,
        );
        let (ox, oy) = pdf_layout_origin(layout, bounds, (self.pdf_scroll_x, self.pdf_scroll_y));
        let doc_x = cursor.x - ox;
        let doc_y = cursor.y - oy;

        let mut best: Option<(usize, f32, f32, f32)> = None;
        for row in &layout.rows {
            for page in &row.pages {
                let dx = if doc_x < page.left {
                    page.left - doc_x
                } else if doc_x > page.left + page.width {
                    doc_x - (page.left + page.width)
                } else {
                    0.0
                };
                let dy = if doc_y < page.top {
                    page.top - doc_y
                } else if doc_y > page.top + page.height {
                    doc_y - (page.top + page.height)
                } else {
                    0.0
                };
                let dist_sq = dx * dx + dy * dy;
                if best.is_none_or(|(_, _, _, best_d)| dist_sq < best_d) {
                    let u = ((doc_x - page.left) / page.width.max(1.0)).clamp(-0.5, 1.5);
                    let v = ((doc_y - page.top) / page.height.max(1.0)).clamp(-0.5, 1.5);
                    best = Some((page.page_index, u, v, dist_sq));
                }
            }
        }
        best.map(|(idx, u, v, _)| (idx, u, v))
    }

    fn apply_pdf_zoom(
        &mut self,
        cursor: Option<Point>,
        immediate_render: bool,
        update_fitter: impl FnOnce(&mut ImageFitter, ViewportSize, ReservedSpace),
    ) -> Task<Message> {
        let focus_pt = cursor.unwrap_or_else(|| {
            Point::new(
                (self.viewport_size.width as f32) * 0.5,
                (self.viewport_size.height as f32) * 0.5,
            )
        });
        let anchor = self.find_pdf_anchor(focus_pt);
        update_fitter(&mut self.fitter, self.viewport_size, PDF_RESERVED);
        self.rebuild_pdf_layout_only();

        if let (Some((page_idx, u, v)), Some(layout)) = (anchor, &self.pdf_layout)
            && let Some(new_page) = layout
                .rows
                .iter()
                .flat_map(|row| row.pages.iter())
                .find(|page| page.page_index == page_idx)
        {
            let new_doc_x = new_page.left + u * new_page.width;
            let new_doc_y = new_page.top + v * new_page.height;
            self.pdf_scroll_x = PDF_VIEWPORT_PADDING + new_doc_x - focus_pt.x;
            self.pdf_scroll_y = PDF_VIEWPORT_PADDING + new_doc_y - focus_pt.y;
        }
        self.clamp_pdf_scroll();

        if immediate_render {
            self.pdf_zoom_debounce = None;
            self.pdf_region_debounce = None;
            let pages_task = self.sync_pdf_visible_pages(false);
            self.sync_pdf_highres_regions();
            pages_task
        } else {
            self.pdf_zoom_debounce =
                Some(Instant::now() + Duration::from_millis(PDF_ZOOM_DEBOUNCE_MS));
            Task::none()
        }
    }

    fn pdf_page_render_key(metric: PdfPageMetric, zoom: f32) -> PdfRenderKey {
        let raw_w = metric.render_width_for_zoom(zoom, 1.25);
        let aspect = f64::from(metric.height_pt) / f64::from(metric.width_pt.max(1.0));
        let max_w_for_h = (f64::from(PDF_INTERACTIVE_MAX_SIDE) / aspect.max(0.1))
            .floor()
            .max(16.0) as u32;
        let max_allowed = PDF_INTERACTIVE_MAX_SIDE.min(max_w_for_h);
        let floored_max = (max_allowed / WIDTH_BUCKET_STEP).max(1) * WIDTH_BUCKET_STEP;
        let quantized = (raw_w.min(max_allowed).div_ceil(64) * 64)
            .min(floored_max)
            .max(WIDTH_BUCKET_STEP);
        PdfRenderKey::page(metric.index, quantized)
    }

    fn schedule_pdf_page_upload(
        &mut self,
        key: PdfRenderKey,
        page: &kadrj_pdf::PdfRgbaPage,
        tasks: &mut Vec<Task<Message>>,
    ) {
        if self.pdf_rendered_widths.get(&key.page_index) == Some(&key.width_bucket) {
            return;
        }
        if !self.pdf_allocating.insert(key) {
            return;
        }
        let handle = ImageHandle::from_rgba(page.width, page.height, page.pixels.clone());
        let alloc_handle = handle.clone();
        let generation = self.pdf_generation;
        tasks.push(
            allocate_image(alloc_handle).map(move |res| Message::PdfPageAllocated {
                generation,
                key,
                handle: handle.clone(),
                allocation: res.ok(),
            }),
        );
    }

    fn push_pdf_page_request(
        &mut self,
        idx: usize,
        zoom: f32,
        keys: &mut Vec<PdfRenderKey>,
        tasks: &mut Vec<Task<Message>>,
    ) {
        let Some(metric) = self
            .pdf_info
            .as_ref()
            .and_then(|info| info.pages.get(idx).copied())
        else {
            return;
        };
        let key = Self::pdf_page_render_key(metric, zoom);
        let already_current = self.pdf_rendered_widths.get(&idx) == Some(&key.width_bucket);
        if !already_current && let Some(cached) = self.pdf_cache.get_cached(key) {
            self.schedule_pdf_page_upload(key, &cached, tasks);
        }
        if !keys.contains(&key) {
            keys.push(key);
        }
    }

    fn collect_pdf_thumb_requests(
        &mut self,
        keys: &mut Vec<PdfRenderKey>,
        max_distance: Option<usize>,
    ) {
        let Some(info) = &self.pdf_info else {
            return;
        };
        let mut thumb_order: Vec<usize> = (0..info.page_count).collect();
        thumb_order.sort_by_key(|&idx| idx.abs_diff(self.current_page));
        for idx in thumb_order {
            if max_distance.is_some_and(|limit| idx.abs_diff(self.current_page) > limit) {
                continue;
            }
            if self.pdf_thumbs.contains_key(&idx) {
                continue;
            }
            let thumb_key = PdfRenderKey::thumb(idx, DEFAULT_THUMB_WIDTH);
            if let Some(cached) = self.pdf_cache.get_cached(thumb_key) {
                self.pdf_thumbs.insert(
                    idx,
                    ImageHandle::from_rgba(cached.width, cached.height, cached.pixels.clone()),
                );
            } else if !keys.contains(&thumb_key) {
                keys.push(thumb_key);
            }
        }
    }

    fn collect_pdf_render_requests(
        &mut self,
        zoom: f32,
        tasks: &mut Vec<Task<Message>>,
    ) -> (Vec<PdfRenderKey>, HashSet<usize>) {
        let (Some(page_count), Some(layout)) = (
            self.pdf_info.as_ref().map(|info| info.page_count),
            self.pdf_layout.as_ref(),
        ) else {
            return (Vec::new(), HashSet::new());
        };
        let vp_h = self.viewport_size.height as f32;
        let visible_now = layout.visible_pages(self.pdf_scroll_y, vp_h, 0.0);
        let mut prefetch = layout.visible_pages(self.pdf_scroll_y, vp_h, 900.0);
        let pre_radius = match self.config.viewer.pdf_view_mode {
            PdfViewMode::Spread | PdfViewMode::ContinuousSpread => 4,
            PdfViewMode::Single => 3,
            PdfViewMode::Continuous => 2,
        };
        let pre_start = self.current_page.saturating_sub(pre_radius);
        let pre_end = (self.current_page + pre_radius).min(page_count.saturating_sub(1));
        let mut neighbors: Vec<usize> = (pre_start..=pre_end).collect();
        neighbors.sort_by_key(|&idx| idx.abs_diff(self.current_page));
        for idx in neighbors {
            if !prefetch.contains(&idx) {
                prefetch.push(idx);
            }
        }

        let mut keep_pages = HashSet::with_capacity(visible_now.len() + prefetch.len());
        let mut keys = Vec::new();

        // 1. Immediately visible pages at full interactive clarity.
        for idx in visible_now {
            keep_pages.insert(idx);
            self.push_pdf_page_request(idx, zoom, &mut keys, tasks);
        }

        // 2. Fast low-res fallback previews for nearby pages so rapid flips never flash blank.
        self.collect_pdf_thumb_requests(&mut keys, Some(16));

        // 3. Overscan & neighboring pages at full clarity.
        for idx in prefetch {
            keep_pages.insert(idx);
            self.push_pdf_page_request(idx, zoom, &mut keys, tasks);
        }

        // 4. Remaining sidebar thumbnails in background.
        if self.filmstrip_visible {
            self.collect_pdf_thumb_requests(&mut keys, None);
        }

        (keys, keep_pages)
    }

    fn sync_pdf_visible_pages(&mut self, force_request: bool) -> Task<Message> {
        if self.pdf_info.is_none() || self.pdf_layout.is_none() {
            return Task::none();
        }
        let zoom = self
            .fitter
            .effective_scale(self.viewport_size, PDF_RESERVED) as f32;
        let mut tasks = Vec::new();
        let (keys, keep_pages) = self.collect_pdf_render_requests(zoom, &mut tasks);

        let cur = self.current_page;
        self.pdf_rendered
            .retain(|idx, _| keep_pages.contains(idx) || idx.abs_diff(cur) <= 20);
        self.pdf_rendered_allocs
            .retain(|idx, _| self.pdf_rendered.contains_key(idx));
        self.pdf_rendered_widths
            .retain(|idx, _| self.pdf_rendered.contains_key(idx));

        if force_request || keys != self.pdf_last_request {
            self.pdf_last_request.clone_from(&keys);
            self.pdf_cache.request_pages(self.pdf_generation, &keys);
        }
        Task::batch(tasks)
    }

    fn sync_pdf_highres_regions(&mut self) {
        let Some(layout) = &self.pdf_layout else {
            return;
        };
        let vp_w = self.viewport_size.width as f32;
        let vp_h = self.viewport_size.height as f32;
        if vp_w < 2.0 || vp_h < 2.0 {
            return;
        }
        let bounds = Size::new(vp_w, vp_h);
        let (origin_x, origin_y) = pdf_layout_origin(layout, bounds, (self.pdf_scroll_x, self.pdf_scroll_y));
        let base_threshold = (PDF_INTERACTIVE_MAX_SIDE as f32) * 1.05;

        let mut regions = Vec::new();
        let mut active_region_pages = HashSet::new();
        for row in &layout.rows {
            let row_y = origin_y + row.top;
            if row_y + row.height < -PDF_REGION_OVERSCAN_PX || row_y > vp_h + PDF_REGION_OVERSCAN_PX {
                continue;
            }
            for page in &row.pages {
                let page_x = origin_x + page.left;
                let page_y = origin_y + page.top;
                let page_w = page.width.max(1.0);
                let page_h = page.height.max(1.0);
                let max_needed_side = page_w.max(page_h) * PDF_REGION_SUPERSAMPLE;
                if max_needed_side <= base_threshold {
                    continue;
                }
                let rect_left = page_x.max(-PDF_REGION_OVERSCAN_PX);
                let rect_top = page_y.max(-PDF_REGION_OVERSCAN_PX);
                let rect_right = (page_x + page_w).min(vp_w + PDF_REGION_OVERSCAN_PX);
                let rect_bottom = (page_y + page_h).min(vp_h + PDF_REGION_OVERSCAN_PX);
                if rect_right <= rect_left + 1.0 || rect_bottom <= rect_top + 1.0 {
                    continue;
                }
                let region_uv = [
                    ((rect_left - page_x) / page_w).clamp(0.0, 1.0),
                    ((rect_top - page_y) / page_h).clamp(0.0, 1.0),
                    ((rect_right - page_x) / page_w).clamp(0.0, 1.0),
                    ((rect_bottom - page_y) / page_h).clamp(0.0, 1.0),
                ];
                let raw_w = ((rect_right - rect_left) * PDF_REGION_SUPERSAMPLE).round().max(16.0);
                let raw_h = ((rect_bottom - rect_top) * PDF_REGION_SUPERSAMPLE).round().max(16.0);
                let cap = (MAX_REGION_DIM as f32 / raw_w).min(MAX_REGION_DIM as f32 / raw_h).min(1.0);
                let out_w = ((raw_w * cap).round() as u32).max(16);
                let out_h = ((raw_h * cap).round() as u32).max(16);
                active_region_pages.insert(page.page_index);
                regions.push(PdfRegionKey::from_uv(page.page_index, region_uv, out_w, out_h));
            }
        }

        self.pdf_regions.retain(|idx, _| active_region_pages.contains(idx));
        self.pdf_region_allocs.retain(|idx, _| self.pdf_regions.contains_key(idx));
        if regions != self.pdf_last_region_request {
            self.pdf_last_region_request.clone_from(&regions);
            self.pdf_cache.request_regions(self.pdf_generation, &regions);
        }
    }

    fn schedule_pdf_region_debounce(&mut self) {
        let needs_highres = self.pdf_layout.as_ref().is_some_and(|layout| {
            let threshold = (PDF_INTERACTIVE_MAX_SIDE as f32) * 1.05;
            layout
                .rows
                .iter()
                .flat_map(|row| row.pages.iter())
                .any(|p| p.width.max(p.height) * PDF_REGION_SUPERSAMPLE > threshold)
        });
        if needs_highres {
            self.pdf_region_debounce =
                Some(Instant::now() + Duration::from_millis(PDF_REGION_DEBOUNCE_MS));
        } else {
            self.pdf_region_debounce = None;
            self.sync_pdf_highres_regions();
        }
    }

    fn rebuild_pdf_layout_and_request(&mut self) -> Task<Message> {
        self.rebuild_pdf_layout_only();
        self.clamp_pdf_scroll();
        let pages_task = self.sync_pdf_visible_pages(false);
        self.sync_pdf_highres_regions();
        pages_task
    }

    fn step_navigation(&mut self, delta: isize, files_only: bool) -> Task<Message> {
        if !files_only
            && self.is_pdf_active()
            && let Some(info) = &self.pdf_info
        {
            let mode = self.config.viewer.pdf_view_mode;
            let next_page = if matches!(mode, PdfViewMode::Spread | PdfViewMode::ContinuousSpread) {
                spread_step_target(
                    info.page_count,
                    self.current_page,
                    delta,
                    self.config.viewer.pdf_cover_separate,
                )
            } else {
                let target = isize::try_from(self.current_page)
                    .ok()
                    .and_then(|cur| cur.checked_add(delta));
                target.and_then(|val| {
                    (val >= 0 && val < isize::try_from(info.page_count).unwrap_or(0))
                        .then_some(val as usize)
                })
            };
            if let Some(page) = next_page {
                return self.select_page(page);
            }
        }

        if files_only {
            if let Some(next_idx) = self
                .catalog
                .step_file(delta, self.config.viewer.loop_folder)
                && let Some(entry) = self.catalog.entries().get(next_idx)
            {
                let path = entry.path.clone();
                return self.begin_load_file(path, TargetPage::First);
            }
            return Task::none();
        }

        let total_pages = self.total_pages();
        if let Some(step) = self.catalog.step_page_or_file(
            delta,
            self.current_page,
            total_pages,
            self.config.viewer.loop_folder,
        ) {
            if step.file_changed {
                if let Some(entry) = self.catalog.entries().get(step.file_index) {
                    let path = entry.path.clone();
                    return self.begin_load_file(path, step.page);
                }
            } else if let TargetPage::Exact(page_idx) = step.page {
                return self.select_page(page_idx);
            }
        }
        Task::none()
    }

    fn select_page(&mut self, page_index: usize) -> Task<Message> {
        let total = self.total_pages();
        if page_index >= total {
            return Task::none();
        }
        self.current_page = page_index;
        self.sync_page_input();
        let scroll_task = self.ensure_filmstrip_item_visible(false);

        if self.is_pdf_active() {
            let is_continuous = matches!(
                self.config.viewer.pdf_view_mode,
                PdfViewMode::Continuous | PdfViewMode::ContinuousSpread
            );
            if is_continuous {
                if let Some(top) = self
                    .pdf_layout
                    .as_ref()
                    .and_then(|layout| layout.scroll_top_for_page(page_index))
                {
                    self.pdf_scroll_y = top;
                }
                self.clamp_pdf_scroll();
                let pdf_task = self.sync_pdf_visible_pages(false);
                self.schedule_pdf_region_debounce();
                return Task::batch([scroll_task, pdf_task]);
            }
            self.pdf_scroll_x = 0.0;
            self.pdf_scroll_y = 0.0;
            let pdf_task = self.rebuild_pdf_layout_and_request();
            return Task::batch([scroll_task, pdf_task]);
        }

        if let Some(media) = &self.active_media
            && let DecodedMedia::MultiPageTiff(doc) = media.as_ref()
        {
            let doc_clone = doc.clone();
            self.sync_tiff_page_thumbs();
            return Task::batch([
                scroll_task,
                self.request_tiff_page(doc_clone, page_index),
            ]);
        }
        scroll_task
    }

    fn enqueue_folder_thumbs(&mut self) {
        self.file_thumbs.clear();
        self.file_thumb_worker.reset_for_folder();
        self.file_thumb_generation = self.pdf_cache.reset_file_thumbs();

        let focus_idx = self.catalog.current_index().unwrap_or(0);
        let mut indices: Vec<usize> = (0..self.catalog.len()).collect();
        indices.sort_by_key(|&idx| idx.abs_diff(focus_idx));

        let mut image_paths = Vec::new();
        let mut pdf_paths = Vec::new();
        for idx in indices {
            let entry = &self.catalog.entries()[idx];
            if entry.kind == MediaKind::Pdf {
                pdf_paths.push(entry.path.clone());
            } else {
                image_paths.push(entry.path.clone());
            }
        }
        self.file_thumb_worker.enqueue(&image_paths);
        self.pdf_cache
            .enqueue_file_thumbs(&pdf_paths, DEFAULT_THUMB_WIDTH);
    }

    fn poll_catalog_and_watcher(&mut self, tasks: &mut Vec<Task<Message>>) {
        if let Some(rx) = &self.catalog_rx
            && let Ok(scan) = rx.try_recv()
        {
            self.catalog_rx = None;
            self.catalog = scan.catalog;
            self.enqueue_folder_thumbs();
            if self.active_path.is_none()
                && let Some(first) = self.catalog.current()
            {
                let path = first.path.clone();
                tasks.push(self.begin_load_file(path, TargetPage::First));
            } else {
                self.refocus_preloader();
                self.sync_page_input();
                tasks.push(self.ensure_filmstrip_item_visible(true));
            }
        }

        if let Some(rx) = &self.fm_sort_rx
            && let Ok(sort_opt) = rx.try_recv()
        {
            self.fm_sort_rx = None;
            if let Some(fm_sort) = sort_opt {
                self.catalog.apply_sort(fm_sort.into());
                self.refocus_preloader();
            }
        }

        if let Some(watcher) = &self.watcher {
            for event in watcher.poll_events() {
                match event {
                    WatchEvent::FolderChanged => {
                        if let Some(dir) = self.catalog.dir().map(Path::to_path_buf) {
                            let target = self.active_path.clone();
                            self.spawn_folder_scan(dir, target);
                        }
                    }
                    WatchEvent::FileModified(modified_path) => {
                        self.preloader.invalidate_path(&modified_path);
                        if self.active_path.as_deref() == Some(modified_path.as_path()) {
                            tasks.push(self.begin_load_file(
                                modified_path,
                                TargetPage::Exact(self.current_page),
                            ));
                        }
                    }
                }
            }
        }
    }

    fn handle_pdf_page_ready(
        &mut self,
        key: PdfRenderKey,
        page: &kadrj_pdf::PdfRgbaPage,
        tasks: &mut Vec<Task<Message>>,
    ) {
        if key.is_thumb {
            let handle = ImageHandle::from_rgba(page.width, page.height, page.pixels.clone());
            if key.page_index == 0
                && let Some(active) = &self.active_path
            {
                self.file_thumbs
                    .entry(active.clone())
                    .or_insert_with(|| handle.clone());
            }
            self.pdf_thumbs.insert(key.page_index, handle);
            return;
        }
        let is_requested = self.pdf_last_request.contains(&key);
        let missing = !self.pdf_rendered.contains_key(&key.page_index);
        let same_width = self.pdf_rendered_widths.get(&key.page_index) == Some(&key.width_bucket);
        if (is_requested && !same_width) || missing {
            self.schedule_pdf_page_upload(key, page, tasks);
        }
    }

    fn poll_preload_and_pdf(&mut self, tasks: &mut Vec<Task<Message>>) {
        for event in self.preloader.poll_events() {
            if self.active_path.as_deref() == Some(event.path.as_path()) {
                match event.outcome {
                    PreloadOutcome::Ready(media) => {
                        let target = self.pending_target_page;
                        tasks.push(self.activate_decoded_media(&media, target));
                    }
                    PreloadOutcome::Failed(err) => {
                        self.is_loading = false;
                        self.load_error = Some(err);
                    }
                }
            }
        }

        for pdf_event in self.pdf_cache.poll_events() {
            match pdf_event {
                PdfCacheEvent::DocumentOpened { generation, info }
                    if generation == self.pdf_generation =>
                {
                    self.is_loading = false;
                    let page_idx = match self.pending_target_page {
                        TargetPage::First => 0,
                        TargetPage::Last => info.page_count.saturating_sub(1),
                        TargetPage::Exact(idx) => idx.min(info.page_count.saturating_sub(1)),
                    };
                    self.current_page = page_idx;
                    let is_multipage = info.page_count > 1;
                    self.pdf_info = Some(info);
                    self.sync_pdf_fitter_for_mode();
                    self.apply_filmstrip_auto_visibility(is_multipage);
                    self.rebuild_pdf_layout_only();
                    if matches!(
                        self.config.viewer.pdf_view_mode,
                        PdfViewMode::Continuous | PdfViewMode::ContinuousSpread
                    ) && let Some(top) = self
                        .pdf_layout
                        .as_ref()
                        .and_then(|layout| layout.scroll_top_for_page(self.current_page))
                    {
                        self.pdf_scroll_y = top;
                    }
                    self.clamp_pdf_scroll();
                    tasks.push(self.sync_pdf_visible_pages(true));
                    tasks.push(self.ensure_filmstrip_item_visible(true));
                }
                PdfCacheEvent::DocumentFailed {
                    generation, error, ..
                } if generation == self.pdf_generation => {
                    self.is_loading = false;
                    self.load_error = Some(error.to_string());
                }
                PdfCacheEvent::PageReady {
                    generation,
                    key,
                    page,
                } if generation == self.pdf_generation => {
                    self.handle_pdf_page_ready(key, &page, tasks);
                }
                PdfCacheEvent::RegionReady {
                    generation,
                    key,
                    page,
                } if generation == self.pdf_generation => {
                    if self.pdf_last_region_request.contains(&key)
                        && self.pdf_region_allocating.insert(key)
                    {
                        let handle =
                            ImageHandle::from_rgba(page.width, page.height, page.pixels.clone());
                        let alloc_handle = handle.clone();
                        tasks.push(allocate_image(alloc_handle).map(move |res| {
                            Message::PdfRegionAllocated {
                                generation,
                                key,
                                handle: handle.clone(),
                                allocation: res.ok(),
                            }
                        }));
                    }
                }
                PdfCacheEvent::FileThumbReady {
                    thumb_generation,
                    path,
                    page,
                } if thumb_generation == self.file_thumb_generation => {
                    self.file_thumbs.insert(
                        path,
                        ImageHandle::from_rgba(page.width, page.height, page.pixels.clone()),
                    );
                }
                PdfCacheEvent::PageFailed {
                    generation, error, ..
                } if generation == self.pdf_generation => {
                    self.show_toast(ToastTone::Warning, error.to_string(), None);
                }
                _ => {}
            }
        }
    }

    fn advance_timers(&mut self, now: Instant, tasks: &mut Vec<Task<Message>>) {
        if !self.anim_paused
            && let Some(media) = &self.active_media
            && let DecodedMedia::Animated(anim) = media.as_ref()
            && !anim.frames.is_empty()
        {
            let cur_delay = anim.frames[self.anim_frame_index % anim.frames.len()].delay;
            if now.duration_since(self.anim_last_step) >= cur_delay {
                self.anim_frame_index = anim.next_index(self.anim_frame_index);
                self.anim_last_step = now;
                let frame = anim.frames[self.anim_frame_index].frame.clone();
                self.set_active_frame(&frame);
            }
        }

        let dt = now.saturating_duration_since(self.last_tick).as_secs_f32();
        self.last_tick = now;
        if self.slideshow_playing {
            let interval = f32::from(self.config.viewer.slideshow_interval_secs.max(1));
            self.slideshow_elapsed += dt;
            if self.slideshow_elapsed >= interval {
                self.slideshow_elapsed = 0.0;
                tasks.push(self.step_navigation(1, false));
            }
        }

        if self.fullscreen
            && self.fullscreen_bar_visible
            && now.duration_since(self.last_pointer_move)
                >= Duration::from_secs(FULLSCREEN_HIDE_SECS)
        {
            self.fullscreen_bar_visible = false;
        }

        if let Some((_, at)) = &self.osd_message
            && now.duration_since(*at) >= Duration::from_millis(OSD_VISIBLE_MS)
        {
            self.osd_message = None;
        }
        if let Some(due) = self.pdf_zoom_debounce
            && now >= due
        {
            self.pdf_zoom_debounce = None;
            self.pdf_region_debounce = None;
            tasks.push(self.sync_pdf_visible_pages(false));
            self.sync_pdf_highres_regions();
        }
        if let Some(due) = self.pdf_region_debounce
            && now >= due
        {
            self.pdf_region_debounce = None;
            self.sync_pdf_highres_regions();
        }
        if let Some(due) = self.svg_debounce
            && now >= due
        {
            self.svg_debounce = None;
            tasks.push(self.maybe_rerender_svg());
        }

        if let Some(toast) = &self.toast
            && now.duration_since(toast.created_at) >= Duration::from_secs(TOAST_VISIBLE_SECS)
        {
            self.toast = None;
        }
    }

    fn sync_win32_chrome(&mut self) {
        let ui = self.ui_theme();
        let metrics = top_bar_chrome_metrics(self, &ui);
        self.win_chrome.attach_or_update(metrics);
        self.win_max_hovered = self.win_chrome.is_max_hovered();
        if let Some(maximized) = self.win_chrome.is_maximized() {
            self.window_maximized = maximized;
        }
    }

    fn poll_workers(&mut self, now: Instant) -> Task<Message> {
        self.sync_pending_loader();
        self.win_max_hovered = self.win_chrome.is_max_hovered();
        if let Some(maximized) = self.win_chrome.is_maximized()
            && maximized != self.window_maximized
        {
            self.window_maximized = maximized;
        }
        let mut tasks = Vec::new();
        self.poll_catalog_and_watcher(&mut tasks);
        self.poll_preload_and_pdf(&mut tasks);
        for ready in self.file_thumb_worker.poll_ready() {
            self.file_thumbs.insert(
                ready.path,
                ImageHandle::from_rgba(ready.frame.width, ready.frame.height, ready.frame.pixels),
            );
        }
        for page_ready in self.file_thumb_worker.poll_tiff_pages() {
            if page_ready.generation == self.media_generation {
                self.tiff_thumbs.insert(
                    page_ready.page_index,
                    ImageHandle::from_rgba(page_ready.frame.width, page_ready.frame.height, page_ready.frame.pixels),
                );
            }
        }
        self.advance_timers(now, &mut tasks);
        Task::batch(tasks)
    }

    fn handle_nav_and_zoom_action(&mut self, action: ActionId) -> Option<Task<Message>> {
        let task = match action {
            ActionId::NextItem => self.step_navigation(1, false),
            ActionId::PrevItem => self.step_navigation(-1, false),
            ActionId::NextFile => self.step_navigation(1, true),
            ActionId::PrevFile => self.step_navigation(-1, true),
            ActionId::FirstItem => self.select_page(0),
            ActionId::LastItem => self.select_page(self.total_pages().saturating_sub(1)),
            ActionId::ZoomIn => self.apply_zoom_factor(DEFAULT_ZOOM_STEP, None),
            ActionId::ZoomOut => self.apply_zoom_factor(1.0 / DEFAULT_ZOOM_STEP, None),
            ActionId::ZoomResetFit => {
                if self.is_pdf_active() {
                    return Some(
                        self.apply_pdf_zoom(None, true, |fitter, _, _| fitter.set_fit_window()),
                    );
                }
                self.fitter.set_fit_window();
                self.maybe_rerender_svg()
            }
            ActionId::ZoomActual100 => {
                if self.is_pdf_active() {
                    return Some(self.apply_pdf_zoom(None, true, ImageFitter::set_actual_size));
                }
                self.fitter
                    .set_actual_size(self.viewport_size, ReservedSpace::default());
                self.maybe_rerender_svg()
            }
            ActionId::ZoomFitWidth => {
                if self.is_pdf_active() {
                    return Some(
                        self.apply_pdf_zoom(None, true, |fitter, _, _| fitter.set_fit_width()),
                    );
                }
                self.fitter.set_fit_width();
                self.maybe_rerender_svg()
            }
            ActionId::ScrollUp => self.scroll_pdf_by(0.0, -PDF_KEY_SCROLL_PX),
            ActionId::ScrollDown => self.scroll_pdf_by(0.0, PDF_KEY_SCROLL_PX),
            ActionId::ScrollLeft => self.scroll_pdf_by(-PDF_KEY_SCROLL_PX, 0.0),
            ActionId::ScrollRight => self.scroll_pdf_by(PDF_KEY_SCROLL_PX, 0.0),
            _ => return None,
        };
        Some(task)
    }

    fn open_settings(&mut self, tab: Option<SettingsTab>) {
        self.active_popover = None;
        self.inline_menu_open = false;
        self.matrix_drag_action = None;
        self.edge_nav_hover = EdgeHoverZone::None;
        self.settings_open = true;
        if let Some(target) = tab {
            self.settings_tab = target;
        }
        self.sync_win32_chrome();
    }

    fn handle_action(&mut self, action: ActionId) -> Task<Message> {
        if let Some(task) = self.handle_nav_and_zoom_action(action) {
            return task;
        }
        match action {
            ActionId::ContextMenu => {
                self.context_menu_pos = self.last_canvas_window_cursor;
                self.active_popover = Some(PopoverKind::Context);
                Task::none()
            }
            ActionId::CycleBackdrop => {
                self.config.viewer.backdrop = self.config.viewer.backdrop.cycle();
                self.persist();
                let key = match self.config.viewer.backdrop {
                    kadrj_platform::BackdropMode::Auto => "backdrop.auto",
                    kadrj_platform::BackdropMode::Checker => "backdrop.checker",
                    kadrj_platform::BackdropMode::DarkGray => "backdrop.dark_gray",
                    kadrj_platform::BackdropMode::LightGray => "backdrop.light_gray",
                    kadrj_platform::BackdropMode::Black => "backdrop.black",
                    kadrj_platform::BackdropMode::White => "backdrop.white",
                    kadrj_platform::BackdropMode::WindowBg => "backdrop.window_bg",
                };
                self.show_osd(t!(key));
                Task::none()
            }
            ActionId::ToggleFilmstrip => {
                self.filmstrip_visible = !self.filmstrip_visible;
                if !self.is_multipage_active() {
                    self.config.ui_layout.show_left_filmstrip = self.filmstrip_visible;
                    self.persist();
                }
                let mut tasks = Vec::new();
                if self.filmstrip_visible {
                    tasks.push(self.ensure_filmstrip_item_visible(true));
                    if self.is_pdf_active() {
                        tasks.push(self.sync_pdf_visible_pages(true));
                    }
                }
                self.sync_tiff_page_thumbs();
                Task::batch(tasks)
            }
            ActionId::ToggleProperties => {
                self.config.ui_layout.show_properties_panel =
                    !self.config.ui_layout.show_properties_panel;
                self.persist();
                Task::none()
            }
            ActionId::ToggleFullscreen => self.toggle_fullscreen(),
            ActionId::ToggleAlwaysOnTop => self.toggle_always_on_top(),
            ActionId::ToggleSlideshow => {
                self.slideshow_playing = !self.slideshow_playing;
                self.slideshow_elapsed = 0.0;
                Task::none()
            }
            ActionId::ToggleAnimationPause => {
                self.anim_paused = !self.anim_paused;
                Task::none()
            }
            ActionId::OpenFile => self.open_file_dialog(),
            ActionId::CopyImage => {
                self.copy_active_image();
                Task::none()
            }
            ActionId::PasteImage => {
                self.paste_clipboard_image();
                Task::none()
            }
            ActionId::DeleteToTrash => self.delete_active_to_trash(),
            ActionId::OpenSettings => {
                self.open_settings(None);
                Task::none()
            }
            ActionId::EscapeOrExit => {
                if self.settings_reset_confirm {
                    self.settings_reset_confirm = false;
                } else if self.settings_open {
                    self.settings_open = false;
                    self.matrix_drag_action = None;
                    self.sync_win32_chrome();
                } else if self.active_popover.is_some() || self.inline_menu_open {
                    self.active_popover = None;
                    self.inline_menu_open = false;
                    self.sync_win32_chrome();
                } else if self.edit_ui_mode {
                    self.edit_ui_mode = false;
                } else if self.fullscreen {
                    return self.toggle_fullscreen();
                }
                Task::none()
            }
            _ => Task::none(),
        }
    }

    fn apply_zoom_factor(&mut self, factor: f64, cursor: Option<Point>) -> Task<Message> {
        if self.is_pdf_active() {
            let task = self.apply_pdf_zoom(cursor, false, |fitter, vp, reserved| {
                let next_scale = fitter.effective_scale(vp, reserved) * factor;
                fitter.set_manual_scale(next_scale, vp, reserved);
            });
            let pct = self
                .fitter
                .zoom_percent(self.viewport_size, PDF_RESERVED);
            self.show_osd(format!("{pct}%"));
            return task;
        }
        let anchor = cursor.map_or(
            (
                self.viewport_size.width * 0.5,
                self.viewport_size.height * 0.5,
            ),
            |pt| (f64::from(pt.x), f64::from(pt.y)),
        );
        self.fitter
            .zoom_at_cursor(factor, anchor, self.viewport_size, ReservedSpace::default());
        let pct = self
            .fitter
            .zoom_percent(self.viewport_size, ReservedSpace::default());
        self.show_osd(format!("{pct}%"));
        self.schedule_svg_rerender();
        Task::none()
    }

    fn scroll_pdf_by(&mut self, dx: f32, dy: f32) -> Task<Message> {
        let Some(layout) = &self.pdf_layout else {
            return Task::none();
        };
        let pad2 = PDF_VIEWPORT_PADDING * 2.0;
        let max_y = (layout.total_height + pad2 - self.viewport_size.height as f32).max(0.0);
        let max_x = (layout.total_width + pad2 - self.viewport_size.width as f32).max(0.0);
        let next_y = (self.pdf_scroll_y + dy).clamp(0.0, max_y);
        let next_x = (self.pdf_scroll_x + dx).clamp(0.0, max_x);
        if (next_y - self.pdf_scroll_y).abs() < 0.01 && (next_x - self.pdf_scroll_x).abs() < 0.01 {
            return Task::none();
        }
        self.pdf_scroll_y = next_y;
        self.pdf_scroll_x = next_x;
        let mut tasks = Vec::new();
        if let Some(active) =
            layout.active_page_at_scroll(self.pdf_scroll_y, self.viewport_size.height as f32)
            && active != self.current_page
        {
            self.current_page = active;
            self.sync_page_input();
            tasks.push(self.ensure_filmstrip_item_visible(false));
        }
        tasks.push(self.sync_pdf_visible_pages(false));
        self.schedule_pdf_region_debounce();
        Task::batch(tasks)
    }

    fn toggle_fullscreen(&mut self) -> Task<Message> {
        self.fullscreen = !self.fullscreen;
        self.fullscreen_bar_visible = true;
        self.last_pointer_move = Instant::now();
        if !self.fullscreen {
            self.slideshow_playing = false;
            self.slideshow_elapsed = 0.0;
        }
        let Some(id) = self.window_id else {
            return Task::none();
        };
        let mode = if self.fullscreen {
            window::Mode::Fullscreen
        } else {
            window::Mode::Windowed
        };
        window::set_mode(id, mode)
    }

    fn toggle_always_on_top(&mut self) -> Task<Message> {
        if !always_on_top_supported(self.backend) {
            return Task::none();
        }
        self.config.viewer.always_on_top = !self.config.viewer.always_on_top;
        self.persist();
        let Some(id) = self.window_id else {
            return Task::none();
        };
        let level = if self.config.viewer.always_on_top {
            window::Level::AlwaysOnTop
        } else {
            window::Level::Normal
        };
        window::set_level(id, level)
    }

    fn open_file_dialog(&self) -> Task<Message> {
        let start_dir = self.catalog.dir().map(Path::to_path_buf);
        Task::perform(
            async move {
                let mut dialog = rfd::AsyncFileDialog::new();
                if let Some(dir) = start_dir {
                    dialog = dialog.set_directory(dir);
                }
                dialog
                    .pick_file()
                    .await
                    .map(|handle| handle.path().to_path_buf())
            },
            Message::FileDialogPicked,
        )
    }

    fn copy_active_image(&mut self) {
        let Some(frame) = &self.active_rgba else {
            return;
        };
        if let Ok(clip) = ClipboardRgba::new(
            frame.width as usize,
            frame.height as usize,
            frame.pixels.clone(),
        ) && copy_rgba_image(&clip).is_ok()
        {
            self.show_toast(ToastTone::Success, t!("msg.copied_image"), None);
        }
    }

    fn paste_clipboard_image(&mut self) {
        let Ok(clip) = paste_rgba_image() else {
            return;
        };
        let Ok(frame) = RgbaFrame::new(clip.width as u32, clip.height as u32, clip.bytes) else {
            return;
        };
        self.active_path = None;
        self.pdf_info = None;
        self.pdf_layout = None;
        self.svg_overlay = None;
        self.svg_last_region = None;
        self.svg_debounce = None;
        self.view_transform = ViewTransform::IDENTITY;
        self.apply_filmstrip_auto_visibility(false);
        let (w, h) = self.set_active_frame(&frame);
        self.fitter.set_content_size(w, h);
        self.active_media = Some(Arc::new(DecodedMedia::Static(frame)));
        self.show_toast(ToastTone::Info, t!("msg.pasted_image"), None);
    }

    fn delete_active_to_trash(&mut self) -> Task<Message> {
        let Some(path) = self.active_path.clone() else {
            return Task::none();
        };
        let _pause = self.watcher.as_ref().map(FolderWatcher::pause);
        if let Err(err) = move_to_trash(&path) {
            self.show_toast(ToastTone::Danger, err.to_string(), None);
            return Task::none();
        }
        self.preloader.invalidate_path(&path);
        let _ = self.catalog.remove_current();
        self.show_toast(ToastTone::Info, t!("msg.moved_to_trash"), None);
        if let Some(next_entry) = self.catalog.current() {
            let next_path = next_entry.path.clone();
            return self.begin_load_file(next_path, TargetPage::First);
        }
        self.active_path = None;
        self.active_media = None;
        self.active_handle = None;
        self.source_rgba = None;
        self.active_rgba = None;
        self.clear_pdf_buffers();
        self.pdf_zoom_debounce = None;
        self.svg_overlay = None;
        self.svg_last_region = None;
        self.svg_debounce = None;
        Task::none()
    }

    fn handle_global_event(&mut self, event: Event) -> Task<Message> {
        match event {
            Event::Window(window::Event::Resized(size)) => {
                self.window_size = size;
                self.sync_win32_chrome();
                self.record_window_placement();
                Task::none()
            }
            Event::Window(window::Event::Moved(point)) => {
                self.window_pos = (point.x.round() as i32, point.y.round() as i32);
                self.sync_win32_chrome();
                self.record_window_placement();
                Task::none()
            }
            Event::Window(window::Event::FileHovered(_)) => {
                self.drop_hovered = true;
                Task::none()
            }
            Event::Window(window::Event::FilesHoveredLeft) => {
                self.drop_hovered = false;
                Task::none()
            }
            Event::Window(window::Event::FileDropped(path)) => {
                self.drop_hovered = false;
                self.open_target_path(path, true)
            }
            Event::Window(window::Event::CloseRequested) => self.shutdown_and_exit(),
            Event::Mouse(iced::mouse::Event::CursorLeft) => {
                self.win_chrome.clear_max_hover();
                self.win_max_hovered = false;
                self.edge_nav_hover = EdgeHoverZone::None;
                Task::none()
            }
            Event::Mouse(iced::mouse::Event::ButtonReleased(iced::mouse::Button::Left)) => {
                self.matrix_drag_action = None;
                Task::none()
            }
            Event::Keyboard(keyboard::Event::ModifiersChanged(mods)) => {
                self.held_modifiers = map_modifiers(mods);
                Task::none()
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                physical_key,
                modifiers,
                ..
            }) => {
                self.held_modifiers = map_modifiers(modifiers);
                if let Some(key) = map_physical_key(physical_key) {
                    if key == PhysicalKey::Space {
                        self.space_held = true;
                    }
                    if self.settings_open {
                        if key == PhysicalKey::Escape {
                            return self.handle_action(ActionId::EscapeOrExit);
                        }
                        return Task::none();
                    }
                    let binding = Binding::key_with(self.held_modifiers, key);
                    if let Some(action) = self.keymap.resolve(self.active_input_mode(), binding) {
                        return self.handle_action(action);
                    }
                }
                Task::none()
            }
            Event::Keyboard(keyboard::Event::KeyReleased { physical_key, .. }) => {
                if map_physical_key(physical_key) == Some(PhysicalKey::Space) {
                    self.space_held = false;
                }
                Task::none()
            }
            _ => Task::none(),
        }
    }

    fn handle_canvas_wheel(
        &mut self,
        delta_y: f32,
        is_pixel: bool,
        cursor: Point,
        chord_button: Option<kadrj_viewer::MouseButton>,
    ) -> Task<Message> {
        if self.is_pdf_active()
            && !self.held_modifiers.ctrl
            && chord_button.is_none()
            && matches!(
                self.config.viewer.pdf_view_mode,
                PdfViewMode::Continuous | PdfViewMode::ContinuousSpread
            )
        {
            let dy = if is_pixel {
                -delta_y * PDF_TOUCHPAD_GAIN
            } else {
                -delta_y * PDF_WHEEL_LINE_PX
            };
            return self.scroll_pdf_by(0.0, dy);
        }

        let input = match (chord_button, delta_y > 0.0) {
            (Some(btn), true) => MouseInput::ChordWheelUp(btn),
            (Some(btn), false) => MouseInput::ChordWheelDown(btn),
            (None, true) => MouseInput::WheelUp,
            (None, false) => MouseInput::WheelDown,
        };
        let binding = Binding::mouse_with(self.held_modifiers, input);
        let Some(action) = self.keymap.resolve(self.active_input_mode(), binding) else {
            return Task::none();
        };
        if is_pixel && matches!(action, ActionId::NextItem | ActionId::PrevItem) {
            let now = Instant::now();
            if now.duration_since(self.pdf_wheel_accum.1)
                > Duration::from_millis(WHEEL_PAGE_ACCUM_RESET_MS)
                || self.pdf_wheel_accum.0.signum() != delta_y.signum()
            {
                self.pdf_wheel_accum.0 = 0.0;
            }
            self.pdf_wheel_accum.0 += delta_y / 40.0;
            self.pdf_wheel_accum.1 = now;
            if self.pdf_wheel_accum.0.abs() < 1.0 {
                return Task::none();
            }
            self.pdf_wheel_accum.0 = 0.0;
        }
        match action {
            ActionId::ZoomIn => self.apply_zoom_factor(1.12, Some(cursor)),
            ActionId::ZoomOut => self.apply_zoom_factor(1.0 / 1.12, Some(cursor)),
            other => self.handle_action(other),
        }
    }

    fn fullscreen_click_delta(&self, input: MouseInput, cursor: Point) -> Option<isize> {
        let mode = self.config.viewer.fullscreen_click_nav;
        if mode == FullscreenClickNav::Off {
            return None;
        }
        let is_left_click = match input {
            MouseInput::Click(MouseButton::Left) => true,
            MouseInput::DoubleClick(MouseButton::Left) => self
                .keymap
                .resolve(
                    InputMode::Fullscreen,
                    Binding::mouse(MouseInput::DoubleClick(MouseButton::Left)),
                )
                .is_none(),
            _ => false,
        };
        match mode {
            FullscreenClickNav::Off => None,
            FullscreenClickNav::ScreenHalves => {
                if !is_left_click {
                    return None;
                }
                let mid_x = (self.viewport_size.width as f32) * 0.5;
                Some(if cursor.x < mid_x { -1 } else { 1 })
            }
            FullscreenClickNav::LeftNextRightPrev => {
                if is_left_click {
                    Some(1)
                } else if input == MouseInput::Click(MouseButton::Right) {
                    Some(-1)
                } else {
                    None
                }
            }
            FullscreenClickNav::LeftNextOnly => is_left_click.then_some(1),
        }
    }

    fn handle_canvas_event(&mut self, event: CanvasEvent) -> Task<Message> {
        match event {
            CanvasEvent::ViewportResized(size) => {
                self.viewport_size =
                    ViewportSize::new(f64::from(size.width), f64::from(size.height));
                if self.is_pdf_active() {
                    self.rebuild_pdf_layout_only();
                    self.clamp_pdf_scroll();
                    self.pdf_zoom_debounce =
                        Some(Instant::now() + Duration::from_millis(PDF_ZOOM_DEBOUNCE_MS));
                } else {
                    self.schedule_svg_rerender();
                }
                Task::none()
            }
            CanvasEvent::PointerActivity => {
                self.last_pointer_move = Instant::now();
                if self.fullscreen {
                    self.fullscreen_bar_visible = true;
                }
                Task::none()
            }
            CanvasEvent::EdgeHover(zone) => {
                self.edge_nav_hover = zone;
                Task::none()
            }
            CanvasEvent::PanDelta { dx, dy, .. } => {
                if self.is_pdf_active() {
                    return self.scroll_pdf_by(-dx, -dy);
                }
                self.fitter.pan_by(
                    f64::from(dx),
                    f64::from(dy),
                    self.viewport_size,
                    ReservedSpace::default(),
                );
                self.schedule_svg_rerender();
                Task::none()
            }
            CanvasEvent::Wheel {
                delta_y,
                is_pixel,
                cursor,
                chord_button,
                ..
            } => self.handle_canvas_wheel(delta_y, is_pixel, cursor, chord_button),
            CanvasEvent::MouseAction { input, cursor } => {
                self.last_canvas_window_cursor = Some(cursor);
                if self.fullscreen
                    && self.held_modifiers == kadrj_viewer::Modifiers::NONE
                    && let Some(delta) = self.fullscreen_click_delta(input, cursor)
                {
                    return self.step_navigation(delta, false);
                }
                let binding = Binding::mouse_with(self.held_modifiers, input);
                if let Some(action) = self.keymap.resolve(self.active_input_mode(), binding) {
                    return self.handle_action(action);
                }
                Task::none()
            }
        }
    }

    fn record_window_placement(&mut self) {
        if self.fullscreen {
            return;
        }
        let rect = PhysicalRect::new(
            self.window_pos.0,
            self.window_pos.1,
            (self.window_size.width.round() as u32).max(1),
            (self.window_size.height.round() as u32).max(1),
        );
        let placed = capture_window_placement(
            rect,
            1.0,
            self.window_maximized,
            self.config.window_placement.as_ref(),
        );
        self.config.window_placement = Some(placed);
        self.persist();
    }

    fn shutdown_and_exit(&mut self) -> Task<Message> {
        self.record_window_placement();
        if let Some(store) = &self.store {
            let _ = store.flush();
        }
        iced::exit()
    }

    fn update_ui_layout_message(&mut self, message: &Message) -> bool {
        match message {
            Message::ToggleInlineMenu => {
                self.inline_menu_open = !self.inline_menu_open;
                self.active_popover = None;
                self.sync_win32_chrome();
            }
            Message::OpenPopover(kind) => {
                self.active_popover = if self.active_popover == Some(*kind) {
                    None
                } else {
                    Some(*kind)
                };
            }
            Message::CloseOverlays => {
                self.active_popover = None;
                self.inline_menu_open = false;
            }
            Message::ToggleEditUiMode => {
                self.edit_ui_mode = !self.edit_ui_mode;
                self.inline_menu_open = false;
                self.active_popover = None;
            }
            Message::ResetBottomBarLayout => {
                reset_bottom_bar_layout(&mut self.config.ui_layout);
                self.persist();
            }
            Message::SetBottomBarStyle(style) => {
                self.config.ui_layout.bottom_bar_style = *style;
                self.active_popover = None;
                self.persist();
            }
            Message::ToggleQat(action) => {
                toggle_qat_action(&mut self.config.ui_layout, *action);
                self.persist();
                self.sync_win32_chrome();
            }
            Message::ToggleTopPin => {
                self.config.ui_layout.show_top_pin = !self.config.ui_layout.show_top_pin;
                self.persist();
                self.sync_win32_chrome();
            }
            Message::ToggleTopThemeToggle => {
                self.config.ui_layout.show_top_theme_toggle =
                    !self.config.ui_layout.show_top_theme_toggle;
                self.persist();
                self.sync_win32_chrome();
            }
            Message::ToggleTopAccentCycle => {
                self.config.ui_layout.show_top_accent_cycle =
                    !self.config.ui_layout.show_top_accent_cycle;
                self.persist();
                self.sync_win32_chrome();
            }
            Message::SetActionPlacement(action, placement) => {
                set_action_placement(&mut self.config.ui_layout, *action, *placement);
                self.persist();
            }
            Message::MatrixDragStart(action) => {
                self.matrix_drag_action = Some(*action);
            }
            Message::MatrixDragOver(target) => {
                if let Some(dragged) = self.matrix_drag_action
                    && reorder_tool_action(&mut self.config.ui_layout, dragged, *target)
                {
                    self.persist();
                }
            }
            Message::ToggleFloatingToolbar => {
                self.config.ui_layout.floating_toolbar_enabled =
                    !self.config.ui_layout.floating_toolbar_enabled;
                self.persist();
            }
            Message::ToggleFloatingOrientation => {
                self.config.ui_layout.floating_toolbar_orientation =
                    match self.config.ui_layout.floating_toolbar_orientation {
                        FloatingBarOrientation::Horizontal => FloatingBarOrientation::Vertical,
                        FloatingBarOrientation::Vertical => FloatingBarOrientation::Horizontal,
                    };
                self.persist();
            }
            Message::SetFloatingOrientation(orient) => {
                if self.config.ui_layout.floating_toolbar_orientation != *orient {
                    self.config.ui_layout.floating_toolbar_orientation = *orient;
                    self.persist();
                }
            }
            Message::PageInputChanged(raw) => {
                self.page_input_value = raw.chars().filter(char::is_ascii_digit).take(5).collect();
            }
            Message::DismissToast => self.toast = None,
            _ => return false,
        }
        true
    }

    fn apply_fallback_catalog_sort(&mut self) {
        if !self.config.viewer.follow_file_manager_sort && !self.catalog.is_empty() {
            self.catalog.apply_sort(CatalogSort {
                field: self.config.viewer.fallback_sort_field.into(),
                descending: self.config.viewer.fallback_sort_descending,
            });
            self.refocus_preloader();
            self.sync_page_input();
        }
    }

    fn update_settings_general(&mut self, message: &Message) -> bool {
        match message {
            Message::SetLanguage(mode) => {
                self.config.language = *mode;
                apply_locale(*mode);
                self.persist();
            }
            Message::ToggleAutoFitWindow => {
                self.config.viewer.auto_fit_window = !self.config.viewer.auto_fit_window;
                self.persist();
            }
            Message::ToggleSingleInstance => {
                self.config.viewer.single_instance = !self.config.viewer.single_instance;
                self.persist();
            }
            Message::ToggleLinuxDecorations => {
                self.config.viewer.linux_system_decorations =
                    !self.config.viewer.linux_system_decorations;
                self.persist();
            }
            Message::ToggleTaskbarProgress => {
                self.config.viewer.taskbar_progress = !self.config.viewer.taskbar_progress;
                self.taskbar
                    .set_enabled(self.config.viewer.taskbar_progress, None);
                self.update_taskbar_position();
                self.persist();
            }
            Message::ToggleFollowFmSort => {
                self.config.viewer.follow_file_manager_sort =
                    !self.config.viewer.follow_file_manager_sort;
                self.apply_fallback_catalog_sort();
                self.persist();
            }
            Message::SetFallbackSortField(field) => {
                self.config.viewer.fallback_sort_field = *field;
                self.apply_fallback_catalog_sort();
                self.persist();
            }
            Message::ToggleFallbackSortDesc => {
                self.config.viewer.fallback_sort_descending =
                    !self.config.viewer.fallback_sort_descending;
                self.apply_fallback_catalog_sort();
                self.persist();
            }
            Message::ToggleLoopFolder => {
                self.config.viewer.loop_folder = !self.config.viewer.loop_folder;
                self.refocus_preloader();
                self.persist();
            }
            Message::SetSlideshowIntervalInput(raw) => {
                let digits: String = raw.chars().filter(char::is_ascii_digit).take(3).collect();
                if let Ok(val) = digits.parse::<u16>()
                    && val >= 1
                {
                    self.config.viewer.slideshow_interval_secs = val.clamp(1, 300);
                    self.slideshow_elapsed = 0.0;
                    self.persist();
                }
            }
            Message::ToggleSlideshowLoop => {
                self.config.viewer.slideshow_loop = !self.config.viewer.slideshow_loop;
                self.persist();
            }
            _ => return false,
        }
        true
    }

    fn update_settings_appearance_and_viewer(&mut self, message: &Message) -> bool {
        match message {
            Message::SetThemePreference(pref) => {
                self.config.theme = *pref;
                self.persist();
            }
            Message::SetDarkVariant(variant) => {
                self.config.dark_variant = *variant;
                self.persist();
            }
            Message::SetAccentColor(color) => {
                self.config.accent_color.clone_from(color);
                self.settings_accent_hex = color
                    .clone()
                    .unwrap_or_else(|| DEFAULT_ACCENT.to_hex());
                self.persist();
            }
            Message::ToggleAccentPicker => {
                self.settings_accent_picker_open = !self.settings_accent_picker_open;
            }
            Message::SettingsAccentHexChanged(raw) => {
                self.settings_accent_hex = raw.chars().take(7).collect();
                if let Some(valid_hex) = parse_hex_accent(&self.settings_accent_hex) {
                    self.config.accent_color = Some(valid_hex);
                    self.persist();
                }
            }
            Message::SetBackgroundTint(tint) => {
                self.config.background_tint = (*tint).min(100);
                self.persist();
            }
            Message::SetUiScalePercent(pct) => {
                self.config.ui_scale_percent =
                    (*pct).clamp(MIN_UI_SCALE_PERCENT, MAX_UI_SCALE_PERCENT);
                self.persist();
                self.sync_win32_chrome();
            }
            Message::SetBackdropMode(mode) => {
                self.config.viewer.backdrop = *mode;
                self.persist();
            }
            Message::ToggleTitleToken(token) => {
                let enabled = !kadrj_viewer::has_token(&self.config.viewer.title_template, *token);
                self.config.viewer.title_template =
                    toggle_token(&self.config.viewer.title_template, *token, enabled);
                self.persist();
            }
            Message::SetTitleTemplate(raw) => {
                self.config.viewer.title_template.clone_from(raw);
                self.persist();
            }
            Message::ResetTitleTemplate => {
                self.config.viewer.title_template = DEFAULT_TITLE_TEMPLATE.to_string();
                self.persist();
            }
            Message::SetEdgeNavMode(mode) => {
                self.config.viewer.edge_nav_mode = *mode;
                if *mode != EdgeNavMode::Hover {
                    self.edge_nav_hover = EdgeHoverZone::None;
                }
                self.persist();
            }
            Message::ToggleEdgeNavBackdrop => {
                self.config.viewer.edge_nav_backdrop = !self.config.viewer.edge_nav_backdrop;
                self.persist();
            }
            Message::ToggleEdgeNavShadow => {
                self.config.viewer.edge_nav_shadow = !self.config.viewer.edge_nav_shadow;
                self.persist();
            }
            Message::SetEdgeNavIconStyle(style) => {
                self.config.viewer.edge_nav_icon_style = *style;
                self.persist();
            }
            Message::SetEdgeNavSize(size) => {
                self.config.viewer.edge_nav_size_px =
                    (*size).clamp(MIN_EDGE_NAV_SIZE_PX, MAX_EDGE_NAV_SIZE_PX);
                self.persist();
            }
            _ => return false,
        }
        true
    }

    fn update_settings_sidebar(&mut self, message: &Message) -> bool {
        match message {
            Message::ToggleShowLeftFilmstrip => {
                let next = !self.config.ui_layout.show_left_filmstrip;
                self.config.ui_layout.show_left_filmstrip = next;
                if !self.is_multipage_active() {
                    self.filmstrip_visible = next;
                }
                self.persist();
            }
            Message::ToggleAutoOpenMultipageSidebar => {
                let next = !self.config.ui_layout.auto_open_multipage_sidebar;
                self.config.ui_layout.auto_open_multipage_sidebar = next;
                if self.is_multipage_active() {
                    self.filmstrip_visible = next || self.config.ui_layout.show_left_filmstrip;
                }
                self.persist();
            }
            Message::SetSidebarWidth(width_px) => {
                self.config.ui_layout.sidebar_width_px =
                    (*width_px).clamp(MIN_SIDEBAR_WIDTH_PX, MAX_SIDEBAR_WIDTH_PX);
                self.persist();
            }
            Message::SetSidebarThumbSize(size) => {
                self.config.ui_layout.sidebar_thumb_size = *size;
                self.filmstrip_last_revealed = None;
                self.persist();
            }
            Message::ToggleSidebarShowLabels => {
                self.config.ui_layout.sidebar_show_labels =
                    !self.config.ui_layout.sidebar_show_labels;
                self.filmstrip_last_revealed = None;
                self.persist();
            }
            Message::ToggleSidebarAutoScroll => {
                self.config.ui_layout.sidebar_auto_scroll =
                    !self.config.ui_layout.sidebar_auto_scroll;
                self.persist();
            }
            Message::SetSidebarMultipageTab(tab) => {
                self.config.ui_layout.sidebar_multipage_tab = *tab;
                if self.is_multipage_active() {
                    self.filmstrip_tab = match *tab {
                        SidebarDefaultTab::Pages => FilmstripTab::Pages,
                        SidebarDefaultTab::Files => FilmstripTab::Files,
                    };
                    self.sync_page_input();
                    self.sync_tiff_page_thumbs();
                }
                self.persist();
            }
            _ => return false,
        }
        true
    }

    fn cycle_theme_quick(&mut self) {
        let label_key = match self.resolved_variant() {
            ThemeVariant::Dark => {
                self.config.theme = ThemePreference::Dark;
                self.config.dark_variant = DarkVariant::Gray;
                "variant.gray"
            }
            ThemeVariant::Gray => {
                self.config.theme = ThemePreference::Light;
                "theme.light"
            }
            ThemeVariant::Light => {
                self.config.theme = ThemePreference::Dark;
                self.config.dark_variant = DarkVariant::Dark;
                "theme.dark"
            }
        };
        self.persist();
        self.show_osd(t!(label_key));
    }

    fn cycle_accent_quick(&mut self) {
        let current_hex = self
            .config
            .accent_color
            .as_deref()
            .unwrap_or(ACCENT_PRESETS[0].hex);
        let next_idx = ACCENT_PRESETS
            .iter()
            .position(|preset| preset.hex.eq_ignore_ascii_case(current_hex))
            .map_or(0, |idx| (idx + 1) % ACCENT_PRESETS.len());
        let next = &ACCENT_PRESETS[next_idx];
        self.config.accent_color = (next_idx > 0).then(|| next.hex.to_string());
        self.settings_accent_hex = next.hex.to_string();
        self.persist();
        self.show_osd(next.hex);
    }

    fn update_settings_input_and_about(&mut self, message: &Message) -> bool {
        match message {
            Message::SetWheelImage(action) => {
                self.config.viewer.wheel_image = *action;
                self.keymap = Keymap::from_config(&self.config.keymap, &self.config.viewer);
                self.persist();
            }
            Message::SetCtrlWheelImage(action) => {
                self.config.viewer.ctrl_wheel_image = *action;
                self.keymap = Keymap::from_config(&self.config.keymap, &self.config.viewer);
                self.persist();
            }
            Message::SetWheelPdf(action) => {
                self.config.viewer.wheel_pdf = *action;
                self.keymap = Keymap::from_config(&self.config.keymap, &self.config.viewer);
                self.persist();
            }
            Message::SetCtrlWheelPdf(action) => {
                self.config.viewer.ctrl_wheel_pdf = *action;
                self.keymap = Keymap::from_config(&self.config.keymap, &self.config.viewer);
                self.persist();
            }
            Message::SetFullscreenClickNav(mode) => {
                self.config.viewer.fullscreen_click_nav = *mode;
                self.persist();
            }
            Message::SetKeymapPreset(preset) => {
                self.config.keymap.preset = *preset;
                self.keymap = Keymap::from_config(&self.config.keymap, &self.config.viewer);
                self.persist();
            }
            Message::ResetKeymapDefaults => {
                self.config.keymap = KeymapConfig::default();
                self.keymap = Keymap::from_config(&self.config.keymap, &self.config.viewer);
                self.persist();
            }
            Message::OpenExternalUrl(url) => {
                if let Err(err) = open_allowed_url(url) {
                    self.show_toast(ToastTone::Warning, err.to_string(), None);
                }
            }
            Message::OpenConfigFolder => {
                let cfg_path = KadrjConfig::config_path();
                if let Some(parent) = cfg_path.parent()
                    && let Err(err) = open_local_path(parent)
                {
                    self.show_toast(ToastTone::Warning, err.to_string(), None);
                }
            }
            Message::CycleTheme => self.cycle_theme_quick(),
            Message::CycleAccentColor => self.cycle_accent_quick(),
            Message::ShowPlannedFeature(ver) => {
                self.active_popover = None;
                self.show_toast(
                    ToastTone::Info,
                    t!("msg.future_feature"),
                    Some((*ver).to_string()),
                );
            }
            _ => return false,
        }
        true
    }

    fn update_settings_message(&mut self, message: &Message) -> bool {
        if self.update_settings_general(message)
            || self.update_settings_appearance_and_viewer(message)
            || self.update_settings_sidebar(message)
            || self.update_settings_input_and_about(message)
        {
            return true;
        }
        match message {
            Message::OpenSettings => self.open_settings(None),
            Message::OpenSettingsTab(tab) => self.open_settings(Some(*tab)),
            Message::CloseSettings => {
                self.settings_open = false;
                self.settings_reset_confirm = false;
                self.matrix_drag_action = None;
                self.sync_win32_chrome();
            }
            Message::SelectSettingsTab(tab) => {
                self.settings_tab = *tab;
                self.settings_search.clear();
            }
            Message::SettingsSearchChanged(query) => {
                self.settings_search.clone_from(query);
            }
            Message::ResetSettingsTab(tab) => {
                reset_tab_defaults(&mut self.config, *tab);
                apply_locale(self.config.language);
                self.keymap = Keymap::from_config(&self.config.keymap, &self.config.viewer);
                self.taskbar
                    .set_enabled(self.config.viewer.taskbar_progress, None);
                self.settings_accent_hex = self
                    .config
                    .accent_color
                    .clone()
                    .unwrap_or_else(|| DEFAULT_ACCENT.to_hex());
                if *tab == SettingsTab::Sidebar {
                    self.filmstrip_last_revealed = None;
                    self.apply_filmstrip_auto_visibility(self.is_multipage_active());
                }
                self.persist();
                self.sync_win32_chrome();
                self.show_toast(ToastTone::Info, t!("settings.page_reset_done"), None);
            }
            Message::OpenResetAllConfirm => self.settings_reset_confirm = true,
            Message::CancelResetAllConfirm => self.settings_reset_confirm = false,
            Message::ConfirmResetAllSettings => {
                let placement = self.config.window_placement.clone();
                self.config = KadrjConfig {
                    window_placement: placement,
                    ..KadrjConfig::default()
                };
                apply_locale(self.config.language);
                self.keymap = Keymap::from_config(&self.config.keymap, &self.config.viewer);
                self.taskbar
                    .set_enabled(self.config.viewer.taskbar_progress, None);
                self.settings_accent_hex = DEFAULT_ACCENT.to_hex();
                self.settings_accent_picker_open = false;
                self.settings_reset_confirm = false;
                self.filmstrip_last_revealed = None;
                self.apply_filmstrip_auto_visibility(self.is_multipage_active());
                self.persist();
                self.sync_win32_chrome();
                self.show_toast(ToastTone::Info, t!("settings.reset_all_done"), None);
            }
            _ => return false,
        }
        true
    }

    fn update_window_and_async(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::WindowDrag => self.window_id.map_or_else(Task::none, window::drag),
            Message::WindowMinimize => self
                .window_id
                .map_or_else(Task::none, |id| window::minimize(id, true)),
            Message::WindowToggleMaximize => {
                self.window_maximized = !self.window_maximized;
                self.window_id
                    .map_or_else(Task::none, window::toggle_maximize)
            }
            Message::WindowClose => self.shutdown_and_exit(),
            Message::FilmstripScrolled(viewport) => {
                let offset = viewport.absolute_offset();
                let bounds = viewport.bounds();
                self.filmstrip_scroll_state = Some((offset.y, bounds.height));
                if self.filmstrip_tab == FilmstripTab::Pages {
                    self.sync_tiff_page_thumbs();
                }
                Task::none()
            }
            Message::TiffPageDecoded {
                generation,
                page_index,
                frame,
            } => {
                if generation == self.media_generation && page_index == self.current_page {
                    match frame {
                        Ok(rgba) => {
                            self.insert_tiff_thumb_from_frame(page_index, &rgba);
                            let (w, h) = self.set_active_frame(&rgba);
                            self.fitter.set_content_size(w, h);
                        }
                        Err(err) => self.show_toast(ToastTone::Warning, err, None),
                    }
                }
                Task::none()
            }
            Message::SvgRerendered {
                generation,
                region_uv,
                frame,
            } => {
                if generation == self.media_generation
                    && self.view_transform.is_identity()
                    && let Ok(rgba) = frame
                {
                    let handle = ImageHandle::from_rgba(rgba.width, rgba.height, rgba.pixels);
                    let alloc_handle = handle.clone();
                    return allocate_image(alloc_handle).map(move |res| {
                        Message::SvgOverlayAllocated {
                            generation,
                            region_uv,
                            handle: handle.clone(),
                            allocation: res.ok(),
                        }
                    });
                }
                Task::none()
            }
            Message::SvgOverlayAllocated {
                generation,
                region_uv,
                handle,
                allocation,
            } => {
                if generation == self.media_generation && self.view_transform.is_identity() {
                    self.svg_overlay = Some(SvgOverlay {
                        handle,
                        region_uv,
                        _allocation: allocation,
                    });
                }
                Task::none()
            }
            Message::PdfPageAllocated {
                generation,
                key,
                handle,
                allocation,
            } => {
                self.pdf_allocating.remove(&key);
                if generation == self.pdf_generation {
                    self.pdf_rendered.insert(key.page_index, handle);
                    self.pdf_rendered_widths
                        .insert(key.page_index, key.width_bucket);
                    if let Some(gpu_alloc) = allocation {
                        self.pdf_rendered_allocs.insert(key.page_index, gpu_alloc);
                    }
                }
                Task::none()
            }
            Message::PdfRegionAllocated {
                generation,
                key,
                handle,
                allocation,
            } => {
                self.pdf_region_allocating.remove(&key);
                if generation == self.pdf_generation && self.pdf_last_region_request.contains(&key) {
                    self.pdf_regions.insert(key.page_index, (handle, key.region_uv()));
                    if let Some(gpu_alloc) = allocation {
                        self.pdf_region_allocs.insert(key.page_index, gpu_alloc);
                    }
                }
                Task::none()
            }
            Message::PropertiesLoaded { generation, props } => {
                if generation == self.media_generation {
                    self.active_properties = props;
                }
                Task::none()
            }
            _ => Task::none(),
        }
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        if self.update_ui_layout_message(&message) || self.update_settings_message(&message) {
            return Task::none();
        }
        match message {
            Message::BootstrapTarget(Some(path)) | Message::FileDialogPicked(Some(path)) => {
                self.open_target_path(path, true)
            }
            Message::BootstrapTarget(None) | Message::FileDialogPicked(None) => Task::none(),
            Message::WindowIdReady(id) => {
                self.window_id = id;
                self.sync_win32_chrome();
                if self.config.viewer.always_on_top
                    && always_on_top_supported(self.backend)
                    && let Some(win) = id
                {
                    return window::set_level(win, window::Level::AlwaysOnTop);
                }
                Task::none()
            }
            Message::Tick(now) => self.poll_workers(now),
            Message::GlobalEvent(ev) => self.handle_global_event(ev),
            Message::Canvas(ev) => self.handle_canvas_event(ev),
            Message::OpenFileDialog => self.open_file_dialog(),
            Message::TriggerAction(action) => self.handle_action(action),
            Message::SelectCatalogIndex(idx) => {
                if let Some(entry) = self.catalog.select_index(idx) {
                    let path = entry.path.clone();
                    return self.begin_load_file(path, TargetPage::First);
                }
                Task::none()
            }
            Message::SelectPage(page) => self.select_page(page),
            Message::PageInputSubmit => {
                if let Ok(num) = self.page_input_value.parse::<usize>()
                    && num >= 1
                {
                    if self.is_multipage_active() && self.filmstrip_tab == FilmstripTab::Pages {
                        let target = (num - 1).min(self.total_pages().saturating_sub(1));
                        return self.select_page(target);
                    }
                    if !self.catalog.is_empty() {
                        let target = (num - 1).min(self.catalog.len().saturating_sub(1));
                        if let Some(entry) = self.catalog.select_index(target) {
                            let path = entry.path.clone();
                            return self.begin_load_file(path, TargetPage::First);
                        }
                    }
                }
                self.sync_page_input();
                Task::none()
            }
            Message::SetZoomPercent(pct) => {
                let scale = f64::from(pct.clamp(10, 1600)) / 100.0;
                if self.is_pdf_active() {
                    return self.apply_pdf_zoom(None, false, |fitter, vp, reserved| {
                        fitter.set_manual_scale(scale, vp, reserved);
                    });
                }
                self.fitter.set_manual_scale(
                    scale,
                    self.viewport_size,
                    ReservedSpace::default(),
                );
                self.schedule_svg_rerender();
                Task::none()
            }
            Message::SetFilmstripTab(tab) => {
                self.filmstrip_tab = tab;
                self.sync_page_input();
                self.sync_tiff_page_thumbs();
                self.ensure_filmstrip_item_visible(true)
            }
            Message::SetPdfViewMode(mode) => {
                self.config.viewer.pdf_view_mode = mode;
                self.refresh_pdf_view_mode()
            }
            Message::TogglePdfCoverSeparate => {
                self.config.viewer.pdf_cover_separate = !self.config.viewer.pdf_cover_separate;
                self.refresh_pdf_view_mode()
            }
            Message::CycleBackdrop => self.handle_action(ActionId::CycleBackdrop),
            Message::ToggleFilmstrip => self.handle_action(ActionId::ToggleFilmstrip),
            Message::ToggleProperties => self.handle_action(ActionId::ToggleProperties),
            Message::ToggleAlwaysOnTop => self.toggle_always_on_top(),
            Message::ToggleFullscreen => self.toggle_fullscreen(),
            Message::RunToolAction(tool) => self.run_tool_action(tool),
            Message::ToggleSlideshow => self.handle_action(ActionId::ToggleSlideshow),
            Message::SetSlideshowInterval(secs) => {
                self.config.viewer.slideshow_interval_secs = secs.clamp(1, 300);
                self.slideshow_elapsed = 0.0;
                self.active_popover = None;
                self.persist();
                Task::none()
            }
            Message::CopyFilePath => {
                if let Some(path) = &self.active_path
                    && copy_text(&path.to_string_lossy()).is_ok()
                {
                    self.show_toast(ToastTone::Success, t!("msg.copied_path"), None);
                }
                Task::none()
            }
            Message::OpenContainingFolder => {
                if let Some(parent) = self.active_path.as_deref().and_then(Path::parent) {
                    let _ = open_local_path(parent);
                }
                Task::none()
            }
            other => self.update_window_and_async(other),
        }
    }

    fn run_tool_action(&mut self, tool: ToolActionId) -> Task<Message> {
        self.active_popover = None;
        match tool {
            ToolActionId::Properties => self.handle_action(ActionId::ToggleProperties),
            ToolActionId::DeleteToTrash => self.handle_action(ActionId::DeleteToTrash),
            ToolActionId::RotateLeft => {
                self.apply_view_transform_change(ViewTransform::rotate_ccw);
                Task::none()
            }
            ToolActionId::RotateRight => {
                self.apply_view_transform_change(ViewTransform::rotate_cw);
                Task::none()
            }
            ToolActionId::FlipHorizontal => {
                self.apply_view_transform_change(ViewTransform::flip_horizontal);
                Task::none()
            }
            other => {
                let ver = other.planned_version().unwrap_or("v0.2");
                self.show_toast(
                    ToastTone::Info,
                    t!("msg.future_feature"),
                    Some(ver.to_string()),
                );
                Task::none()
            }
        }
    }

    fn view_osd_pill<'a>(ui: &UiTheme, osd_text: &str) -> Element<'a, Message> {
        let osd_surface = ui.palette.overlay_surface.to_iced();
        let osd_label = ui.palette.overlay_text.to_iced();
        let osd_border = ui.palette.overlay_border.to_iced();
        let pill = container(
            text(osd_text.to_string())
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.tabular)
                .color(osd_label),
        )
        .padding(Padding::from([4.0, 12.0]))
        .style(move |_| container::Style {
            background: Some(Background::Color(osd_surface)),
            border: Border {
                color: osd_border,
                width: 1.0,
                radius: 999.0.into(),
            },
            ..container::Style::default()
        });
        container(pill)
            .width(Length::Fill)
            .padding(Padding::from([12.0, 0.0]))
            .align_x(Horizontal::Center)
            .into()
    }

    pub(crate) fn view_viewport(&self, ui: &UiTheme) -> Element<'_, Message> {
        let fit = self
            .fitter
            .compute(self.viewport_size, ReservedSpace::default());

        let content = if let Some(layout) = &self.pdf_layout {
            CanvasContent::Pdf(PdfDrawData {
                layout,
                scroll_x: self.pdf_scroll_x,
                scroll_y: self.pdf_scroll_y,
                current_page: self.current_page,
                rendered_pages: &self.pdf_rendered,
                thumb_pages: &self.pdf_thumbs,
                region_overlays: &self.pdf_regions,
            })
        } else if let Some(handle) = &self.active_handle {
            let overlay = self
                .svg_overlay
                .as_ref()
                .map(|ov| (&ov.handle, ov.region_uv));
            CanvasContent::Image {
                handle,
                overlay,
                fit,
            }
        } else {
            CanvasContent::Empty
        };

        let pdf_can_pan = self.pdf_layout.as_ref().is_some_and(|layout| {
            let pad2 = PDF_VIEWPORT_PADDING * 2.0;
            layout.total_width + pad2 > self.viewport_size.width as f32
                || layout.total_height + pad2 > self.viewport_size.height as f32
        });
        let can_pan = if self.is_pdf_active() {
            pdf_can_pan
        } else {
            fit.can_pan
        };

        let canvas_view: Element<'_, Message> = container(
            Canvas::new(ViewerCanvas {
                ui: *ui,
                backdrop: self.config.viewer.backdrop,
                content,
                can_pan,
                space_held: self.space_held,
                track_pointer_activity: self.fullscreen,
                track_edge_hover: self.config.viewer.edge_nav_mode == EdgeNavMode::Hover,
                on_event: Message::Canvas,
            })
            .width(Length::Fill)
            .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .clip(true)
        .into();

        let mut layers = stack![canvas_view];

        if self.active_handle.is_none() && self.pdf_layout.is_none() && !self.is_loading {
            layers = layers.push(self.view_empty_state(ui));
        }

        for edge_btn in view_edge_nav_buttons(self, ui) {
            layers = layers.push(edge_btn);
        }

        if let Some(floating) = view_floating_toolbar(self, ui) {
            layers = layers.push(floating);
        }

        if let Some((osd_text, _)) = &self.osd_message {
            layers = layers.push(Self::view_osd_pill(ui, osd_text));
        }

        if self.drop_hovered {
            layers = layers.push(Self::view_drop_overlay(ui));
        }

        layers.into()
    }

    fn view_drop_overlay<'a>(ui: &UiTheme) -> Element<'a, Message> {
        let accent = ui.palette.accent.to_iced();
        let scrim = ui.palette.shadow_color.to_iced_alpha(0.6);
        let drop_radius = ui.tokens.radius.lg;
        let overlay = container(
            column![
                icon(IconName::FolderOpen, 36.0, accent),
                text(t!("empty.drop_hint").into_owned())
                    .size(ui.tokens.text.section)
                    .font(ui.tokens.fonts.semibold)
                    .color(ui.palette.overlay_text.to_iced()),
            ]
            .spacing(ui.tokens.spacing.sm)
            .align_x(Horizontal::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .style(move |_| container::Style {
            background: Some(Background::Color(scrim)),
            border: Border {
                color: accent,
                width: 2.0,
                radius: drop_radius.into(),
            },
            ..container::Style::default()
        });
        container(overlay)
            .padding(14.0)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn view_empty_state(&self, ui: &UiTheme) -> Element<'_, Message> {
        let content = if let Some(err) = &self.load_error {
            column![
                icon(IconName::Warning, 36.0, ui.palette.danger.to_iced()),
                text(err.clone())
                    .size(ui.tokens.text.body)
                    .color(ui.palette.text_primary.to_iced()),
                action_button(
                    ui,
                    t!("empty.open_btn"),
                    Some(IconName::FolderOpen),
                    ButtonTone::Primary,
                    Some(Message::OpenFileDialog),
                ),
            ]
            .spacing(ui.tokens.spacing.md)
            .align_x(Horizontal::Center)
        } else {
            column![
                icon(IconName::Image, 44.0, ui.palette.text_muted.to_iced()),
                text(t!("empty.title").into_owned())
                    .size(ui.tokens.text.section)
                    .font(ui.tokens.fonts.semibold)
                    .color(ui.palette.text_primary.to_iced()),
                text(t!("empty.hint").into_owned())
                    .size(ui.tokens.text.caption)
                    .color(ui.palette.text_muted.to_iced()),
                Space::new().height(Length::Fixed(ui.tokens.spacing.xs)),
                action_button(
                    ui,
                    t!("empty.open_btn"),
                    Some(IconName::FolderOpen),
                    ButtonTone::Primary,
                    Some(Message::OpenFileDialog),
                ),
            ]
            .spacing(ui.tokens.spacing.xs)
            .align_x(Horizontal::Center)
        };

        container(content)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center)
            .into()
    }

    pub fn view(&self) -> Element<'_, Message> {
        let ui = self.ui_theme();

        let main_shell: Element<'_, Message> = if self.fullscreen {
            let mut fs_layers = stack![self.view_viewport(&ui)];
            if self.fullscreen_bar_visible {
                fs_layers = fs_layers.push(view_fullscreen_capsule(self, &ui));
            }
            fs_layers.into()
        } else {
            let props_overlay = self.window_size.width < 900.0;
            let mut body_row = Row::new().width(Length::Fill).height(Length::Fill);
            if self.filmstrip_visible {
                body_row = body_row.push(view_left_filmstrip(self, &ui));
            }
            body_row = body_row.push(self.view_viewport(&ui));
            if self.config.ui_layout.show_properties_panel && !props_overlay {
                body_row = body_row.push(view_properties_panel(self, &ui, false));
            }
            let body_area: Element<'_, Message> =
                if self.config.ui_layout.show_properties_panel && props_overlay {
                    let right_overlay = container(view_properties_panel(self, &ui, true))
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .align_x(Horizontal::Right);
                    stack![body_row, right_overlay].into()
                } else {
                    body_row.into()
                };

            let mut root_col = column![view_top_bar(self, &ui), body_area]
                .width(Length::Fill)
                .height(Length::Fill);
            if self.edit_ui_mode {
                root_col = root_col.push(view_edit_ui_banner(&ui));
            }

            if self.config.ui_layout.bottom_bar_style == BottomBarStyle::Capsule
                && !self.edit_ui_mode
            {
                let capsule_overlay = container(view_bottom_bar(self, &ui))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .padding(Padding {
                        top: 0.0,
                        right: 0.0,
                        bottom: 14.0,
                        left: 0.0,
                    })
                    .align_y(Vertical::Bottom);
                stack![root_col, capsule_overlay].into()
            } else {
                root_col.push(view_bottom_bar(self, &ui)).into()
            }
        };

        let mut layers = stack![main_shell];

        if let Some(kind) = self.active_popover {
            layers = layers.push(view_active_popover(self, &ui, kind));
        }
        if self.settings_open {
            layers = layers.push(view_settings_overlay(self, &ui));
        }
        if self.settings_reset_confirm {
            layers = layers.push(view_reset_all_confirm_dialog(&ui));
        }
        if let Some(toast) = &self.toast {
            let toast_el = container(toast_card(
                &ui,
                toast.tone,
                toast.title.clone(),
                toast.body.clone(),
                Some(Message::DismissToast),
            ))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Horizontal::Right)
            .align_y(Vertical::Bottom)
            .padding(ui.tokens.spacing.lg);
            layers = layers.push(toast_el);
        }

        layers.into()
    }
}
