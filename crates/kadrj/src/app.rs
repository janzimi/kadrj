//! Main KadrJ application state, non-blocking startup (`Window -> Image -> Navigation`),
//! worker polling, input dispatch, and window lifecycle.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
#[cfg(not(windows))]
use std::process::Command;
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use iced::alignment::{Horizontal, Vertical};
use iced::widget::image::{Allocation, Handle as ImageHandle, allocate as allocate_image};
use iced::widget::scrollable::{AbsoluteOffset, Viewport as ScrollViewport};
use iced::widget::{Canvas, Row, Space, column, container, operation, row, stack, text};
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
    EditPanelPosition, FallbackSortField, FileManagerSort, FileNavBoundaryMode, FileStateStore,
    FileViewState, FilmstripThumbSize, FloatingBarOrientation, FullscreenClickNav,
    ImageDefaultZoom, KadrjConfig, KeymapConfig, KeymapPreset, LanguageMode, MAX_EDGE_NAV_SIZE_PX,
    MAX_FIXED_WINDOW_HEIGHT, MAX_FIXED_WINDOW_WIDTH, MAX_FLOATING_AUTOHIDE_SECS,
    MAX_SIDEBAR_WIDTH_PX, MIN_EDGE_NAV_SIZE_PX, MIN_FIXED_WINDOW_HEIGHT, MIN_FIXED_WINDOW_WIDTH,
    MIN_SIDEBAR_WIDTH_PX, PdfDefaultZoom, PdfModeSwitcherStyle, PdfViewMode, PhysicalRect,
    ResizerFormat, ResizerResizeMode, SavedZoomMode, SidebarDefaultTab, SidebarDocAutoOpen,
    StartupConfigLoader, SystemPrefs, SystemTheme, TaskbarProgress, TaskbarState, ThemePreference,
    UiShadowLevel, WheelAction, Win32Chrome, WindowBehaviorMode, always_on_top_supported,
    capture_window_placement, copy_rgba_image, copy_text, detect_display_backend,
    detect_preloader_budget_bytes, detect_system_prefs, folder_position_state, move_to_trash,
    open_allowed_url, open_local_path, paste_rgba_image, query_folder_sort_async, query_monitors,
};
use kadrj_resizer::{OutputFormat, ResizeMode};
use kadrj_ui::{
    ACCENT_PRESETS, ButtonTone, DEFAULT_ACCENT, IconName, MAX_UI_SCALE_PERCENT,
    MIN_UI_SCALE_PERCENT, ThemePalette, ThemeVariant, ToastTone, UiTheme, UiTokens, action_button,
    icon, toast_card,
};
use kadrj_viewer::{
    ActionId, Binding, CatalogSort, CropPreset, CropUnits, DEFAULT_SVG_MAX_RENDER_SIDE,
    DEFAULT_ZOOM_STEP, DecodedMedia, DocExportKind, EditOp, FitResult, FolderCatalog,
    FolderWatcher, ImageFitter, InputMode, Keymap, MAX_COMPRESS_SIDE, MAX_PDF_COMPRESS_DPI,
    MIN_PDF_COMPRESS_DPI, MediaKind, MediaProperties, MouseButton, MouseInput, OrientedRect,
    PdfExportScope, PdfExportSizeMode, PdfQualityProfile, PdfSaveMode, PhysicalKey, PreloadOutcome,
    Preloader, QatActionId, ReservedSpace, ResizePreset, ResizePresetAxis, ResizeUnits, RgbaFrame,
    SizeUnits, TargetPage, TitleContext, TitleToken, ToolActionId, ViewportSize, WatchEvent,
    ZoomMode, classify_path, decode_image_path, format_label_from_path, format_title,
    read_properties, reorder_tool_action, reset_bottom_bar_layout, set_action_placement,
    toggle_qat_action, toggle_token,
};
use rust_i18n::t;

use crate::bottom_bar::{view_bottom_bar, view_edit_ui_banner, view_fullscreen_capsule};
use crate::compress_flow::{CompressEstimateResult, CompressState, LiveCompressResult};
use crate::compress_panel::view_compress_panel;
use crate::edit_canvas::{EditOverlay, EditOverlayCanvas};
use crate::edit_flow::{
    ActiveEditModeKind, EditSaveResult, EditState, PendingUnsavedAction,
    filter_edit_mode_for_file_switch,
};
use crate::edit_panels::view_active_edit_panel;
use crate::input::{map_modifiers, map_physical_key};
use crate::overlays::{
    floating_toolbar_bounds_size, floating_toolbar_origin, px_to_floating_rel,
    rel_permille_from_ratio, view_active_popover, view_boundary_nav_confirm_dialog,
    view_edge_nav_buttons, view_floating_toolbar, view_unsaved_edits_dialog,
};
use crate::pdf_compress_flow::{
    PdfCompressCommitResult, PdfCompressEstimateResult, TiffPdfExportResult, TiffPdfPreviewResult,
};
use crate::pdf_compress_panel::view_progress_overlay;
use crate::pdf_export_flow::PdfExportCompletedResult;
use crate::settings_sections::parse_hex_accent;
use crate::settings_view::{
    SettingsTab, reset_tab_defaults, view_reset_all_confirm_dialog, view_settings_overlay,
};
use crate::sidebars::{
    filmstrip_item_span, filmstrip_scroll_id, view_left_filmstrip, view_properties_panel,
};
use crate::thumb_worker::{FileThumbWorker, MAX_FILE_THUMB_SIDE, downscale_rgba};
use crate::top_bar::{top_bar_chrome_metrics, view_top_bar, view_window_resize_border};
use crate::viewer_canvas::{
    CanvasContent, CanvasEvent, EdgeHoverZone, PDF_VIEWPORT_PADDING, PdfDrawData, ViewerCanvas,
    pdf_layout_origin,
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
pub(crate) const PDF_RESERVED: ReservedSpace = ReservedSpace::new(20.0, 20.0, 20.0, 20.0);
const EDIT_RESERVED: ReservedSpace = ReservedSpace::new(24.0, 24.0, 24.0, 24.0);
const FULLSCREEN_HIDE_SECS: u64 = 2;
const OSD_VISIBLE_MS: u64 = 1200;
const TOAST_VISIBLE_SECS: u64 = 3;
const FILE_STATES_SAVE_DEBOUNCE_MS: u64 = 1500;
const WINDOW_PLACEMENT_DEBOUNCE_MS: u64 = 500;
pub(crate) const GPU_SYNC_UPLOAD_LIMIT: usize = 1_500_000;
const TOP_MENU_HOVER_OPEN_MS: u64 = 120;
const HOVER_MENU_CLOSE_GRACE_MS: u64 = 180;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopoverKind {
    File,
    Qat,
    Zoom,
    PdfModes,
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
    SetPdfModeSwitcherStyle(PdfModeSwitcherStyle),
    TogglePdfCoverSeparate,
    TogglePdfHighlightCurrentPage,
    CycleBackdrop,
    ToggleFilmstrip,
    SetFilmstripTab(FilmstripTab),
    ToggleProperties,
    ToggleAlwaysOnTop,
    ToggleFullscreen,
    ToggleInlineMenu,
    TopMenuTriggerHover(bool),
    TopMenuAreaHover(bool),
    TopMenuSubHover(Option<PopoverKind>),
    OpenTopSubmenu(PopoverKind),
    TopPopoverHover(bool),
    TogglePdfModesPopover,
    PdfSwitcherHover(bool),
    PdfPopoverHover(bool),
    OpenPopover(PopoverKind),
    CloseOverlays,
    ToggleEditUiMode,
    ResetBottomBarLayout,
    SetBottomBarStyle(BottomBarStyle),
    SetPanelShadows(UiShadowLevel),
    ToggleQat(QatActionId),
    SetActionPlacement(ToolActionId, ActionPlacement),
    MatrixDragStart(ToolActionId),
    MatrixDragOver(ToolActionId),
    ToggleFloatingToolbar,
    ToggleFloatingOrientation,
    SetFloatingOrientation(FloatingBarOrientation),
    ToggleFloatingShowOrient,
    ToggleFloatingShowSettings,
    SetFloatingAutohideSecs(u16),
    FloatingBarHover(bool),
    FloatingBarDragStart,
    ResetFloatingToolbarPosition,
    SetEditPanelPosition(EditPanelPosition),
    ToggleKeepEditModeOnFileSwitch,
    EdgeNavBtnHover(EdgeHoverZone),
    ConfirmBoundaryNav,
    CancelBoundaryNav,
    RunToolAction(ToolActionId),
    ToggleSlideshow,
    SetSlideshowInterval(u16),
    SetSlideshowIntervalLive(u16),
    CopyFilePath,
    OpenContainingFolder,
    WindowDrag,
    WindowDragResize(window::Direction),
    WindowMaximizedSynced(bool),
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
    SetWindowBehavior(WindowBehaviorMode),
    SetFixedWindowWidth(String),
    SetFixedWindowHeight(String),
    ToggleResetZoomOnWindowShrink,
    ToggleRememberFileState,
    ClearFileStates,
    ToggleBackupOriginalToTrash,
    ToggleShowHints,
    SetDefaultImageZoom(ImageDefaultZoom),
    SetDefaultPdfZoom(PdfDefaultZoom),
    SetNavBoundaryImages(FileNavBoundaryMode),
    SetNavBoundaryTiff(FileNavBoundaryMode),
    SetNavBoundaryPdf(FileNavBoundaryMode),
    ToggleSingleInstance,
    #[cfg(not(windows))]
    ToggleLinuxDecorations,
    ToggleTaskbarProgress,
    ToggleFollowFmSort,
    SetFallbackSortField(FallbackSortField),
    ToggleFallbackSortDesc,
    ToggleLoopFolder,
    SetSlideshowIntervalInput(String),
    ToggleSlideshowLoop,
    SetResizerFormat(ResizerFormat),
    SetResizerResizeMode(ResizerResizeMode),
    SetResizerTargetWidth(String),
    SetResizerQuality(u8),
    ToggleResizerNoUpscale,
    ToggleResizerDeleteOriginals,
    SetResizerPdfDpi(String),
    SetResizerPdfExportDpi(String),
    SetResizerPdfQuality(u8),
    ToggleResizerPdfReplace,
    ToggleResizerPdfMultipageFolder,
    ToggleResizerDeletePdfOriginals,
    ToggleResizerEnableImagesToPdf,
    ToggleResizerImagesToPdfUseOriginals,
    ToggleResizerEnableTiffToPdf,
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
    SetSidebarDocAutoOpen(SidebarDocAutoOpen),
    ToggleSidebarAutoOpenOnEdit,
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
    ImageFrameAllocated {
        seq: u64,
        generation: u64,
        allocation: Option<Allocation>,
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
    SaveAsDialogPicked(Option<PathBuf>),
    EditSaveCompleted(EditSaveResult),
    CompressEstimateReady(CompressEstimateResult),
    CompressPreviewAllocated {
        seq: u64,
        generation: u64,
        dims: (u32, u32),
        handle: ImageHandle,
        allocation: Option<Allocation>,
    },
    CompressSaveAsPicked(Option<PathBuf>),
    LiveCompressCompleted(LiveCompressResult),
    UnsavedEditsSave,
    UnsavedEditsDiscard,
    UnsavedEditsCancel,
    EditSetCropPreset(CropPreset),
    EditSetCropUnits(CropUnits),
    EditCropWidthChanged(String),
    EditCropHeightChanged(String),
    EditToggleHorizonLineMode,
    EditSetHorizonDegrees(f32),
    EditStepHorizon(i32),
    EditToggleHorizonAutoCrop,
    EditResetTool,
    EditApplyTool,
    EditCancelTool,
    CompressSetFormat(OutputFormat),
    CompressSetUnits(ResizeUnits),
    CompressSetPresetAxis(ResizePresetAxis),
    CompressApplyPreset(Option<ResizePreset>),
    CompressSetSizeSlider(u32),
    CompressSliderReleased,
    CompressWidthChanged(String),
    CompressHeightChanged(String),
    CompressToggleLockAspect,
    CompressSetQuality(u8),
    CompressToggleNoUpscale,
    CompressToggleCompareOriginal,
    CompressToggleReplaceOriginal,
    CompressSaveExplorerDefaults,
    CompressReset,
    CompressCancel,
    CompressCommit,
    CompressToggleSaveNextTo,
    PdfCompressDpiChanged(String),
    PdfCompressApplyProfile(PdfQualityProfile),
    PdfCompressSetQuality(u8),
    PdfCompressQualityReleased,
    PdfCompressSetSaveMode(PdfSaveMode),
    PdfCompressToggleCompare,
    PdfCompressEstimateReady(PdfCompressEstimateResult),
    PdfCompressPreviewAllocated {
        seq: u64,
        generation: u64,
        page_index: usize,
        handle: ImageHandle,
        allocation: Option<Allocation>,
    },
    PdfCompressSaveDefaults,
    PdfCompressReset,
    PdfCompressCommit,
    PdfCompressSaveAsPicked(Option<PathBuf>),
    PdfCompressCommitted(PdfCompressCommitResult),
    OpenTiffPdfExport,
    OpenTiffExport,
    TiffPdfApplyProfile(PdfQualityProfile),
    TiffPdfDpiChanged(String),
    TiffPdfSetQuality(u8),
    TiffPdfQualityReleased,
    TiffPdfToggleSaveNextTo,
    TiffPdfSaveDefaults,
    TiffPdfPreviewReady(TiffPdfPreviewResult),
    TiffPdfPreviewAllocated {
        seq: u64,
        generation: u64,
        handle: ImageHandle,
        allocation: Option<Allocation>,
    },
    TiffPdfExportCommit,
    TiffPdfSaveAsPicked(Option<PathBuf>),
    TiffPdfExportCompleted(TiffPdfExportResult),
    OpenPdfCompress,
    OpenPdfExport,
    PdfExportSetFormat(OutputFormat),
    PdfExportSetQuality(u8),
    PdfExportSetSizeMode(PdfExportSizeMode),
    PdfExportApplyDpiPreset(u32),
    PdfExportDpiChanged(String),
    PdfExportPxChanged(String),
    PdfExportApplyPxTarget(Option<u32>),
    PdfExportSetResizeMode(ResizeMode),
    PdfExportSetScope(PdfExportScope),
    PdfExportToggleSaveNextTo,
    PdfExportToggleSubfolder,
    PdfExportSaveDefaults,
    PdfExportReset,
    PdfExportCommit,
    PdfExportTargetPicked(Option<PathBuf>),
    PdfExportCompleted(PdfExportCompletedResult),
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

#[derive(Default)]
pub(crate) struct SvgRenderState {
    pub(crate) overlay: Option<SvgOverlay>,
    pub(crate) last_region: Option<([i32; 4], u32, u32)>,
    pub(crate) debounce: Option<Instant>,
}

impl SvgRenderState {
    pub(crate) fn clear(&mut self) {
        self.overlay = None;
        self.last_region = None;
        self.debounce = None;
    }
}

pub(crate) struct AnimPlaybackState {
    pub(crate) frame_index: usize,
    pub(crate) paused: bool,
    pub(crate) last_step: Instant,
}

impl AnimPlaybackState {
    const fn new(now: Instant) -> Self {
        Self {
            frame_index: 0,
            paused: false,
            last_step: now,
        }
    }

    fn reset(&mut self) {
        self.frame_index = 0;
        self.paused = false;
        self.last_step = Instant::now();
    }
}

#[derive(Debug, Clone)]
pub(crate) enum PendingImageZoom {
    DefaultImage,
    SavedState(FileViewState),
    KeepIfSameDims,
    FitEdit { allow_upscale: bool },
    Unchanged,
}

struct PendingImageCommit {
    seq: u64,
    handle: ImageHandle,
    source: RgbaFrame,
    transformed: RgbaFrame,
    zoom: PendingImageZoom,
    autofit: bool,
    rerender_svg: bool,
}

pub(crate) enum StaleVisual {
    Image {
        handle: ImageHandle,
        _allocation: Option<Allocation>,
        fit: FitResult,
        backdrop: BackdropMode,
    },
    Pdf {
        layout: PdfDocumentLayout,
        scroll: (f32, f32),
        current_page: usize,
        rendered_pages: HashMap<usize, ImageHandle>,
        _rendered_allocs: HashMap<usize, Allocation>,
        thumb_pages: HashMap<usize, ImageHandle>,
        region_overlays: HashMap<usize, (ImageHandle, [f32; 4])>,
        _region_allocs: HashMap<usize, Allocation>,
    },
}

#[derive(Default)]
pub(crate) struct FrameTransitionState {
    pub(crate) active_allocation: Option<Allocation>,
    pub(crate) active_image_seq: u64,
    pending_image: Option<PendingImageCommit>,
    pub(crate) stale_visual: Option<StaleVisual>,
}

impl FrameTransitionState {
    pub(crate) fn pending_source(&self) -> Option<&RgbaFrame> {
        self.pending_image.as_ref().map(|p| &p.source)
    }

    pub(crate) fn pending_displayed(&self) -> Option<&RgbaFrame> {
        self.pending_image.as_ref().map(|p| &p.transformed)
    }
}

pub struct AppBoot {
    pub config: KadrjConfig,
    pub store: Option<ConfigStore>,
    pub pending_loader: Option<StartupConfigLoader>,
    pub states_rx: mpsc::Receiver<FileStateStore>,
    pub initial_size: Size,
    pub initial_maximized: bool,
    pub cli_target: Option<PathBuf>,
}

#[derive(Debug, Default)]
pub(crate) struct HoverMenusState {
    pub(crate) inline_menu_pinned: bool,
    pub(crate) suppress_top_hover_reopen: bool,
    pub(crate) top_menu_hovered: bool,
    pub(crate) top_popover_hovered: bool,
    pub(crate) top_menu_open_due: Option<Instant>,
    pub(crate) top_menu_close_due: Option<Instant>,
    pub(crate) pdf_switcher_pinned: bool,
    pub(crate) pdf_switcher_hovered: bool,
    pub(crate) pdf_popover_hovered: bool,
    pub(crate) pdf_popover_close_due: Option<Instant>,
}

impl HoverMenusState {
    const fn has_pending_timer(&self) -> bool {
        self.top_menu_open_due.is_some()
            || self.top_menu_close_due.is_some()
            || self.pdf_popover_close_due.is_some()
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct FloatingDragState {
    pub(crate) start_px: (f32, f32),
    pub(crate) anchor_cursor: Option<Point>,
    pub(crate) current_rel: (f32, f32),
    pub(crate) moved: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct FullscreenReturnState {
    pub(crate) path: Option<PathBuf>,
    pub(crate) fitter: ImageFitter,
    pub(crate) pdf_scroll: (f32, f32),
}

#[derive(Debug, Clone)]
pub(crate) struct PendingBoundaryNav {
    pub(crate) catalog_index: usize,
    pub(crate) file_name: String,
    pub(crate) target_page: TargetPage,
    pub(crate) forward: bool,
}

pub struct KadrjApp {
    pub(crate) window_id: Option<window::Id>,
    pub(crate) backend: DisplayBackend,
    pub(crate) pending_loader: Option<StartupConfigLoader>,
    pub(crate) store: Option<ConfigStore>,
    pub(crate) user_modified: bool,
    pub(crate) config: KadrjConfig,
    pub(crate) system_prefs: SystemPrefs,
    cached_ui_theme: UiTheme,
    pub(crate) keymap: Keymap,
    pub(crate) taskbar: TaskbarProgress,
    pub(crate) file_states: FileStateStore,
    pending_states_rx: Option<mpsc::Receiver<FileStateStore>>,
    pub(crate) file_states_save_due: Option<Instant>,
    pub(crate) pending_file_state: Option<FileViewState>,
    pub(crate) pending_tiff_state: Option<FileViewState>,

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
    pub(crate) frame_state: FrameTransitionState,
    pub(crate) edit: EditState,
    pub(crate) compress: CompressState,
    pub(crate) active_properties: Option<MediaProperties>,
    pub(crate) media_generation: u64,
    pub(crate) load_error: Option<String>,
    pub(crate) is_loading: bool,

    pub(crate) current_page: usize,
    pub(crate) pending_target_page: TargetPage,
    pub(crate) anim: AnimPlaybackState,
    pub(crate) svg_state: SvgRenderState,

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
    #[cfg(not(windows))]
    pub(crate) startup_linux_decorations: bool,
    pub(crate) win_chrome: Win32Chrome,
    pub(crate) win_max_hovered: bool,
    pub(crate) fullscreen: bool,
    pub(crate) fullscreen_bar_visible: bool,
    pub(crate) fullscreen_return: Option<FullscreenReturnState>,
    pub(crate) pending_pdf_scroll_restore: Option<(f32, f32)>,
    pub(crate) pending_autofit_dims: Option<(u32, u32)>,
    pub(crate) skip_next_shrink_reset: bool,
    window_placement_save_due: Option<Instant>,
    pub(crate) last_pointer_move: Instant,
    pub(crate) drop_hovered: bool,

    pub(crate) slideshow_playing: bool,
    pub(crate) slideshow_elapsed: f32,
    pub(crate) last_tick: Instant,

    pub(crate) inline_menu_open: bool,
    pub(crate) hover_menus: HoverMenusState,
    pub(crate) active_popover: Option<PopoverKind>,
    pub(crate) edit_ui_mode: bool,
    pub(crate) matrix_drag_action: Option<ToolActionId>,
    pub(crate) floating_drag: Option<FloatingDragState>,
    pub(crate) floating_bar_hovered: bool,
    pub(crate) floating_bar_visible: bool,
    floating_bar_hide_due: Option<Instant>,
    pub(crate) settings_open: bool,
    pub(crate) settings_tab: SettingsTab,
    pub(crate) settings_search: String,
    pub(crate) settings_accent_hex: String,
    pub(crate) settings_fixed_width: String,
    pub(crate) settings_fixed_height: String,
    pub(crate) settings_resizer_width: String,
    pub(crate) settings_pdf_dpi: String,
    pub(crate) settings_pdf_export_dpi: String,
    pub(crate) settings_accent_picker_open: bool,
    pub(crate) settings_reset_confirm: bool,
    pub(crate) pending_boundary_nav: Option<PendingBoundaryNav>,
    pub(crate) filmstrip_visible: bool,
    pub(crate) filmstrip_auto_opened_by_edit: bool,
    pub(crate) filmstrip_tab: FilmstripTab,
    pub(crate) filmstrip_scroll_state: Option<(f32, f32)>,
    pub(crate) filmstrip_last_revealed: Option<(bool, usize)>,
    pub(crate) filmstrip_scroll_pending: bool,
    pub(crate) page_input_value: String,
    pub(crate) last_canvas_window_cursor: Option<Point>,
    pub(crate) context_menu_pos: Option<Point>,
    pub(crate) edge_nav_hover: EdgeHoverZone,
    pub(crate) edge_nav_btn_hover: EdgeHoverZone,

    pub(crate) held_modifiers: kadrj_viewer::Modifiers,
    pub(crate) space_held: bool,
    pub(crate) osd_message: Option<(String, Instant)>,
    toast: Option<ActiveToast>,
}

pub fn apply_locale(mode: LanguageMode) {
    rust_i18n::set_locale(mode.resolve().code());
}

fn sync_linux_maximized_task(window_id: Option<window::Id>) -> Task<Message> {
    if cfg!(windows) {
        Task::none()
    } else {
        window_id.map_or_else(Task::none, |id| {
            window::is_maximized(id).map(Message::WindowMaximizedSynced)
        })
    }
}

fn filter_global_event(
    event: Event,
    status: iced::event::Status,
    include_cursor_move: bool,
    include_mouse_press: bool,
) -> Option<Message> {
    match event {
        Event::Window(
            window::Event::Resized(_)
            | window::Event::Moved(_)
            | window::Event::Unfocused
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
        Event::Mouse(iced::mouse::Event::CursorMoved { .. }) if include_cursor_move => {
            Some(Message::GlobalEvent(event))
        }
        Event::Mouse(iced::mouse::Event::ButtonPressed(_)) if include_mouse_press => {
            Some(Message::GlobalEvent(event))
        }
        Event::Keyboard(keyboard::Event::KeyPressed { .. })
            if status != iced::event::Status::Captured =>
        {
            Some(Message::GlobalEvent(event))
        }
        _ => None,
    }
}

fn listen_events_idle(
    event: Event,
    status: iced::event::Status,
    _id: window::Id,
) -> Option<Message> {
    filter_global_event(event, status, false, false)
}

fn listen_events_menu_open(
    event: Event,
    status: iced::event::Status,
    _id: window::Id,
) -> Option<Message> {
    filter_global_event(event, status, false, true)
}

fn listen_events_dragging(
    event: Event,
    status: iced::event::Status,
    _id: window::Id,
) -> Option<Message> {
    filter_global_event(event, status, true, false)
}

struct BootInit {
    config: KadrjConfig,
    store: Option<ConfigStore>,
    pending_loader: Option<StartupConfigLoader>,
    file_states: FileStateStore,
    pending_states_rx: Option<mpsc::Receiver<FileStateStore>>,
    initial_size: Size,
    viewport_size: ViewportSize,
    initial_maximized: bool,
    #[cfg(not(windows))]
    startup_linux_decorations: bool,
    initial_filmstrip: bool,
    initial_accent_hex: String,
    initial_fixed_width: String,
    initial_fixed_height: String,
    initial_resizer_width: String,
    initial_pdf_dpi: String,
    initial_pdf_export_dpi: String,
    floating_bar_hide_due: Option<Instant>,
    system_prefs: SystemPrefs,
    cached_ui_theme: UiTheme,
    backend: DisplayBackend,
    keymap: Keymap,
    preloader: Preloader<DecodedMedia>,
    pdf_cache: PdfPageCache,
    taskbar: TaskbarProgress,
    now: Instant,
}

impl KadrjApp {
    pub fn boot(boot: AppBoot) -> (Self, Task<Message>) {
        let system_prefs = detect_system_prefs();
        let backend = detect_display_backend();
        apply_locale(boot.config.language);

        let cached_ui_theme = Self::compute_ui_theme(&boot.config, system_prefs);
        let keymap = Keymap::from_config(&boot.config.keymap, &boot.config.viewer);
        let budget = detect_preloader_budget_bytes();
        let preloader = Preloader::spawn(budget, |path| {
            decode_image_path(path).map_err(|err| err.to_string())
        });
        let pdf_cache = PdfPageCache::spawn(budget);
        let taskbar = TaskbarProgress::new(boot.config.viewer.taskbar_progress);
        let (file_states, pending_states_rx) = match boot.states_rx.try_recv() {
            Ok(loaded) => (loaded, None),
            Err(mpsc::TryRecvError::Empty) => {
                (FileStateStore::empty_default(), Some(boot.states_rx))
            }
            Err(mpsc::TryRecvError::Disconnected) => (FileStateStore::empty_default(), None),
        };
        let initial_filmstrip = boot.config.ui_layout.show_left_filmstrip;
        #[cfg(not(windows))]
        let startup_linux_decorations = boot.config.viewer.linux_system_decorations;
        let initial_accent_hex = boot
            .config
            .accent_color
            .clone()
            .unwrap_or_else(|| DEFAULT_ACCENT.to_hex());
        let initial_fixed_width = boot.config.viewer.fixed_window_width.to_string();
        let initial_fixed_height = boot.config.viewer.fixed_window_height.to_string();
        let initial_resizer_width = boot.config.resizer.target_width.to_string();
        let initial_pdf_dpi = boot.config.resizer.pdf_compress_dpi.to_string();
        let initial_pdf_export_dpi = boot.config.resizer.pdf_export_dpi.to_string();
        let now = Instant::now();
        let autohide_secs = boot.config.ui_layout.floating_toolbar_autohide_secs;
        let floating_bar_hide_due =
            (autohide_secs > 0).then(|| now + Duration::from_secs(u64::from(autohide_secs)));
        let viewport_size = ViewportSize::new(
            f64::from(boot.initial_size.width),
            f64::from(boot.initial_size.height),
        );
        let app = Self::from_boot(BootInit {
            config: boot.config,
            store: boot.store,
            pending_loader: boot.pending_loader,
            file_states,
            pending_states_rx,
            initial_size: boot.initial_size,
            viewport_size,
            initial_maximized: boot.initial_maximized,
            #[cfg(not(windows))]
            startup_linux_decorations,
            initial_filmstrip,
            initial_accent_hex,
            initial_fixed_width,
            initial_fixed_height,
            initial_resizer_width,
            initial_pdf_dpi,
            initial_pdf_export_dpi,
            floating_bar_hide_due,
            system_prefs,
            cached_ui_theme,
            backend,
            keymap,
            preloader,
            pdf_cache,
            taskbar,
            now,
        });
        let init_tasks = Task::batch([
            window::oldest().map(Message::WindowIdReady),
            Task::done(Message::BootstrapTarget(boot.cli_target)),
        ]);
        (app, init_tasks)
    }

    fn from_boot(init: BootInit) -> Self {
        Self {
            window_id: None,
            backend: init.backend,
            pending_loader: init.pending_loader,
            store: init.store,
            user_modified: false,
            config: init.config,
            system_prefs: init.system_prefs,
            cached_ui_theme: init.cached_ui_theme,
            keymap: init.keymap,
            taskbar: init.taskbar,
            file_states: init.file_states,
            pending_states_rx: init.pending_states_rx,
            file_states_save_due: None,
            pending_file_state: None,
            pending_tiff_state: None,
            catalog: FolderCatalog::default(),
            catalog_rx: None,
            fm_sort_rx: None,
            watcher: None,
            preloader: init.preloader,
            pdf_cache: init.pdf_cache,
            file_thumb_worker: FileThumbWorker::spawn(),
            file_thumb_generation: 0,
            file_thumbs: HashMap::new(),
            tiff_thumbs: HashMap::new(),
            active_path: None,
            active_media: None,
            active_handle: None,
            source_rgba: None,
            active_rgba: None,
            frame_state: FrameTransitionState::default(),
            edit: EditState::default(),
            compress: CompressState::default(),
            active_properties: None,
            media_generation: 0,
            load_error: None,
            is_loading: false,
            current_page: 0,
            pending_target_page: TargetPage::First,
            anim: AnimPlaybackState::new(init.now),
            svg_state: SvgRenderState::default(),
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
            pdf_wheel_accum: (0.0, init.now),
            pdf_scroll_x: 0.0,
            pdf_scroll_y: 0.0,
            fitter: ImageFitter::default(),
            viewport_size: init.viewport_size,
            window_pos: (0, 0),
            window_size: init.initial_size,
            window_maximized: init.initial_maximized,
            #[cfg(not(windows))]
            startup_linux_decorations: init.startup_linux_decorations,
            win_chrome: Win32Chrome::new(),
            win_max_hovered: false,
            fullscreen: false,
            fullscreen_bar_visible: true,
            fullscreen_return: None,
            pending_pdf_scroll_restore: None,
            pending_autofit_dims: None,
            skip_next_shrink_reset: false,
            window_placement_save_due: None,
            last_pointer_move: init.now,
            drop_hovered: false,
            slideshow_playing: false,
            slideshow_elapsed: 0.0,
            last_tick: init.now,
            inline_menu_open: false,
            hover_menus: HoverMenusState::default(),
            active_popover: None,
            edit_ui_mode: false,
            matrix_drag_action: None,
            floating_drag: None,
            floating_bar_hovered: false,
            floating_bar_visible: true,
            floating_bar_hide_due: init.floating_bar_hide_due,
            settings_open: false,
            settings_tab: SettingsTab::General,
            settings_search: String::new(),
            settings_accent_hex: init.initial_accent_hex,
            settings_fixed_width: init.initial_fixed_width,
            settings_fixed_height: init.initial_fixed_height,
            settings_resizer_width: init.initial_resizer_width,
            settings_pdf_dpi: init.initial_pdf_dpi,
            settings_pdf_export_dpi: init.initial_pdf_export_dpi,
            settings_accent_picker_open: false,
            settings_reset_confirm: false,
            pending_boundary_nav: None,
            filmstrip_visible: init.initial_filmstrip,
            filmstrip_auto_opened_by_edit: false,
            filmstrip_tab: FilmstripTab::Files,
            filmstrip_scroll_state: None,
            filmstrip_last_revealed: None,
            filmstrip_scroll_pending: false,
            page_input_value: "1".to_string(),
            last_canvas_window_cursor: None,
            context_menu_pos: None,
            edge_nav_hover: EdgeHoverZone::None,
            edge_nav_btn_hover: EdgeHoverZone::None,
            held_modifiers: kadrj_viewer::Modifiers::NONE,
            space_held: false,
            osd_message: None,
            toast: None,
        }
    }

    pub fn app_title(&self) -> String {
        let marker = if self.has_unsaved_edits() { "• " } else { "" };
        if let Some(path) = &self.active_path
            && let Some(name) = path.file_name()
        {
            return format!("{marker}{} — KadrJ", name.to_string_lossy());
        }
        format!("{marker}{}", t!("app.name"))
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

    fn compute_ui_theme(config: &KadrjConfig, system_prefs: SystemPrefs) -> UiTheme {
        let variant = match config.theme.resolve(system_prefs.theme) {
            SystemTheme::Light => ThemeVariant::Light,
            SystemTheme::Dark => match config.dark_variant {
                DarkVariant::Dark => ThemeVariant::Dark,
                DarkVariant::Gray => ThemeVariant::Gray,
            },
        };
        let palette = ThemePalette::from_hex(
            variant,
            config.accent_color.as_deref(),
            config.background_tint,
        );
        let tokens = UiTokens::new(config.ui_scale_percent, system_prefs.reduced_motion);
        UiTheme::new(palette, tokens)
    }

    fn refresh_ui_theme(&mut self) {
        self.cached_ui_theme = Self::compute_ui_theme(&self.config, self.system_prefs);
    }

    pub fn ui_theme(&self) -> UiTheme {
        self.cached_ui_theme
    }

    pub fn theme(&self) -> Theme {
        let palette = self.ui_theme().palette.to_iced_palette();
        Theme::custom("KadrJ".to_string(), palette)
    }

    fn is_animation_playing(&self) -> bool {
        !self.anim.paused
            && self.is_image_unedited()
            && !self.is_editing_tool_active()
            && !self.is_compress_panel_open()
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
            || self.filmstrip_scroll_pending
            || self.is_apply_blink_active()
            || self.pending_loader.is_some()
            || self.pending_states_rx.is_some()
            || self.catalog_rx.is_some()
            || self.fm_sort_rx.is_some()
            || self.pdf_zoom_debounce.is_some()
            || self.pdf_region_debounce.is_some()
            || self.svg_state.debounce.is_some()
            || self.osd_message.is_some()
            || self.toast.is_some()
            || (self.fullscreen && self.fullscreen_bar_visible)
            || self.hover_menus.has_pending_timer()
            || self.pdf_cache.has_pending_work()
            || self.file_thumb_worker.has_pending_work()
            || self.compress.has_pending_work();
        if has_fast_work {
            return Some(ACTIVE_POLL_MS);
        }
        (self.watcher.is_some()
            || self.file_states_save_due.is_some()
            || self.window_placement_save_due.is_some()
            || self.floating_bar_hide_due.is_some())
        .then_some(IDLE_WATCHER_POLL_MS)
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let events = if self.floating_drag.is_some() {
            iced::event::listen_with(listen_events_dragging)
        } else if self.inline_menu_open || self.active_popover == Some(PopoverKind::PdfModes) {
            iced::event::listen_with(listen_events_menu_open)
        } else {
            iced::event::listen_with(listen_events_idle)
        };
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

    pub(crate) fn sidebar_has_doc_tabs(&self) -> bool {
        self.is_multipage_active() || self.is_pdf_active()
    }

    fn should_auto_open_sidebar(&self, is_multipage: bool, is_pdf: bool) -> bool {
        match self.config.ui_layout.sidebar_doc_auto_open {
            SidebarDocAutoOpen::Off => false,
            SidebarDocAutoOpen::MultipageOnly => is_multipage,
            SidebarDocAutoOpen::AllDocuments => is_multipage || is_pdf,
        }
    }

    pub(crate) fn active_image_reserved_space(&self) -> ReservedSpace {
        if self.is_editing_tool_active() || self.is_compress_panel_open() {
            let capsule_bottom = !self.fullscreen
                && self.config.ui_layout.bottom_bar_style == BottomBarStyle::Capsule
                && self.config.ui_layout.edit_panel_position != EditPanelPosition::Bottom;
            if capsule_bottom {
                ReservedSpace::new(24.0, 68.0, 24.0, 24.0)
            } else {
                EDIT_RESERVED
            }
        } else {
            ReservedSpace::default()
        }
    }

    pub(crate) fn active_reserved_space(&self) -> ReservedSpace {
        if self.is_pdf_active() {
            PDF_RESERVED
        } else {
            self.active_image_reserved_space()
        }
    }

    pub(crate) fn image_fit_allows_upscale(&self) -> bool {
        self.fullscreen || self.config.viewer.default_image_zoom == ImageDefaultZoom::FitStretch
    }

    fn apply_default_zoom_for_image(&mut self) {
        let (mode, allow_upscale) = if self.fullscreen {
            (ZoomMode::FitWindow, true)
        } else {
            match self.config.viewer.default_image_zoom {
                ImageDefaultZoom::FitDownscaleOnly => (ZoomMode::FitWindow, false),
                ImageDefaultZoom::FitStretch => (ZoomMode::FitWindow, true),
                ImageDefaultZoom::FitWidth => (ZoomMode::FitWidth, false),
                ImageDefaultZoom::Actual100 => (ZoomMode::Manual, false),
            }
        };
        self.fitter.apply_default_zoom(
            mode,
            allow_upscale,
            self.viewport_size,
            self.active_image_reserved_space(),
        );
    }

    fn apply_default_zoom_for_pdf(&mut self) {
        let mode = if self.fullscreen {
            ZoomMode::FitWindow
        } else {
            match self.config.viewer.default_pdf_zoom {
                PdfDefaultZoom::FitWindow => ZoomMode::FitWindow,
                PdfDefaultZoom::FitWidth => ZoomMode::FitWidth,
                PdfDefaultZoom::Actual100 => ZoomMode::Manual,
            }
        };
        self.fitter
            .apply_default_zoom(mode, true, self.viewport_size, PDF_RESERVED);
    }

    fn saved_zoom_from_mode(mode: ZoomMode) -> SavedZoomMode {
        match mode {
            ZoomMode::FitWindow => SavedZoomMode::FitWindow,
            ZoomMode::FitWidth => SavedZoomMode::FitWidth,
            ZoomMode::Manual => SavedZoomMode::Manual,
        }
    }

    fn zoom_mode_from_saved(mode: SavedZoomMode) -> ZoomMode {
        match mode {
            SavedZoomMode::FitWindow => ZoomMode::FitWindow,
            SavedZoomMode::FitWidth => ZoomMode::FitWidth,
            SavedZoomMode::Manual => ZoomMode::Manual,
        }
    }

    fn apply_saved_fitter_state(&mut self, saved: &FileViewState, is_pdf: bool) {
        let mode = Self::zoom_mode_from_saved(saved.zoom_mode);
        let allow_upscale = if is_pdf {
            true
        } else {
            self.image_fit_allows_upscale()
        };
        let reserved = if is_pdf {
            PDF_RESERVED
        } else {
            self.active_image_reserved_space()
        };
        self.fitter.restore_state(
            mode,
            saved.manual_scale,
            (saved.pan_x, saved.pan_y),
            allow_upscale,
            self.viewport_size,
            reserved,
        );
    }

    fn record_active_file_state(&mut self) {
        if !self.config.viewer.remember_file_state
            || self.frame_state.pending_image.is_some()
            || (self.is_pdf_active() && self.frame_state.stale_visual.is_some())
        {
            return;
        }
        let Some(path) = self.active_path.clone() else {
            return;
        };
        if self.active_handle.is_none() && self.pdf_info.is_none() {
            return;
        }
        let (fitter_src, pdf_scroll) = if self.fullscreen {
            if let Some(ret) = &self.fullscreen_return
                && ret.path.as_deref() == Some(path.as_path())
            {
                (ret.fitter, ret.pdf_scroll)
            } else {
                let prev = self.file_states.get(&path).cloned().unwrap_or_default();
                let state = FileViewState {
                    page_index: self.current_page,
                    quarter_turns_cw: 0,
                    flip_x: false,
                    last_opened_secs: 0,
                    ..prev
                };
                self.file_states.upsert(&path, state);
                self.file_states_save_due =
                    Some(Instant::now() + Duration::from_millis(FILE_STATES_SAVE_DEBOUNCE_MS));
                return;
            }
        } else {
            (self.fitter, (self.pdf_scroll_x, self.pdf_scroll_y))
        };
        let (pan_horiz, pan_vert) = fitter_src.pan();
        let state = FileViewState {
            zoom_mode: Self::saved_zoom_from_mode(fitter_src.mode()),
            manual_scale: fitter_src.manual_scale(),
            pan_x: pan_horiz,
            pan_y: pan_vert,
            pdf_scroll_x: pdf_scroll.0,
            pdf_scroll_y: pdf_scroll.1,
            page_index: self.current_page,
            quarter_turns_cw: 0,
            flip_x: false,
            last_opened_secs: 0,
        };
        self.file_states.upsert(&path, state);
        self.file_states_save_due =
            Some(Instant::now() + Duration::from_millis(FILE_STATES_SAVE_DEBOUNCE_MS));
    }

    pub(crate) fn active_boundary_mode(&self) -> FileNavBoundaryMode {
        if self.is_pdf_active() {
            self.config.viewer.nav_boundary_pdf
        } else if self.active_media.as_deref().is_some_and(
            |media| matches!(media, DecodedMedia::MultiPageTiff(doc) if doc.page_count() > 1),
        ) {
            self.config.viewer.nav_boundary_tiff
        } else {
            self.config.viewer.nav_boundary_images
        }
    }

    fn find_adjacent_catalog_index(&self, delta: isize, images_only: bool) -> Option<usize> {
        let len = self.catalog.len();
        if len <= 1 || delta == 0 {
            return None;
        }
        let cur = self.catalog.current_index()?;
        let step: isize = if delta > 0 { 1 } else { -1 };
        let loop_folder = self.config.viewer.loop_folder;
        let mut probe = cur as isize;
        for _ in 0..len.saturating_sub(1) {
            probe += step;
            if probe < 0 {
                if loop_folder {
                    probe = (len as isize) - 1;
                } else {
                    return None;
                }
            } else if probe >= len as isize {
                if loop_folder {
                    probe = 0;
                } else {
                    return None;
                }
            }
            let idx = probe as usize;
            if idx == cur {
                return None;
            }
            let entry = &self.catalog.entries()[idx];
            if !images_only || !entry.kind.is_document() {
                return Some(idx);
            }
        }
        None
    }

    pub(crate) fn can_step_item(&self, delta: isize) -> bool {
        if delta == 0 {
            return false;
        }
        let pages = self.total_pages();
        if pages > 1 {
            if delta > 0 && self.current_page + 1 < pages {
                return true;
            }
            if delta < 0 && self.current_page > 0 {
                return true;
            }
        }
        match self.active_boundary_mode() {
            FileNavBoundaryMode::Off => false,
            FileNavBoundaryMode::ImagesOnly => {
                self.find_adjacent_catalog_index(delta, true).is_some()
            }
            FileNavBoundaryMode::AllFiles | FileNavBoundaryMode::Ask => {
                self.find_adjacent_catalog_index(delta, false).is_some()
            }
        }
    }

    fn chrome_reserved_space(&self) -> ReservedSpace {
        let ui = self.ui_theme();
        let top = f64::from(ui.tokens.scaled(36.0) + 1.0);
        let bottom = if self.config.ui_layout.bottom_bar_style == BottomBarStyle::Docked
            || self.edit_ui_mode
        {
            f64::from(ui.tokens.scaled(46.0) + 1.0)
        } else {
            0.0
        };
        let left = if self.filmstrip_visible {
            f64::from(
                ui.tokens
                    .scaled(f32::from(self.config.ui_layout.sidebar_width_px))
                    + 1.0,
            )
        } else {
            0.0
        };
        let right =
            if self.config.ui_layout.show_properties_panel && self.window_size.width >= 900.0 {
                f64::from(ui.tokens.scaled(274.0) + 1.0)
            } else {
                0.0
            };
        if self.is_pdf_active() {
            ReservedSpace::new(
                top + PDF_RESERVED.top,
                bottom + PDF_RESERVED.bottom,
                left + PDF_RESERVED.left,
                right + PDF_RESERVED.right,
            )
        } else {
            ReservedSpace::new(top, bottom, left, right)
        }
    }

    fn autofit_work_area_logical(&self) -> (u32, u32) {
        let monitors = query_monitors();
        let chosen = monitors
            .iter()
            .find(|mon| {
                let rect = mon.work_rect;
                let pos_horiz = i64::from(self.window_pos.0);
                let pos_vert = i64::from(self.window_pos.1);
                pos_horiz >= i64::from(rect.left)
                    && pos_horiz < rect.right()
                    && pos_vert >= i64::from(rect.top)
                    && pos_vert < rect.bottom()
            })
            .or_else(|| monitors.iter().find(|mon| mon.is_primary))
            .or_else(|| monitors.first());
        let Some(mon) = chosen else {
            return (1600, 960);
        };
        let scale = if mon.scale_factor.is_finite() && mon.scale_factor > 0.25 {
            mon.scale_factor
        } else {
            1.0
        };
        let max_w = ((f64::from(mon.work_rect.width) / scale) * 0.94).round() as u32;
        let max_h = ((f64::from(mon.work_rect.height) / scale) * 0.94).round() as u32;
        (max_w.max(320), max_h.max(240))
    }

    fn maybe_autofit_window(&mut self, content_dims: (u32, u32)) -> Task<Message> {
        if self.config.viewer.window_behavior != WindowBehaviorMode::AutoFitImage
            || self.fullscreen
            || self.window_maximized
        {
            return Task::none();
        }
        let Some(id) = self.window_id else {
            self.pending_autofit_dims = Some(content_dims);
            return Task::none();
        };
        let reserved = self.chrome_reserved_space();
        let work_area = self.autofit_work_area_logical();
        let (target_w, target_h) = ImageFitter::new(content_dims.0, content_dims.1)
            .autofit_window_size(reserved, work_area, (320, 240));
        let width_diff = (target_w as f32 - self.window_size.width).abs();
        let height_diff = (target_h as f32 - self.window_size.height).abs();
        if width_diff <= 2.0 && height_diff <= 2.0 {
            return Task::none();
        }
        window::resize(id, Size::new(target_w as f32, target_h as f32))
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
        if let Some(tool) = &self.edit.active_tool {
            return if tool.line_mode {
                InputMode::Horizon
            } else {
                InputMode::Crop
            };
        }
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
            self.active_rgba
                .as_ref()
                .map(|f| (f.width, f.height))
                .or_else(|| self.active_media.as_ref().map(|m| m.dimensions()))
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
            self.settings_fixed_width = disk_config.viewer.fixed_window_width.to_string();
            self.settings_fixed_height = disk_config.viewer.fixed_window_height.to_string();
            self.settings_resizer_width = disk_config.resizer.target_width.to_string();
            self.settings_pdf_dpi = disk_config.resizer.pdf_compress_dpi.to_string();
            self.settings_pdf_export_dpi = disk_config.resizer.pdf_export_dpi.to_string();
            self.config = disk_config;
            self.refresh_ui_theme();
            self.reset_floating_bar_autohide();
        }
    }

    pub(crate) fn open_target_path(&mut self, path: PathBuf, rescan_folder: bool) -> Task<Message> {
        if self.has_uncommitted_changes() {
            self.edit.pending_unsaved = Some(PendingUnsavedAction::OpenTarget {
                path,
                rescan_folder,
            });
            return Task::none();
        }
        let (target_file, target_dir) = if path.is_dir() {
            (None, Some(path))
        } else {
            let parent = path.parent().map(Path::to_path_buf);
            (Some(path), parent)
        };

        self.close_all_menus_and_popovers();

        let mut tasks = Vec::new();
        if let Some(file_path) = target_file.clone() {
            tasks.push(self.begin_load_file(file_path, TargetPage::First));
        }

        if rescan_folder && let Some(dir) = target_dir {
            self.spawn_folder_scan(dir, target_file);
        }

        Task::batch(tasks)
    }

    pub(crate) fn spawn_folder_scan(&mut self, dir: PathBuf, target_file: Option<PathBuf>) {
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
        let num = if self.sidebar_has_doc_tabs() && self.filmstrip_tab == FilmstripTab::Pages {
            self.current_page + 1
        } else {
            self.catalog.current_index().map_or(1, |idx| idx + 1)
        };
        self.page_input_value = num.to_string();
    }

    fn apply_filmstrip_auto_visibility(&mut self, is_multipage: bool) {
        let was_visible = self.filmstrip_visible;
        let is_pdf = self.is_pdf_active();
        if is_multipage || is_pdf {
            self.filmstrip_tab = match self.config.ui_layout.sidebar_multipage_tab {
                SidebarDefaultTab::Pages => FilmstripTab::Pages,
                SidebarDefaultTab::Files => FilmstripTab::Files,
            };
            self.filmstrip_visible = self.should_auto_open_sidebar(is_multipage, is_pdf)
                || self.config.ui_layout.show_left_filmstrip
                || self.filmstrip_auto_opened_by_edit;
        } else {
            self.filmstrip_tab = FilmstripTab::Files;
            self.filmstrip_visible =
                self.config.ui_layout.show_left_filmstrip || self.filmstrip_auto_opened_by_edit;
        }
        if !self.filmstrip_visible {
            self.filmstrip_scroll_state = None;
            self.filmstrip_last_revealed = None;
            self.filmstrip_scroll_pending = false;
        } else if !was_visible {
            self.filmstrip_scroll_state = None;
            self.filmstrip_last_revealed = None;
            self.filmstrip_scroll_pending = true;
        }
        self.sync_page_input();
    }

    pub(crate) fn maybe_auto_open_sidebar_for_edit(&mut self) -> Task<Message> {
        if self.config.ui_layout.sidebar_auto_open_on_edit
            && !self.fullscreen
            && !self.filmstrip_visible
        {
            self.filmstrip_visible = true;
            self.filmstrip_auto_opened_by_edit = true;
            self.filmstrip_scroll_state = None;
            self.filmstrip_last_revealed = None;
            self.filmstrip_scroll_pending = true;
            return self.ensure_filmstrip_item_visible(true);
        }
        if self.filmstrip_visible {
            self.filmstrip_scroll_pending = true;
        }
        Task::none()
    }

    pub(crate) fn maybe_restore_sidebar_after_edit(&mut self) {
        if !self.filmstrip_auto_opened_by_edit {
            return;
        }
        self.filmstrip_auto_opened_by_edit = false;
        if !self.config.ui_layout.show_left_filmstrip
            && !self.should_auto_open_sidebar(self.is_multipage_active(), self.is_pdf_active())
        {
            self.filmstrip_visible = false;
            self.filmstrip_scroll_state = None;
            self.filmstrip_last_revealed = None;
            self.filmstrip_scroll_pending = false;
        }
    }

    fn ensure_filmstrip_item_visible(&mut self, force: bool) -> Task<Message> {
        if !self.filmstrip_visible || !self.config.ui_layout.sidebar_auto_scroll {
            return Task::none();
        }
        let is_pages = self.sidebar_has_doc_tabs() && self.filmstrip_tab == FilmstripTab::Pages;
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
            let item_mid = f32::midpoint(item_top, item_bottom);
            (item_mid - est_h * 0.5).max(0.0)
        };

        if let Some((_, vp_h)) = self.filmstrip_scroll_state {
            self.filmstrip_scroll_state = Some((target_y, vp_h));
        }
        let offset = AbsoluteOffset {
            x: Some(0.0),
            y: Some(target_y),
        };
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
            let last_vis =
                (((scroll_y + vp_h - first_top).max(0.0) / stride).ceil() as usize).min(last_idx);
            let center = usize::midpoint(first_vis, last_vis);
            (
                first_vis.saturating_sub(2),
                (last_vis + 2).min(last_idx),
                center,
            )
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

    fn capture_stale_visual(&mut self) {
        if self.frame_state.stale_visual.is_some() {
            return;
        }
        if let Some(layout) = self.pdf_layout.take()
            && (!self.pdf_rendered.is_empty() || !self.pdf_thumbs.is_empty())
        {
            self.frame_state.stale_visual = Some(StaleVisual::Pdf {
                layout,
                scroll: (self.pdf_scroll_x, self.pdf_scroll_y),
                current_page: self.current_page,
                rendered_pages: std::mem::take(&mut self.pdf_rendered),
                _rendered_allocs: std::mem::take(&mut self.pdf_rendered_allocs),
                thumb_pages: std::mem::take(&mut self.pdf_thumbs),
                region_overlays: std::mem::take(&mut self.pdf_regions),
                _region_allocs: std::mem::take(&mut self.pdf_region_allocs),
            });
            return;
        }
        if let Some(handle) = self.active_handle.take() {
            let fit = self
                .fitter
                .compute(self.viewport_size, self.active_image_reserved_space());
            self.frame_state.stale_visual = Some(StaleVisual::Image {
                handle,
                _allocation: self.frame_state.active_allocation.take(),
                fit,
                backdrop: self.config.viewer.backdrop,
            });
        }
    }

    pub(crate) fn begin_load_file(
        &mut self,
        path: PathBuf,
        target_page: TargetPage,
    ) -> Task<Message> {
        self.record_active_file_state();
        self.capture_stale_visual();
        self.frame_state.pending_image = None;
        let is_pdf_target = classify_path(&path) == Some(MediaKind::Pdf);
        let preserve_edit_mode =
            filter_edit_mode_for_file_switch(self.take_edit_mode_for_file_switch(), is_pdf_target);
        self.pending_boundary_nav = None;
        self.pending_tiff_state = None;
        let saved_state = self
            .config
            .viewer
            .remember_file_state
            .then(|| self.file_states.get(&path).cloned())
            .flatten();
        let effective_target = match (&saved_state, target_page) {
            (Some(st), TargetPage::First) if st.page_index > 0 => TargetPage::Exact(st.page_index),
            _ => target_page,
        };
        self.pending_file_state = saved_state;
        self.media_generation = self.media_generation.saturating_add(1);
        let generation = self.media_generation;
        self.active_path = Some(path.clone());
        self.load_error = None;
        self.active_media = None;
        self.active_handle = None;
        self.frame_state.active_allocation = None;
        self.source_rgba = None;
        self.active_rgba = None;
        self.active_properties = None;
        self.reset_edit_state_for_switch(preserve_edit_mode, is_pdf_target);
        if preserve_edit_mode.is_none() {
            self.maybe_restore_sidebar_after_edit();
        }
        self.pending_target_page = effective_target;
        self.current_page = 0;
        self.anim.reset();
        self.svg_state.clear();
        self.tiff_thumbs.clear();
        self.file_thumb_worker.reset_tiff_pages();
        self.filmstrip_last_revealed = None;
        self.pdf_zoom_debounce = None;
        self.pdf_scroll_x = 0.0;
        self.pdf_scroll_y = 0.0;
        self.pending_pdf_scroll_restore = None;

        let props_path = path.clone();
        let props_task = Task::perform(
            async move { read_properties(&props_path).ok() },
            move |props| Message::PropertiesLoaded { generation, props },
        );

        if classify_path(&path) == Some(MediaKind::Pdf) {
            self.clear_pdf_buffers();
            self.filmstrip_tab = FilmstripTab::Pages;
            self.is_loading = true;
            self.pdf_generation = self.pdf_cache.open_document(path);
            return props_task;
        }

        self.pdf_cache.close_document();
        self.clear_pdf_buffers();

        if let Some(cached) = self.preloader.get_cached(&path) {
            let page_task = self.activate_decoded_media(&cached, effective_target);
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

    fn apply_committed_frame(
        &mut self,
        commit: PendingImageCommit,
        allocation: Option<Allocation>,
    ) -> Task<Message> {
        let prev_dims = self
            .active_rgba
            .as_ref()
            .map(|prev| (prev.width, prev.height));
        let dims = (commit.transformed.width, commit.transformed.height);
        self.frame_state.stale_visual = None;
        self.source_rgba = Some(commit.source);
        self.active_handle = Some(commit.handle);
        self.frame_state.active_allocation = allocation;
        self.active_rgba = Some(commit.transformed);

        match commit.zoom {
            PendingImageZoom::DefaultImage => {
                self.fitter.set_content_size(dims.0, dims.1);
                self.apply_default_zoom_for_image();
            }
            PendingImageZoom::SavedState(st) => {
                self.fitter.set_content_size(dims.0, dims.1);
                if self.fullscreen {
                    self.apply_default_zoom_for_image();
                } else {
                    self.apply_saved_fitter_state(&st, false);
                }
            }
            PendingImageZoom::KeepIfSameDims => {
                self.fitter.set_content_size(dims.0, dims.1);
                if prev_dims != Some(dims) || self.fullscreen {
                    if self.is_editing_tool_active() || self.is_compress_panel_open() {
                        self.fitter
                            .set_allow_upscale_on_fit(self.image_fit_allows_upscale());
                        self.fitter.set_fit_window();
                    } else {
                        self.apply_default_zoom_for_image();
                    }
                }
            }
            PendingImageZoom::FitEdit { allow_upscale } => {
                self.fitter.set_content_size(dims.0, dims.1);
                self.fitter.set_allow_upscale_on_fit(allow_upscale);
                self.fitter.set_fit_window();
            }
            PendingImageZoom::Unchanged => {}
        }

        let mut tasks = Vec::new();
        if commit.autofit {
            tasks.push(self.maybe_autofit_window(dims));
        }
        if commit.rerender_svg {
            tasks.push(self.maybe_rerender_svg());
        }
        Task::batch(tasks)
    }

    pub(crate) fn schedule_frame_commit(
        &mut self,
        source: RgbaFrame,
        displayed: RgbaFrame,
        zoom: PendingImageZoom,
        autofit: bool,
        rerender_svg: bool,
    ) -> Task<Message> {
        let needs_gpu_alloc = displayed.pixels.len() > GPU_SYNC_UPLOAD_LIMIT;
        let handle =
            ImageHandle::from_rgba(displayed.width, displayed.height, displayed.pixels.clone());
        self.frame_state.active_image_seq = self.frame_state.active_image_seq.saturating_add(1);
        let seq = self.frame_state.active_image_seq;
        let generation = self.media_generation;
        let alloc_handle = needs_gpu_alloc.then(|| handle.clone());
        let commit = PendingImageCommit {
            seq,
            handle,
            source,
            transformed: displayed,
            zoom,
            autofit,
            rerender_svg,
        };
        if let Some(gpu_handle) = alloc_handle {
            self.frame_state.pending_image = Some(commit);
            allocate_image(gpu_handle).map(move |res| Message::ImageFrameAllocated {
                seq,
                generation,
                allocation: res.ok(),
            })
        } else {
            self.frame_state.pending_image = None;
            self.apply_committed_frame(commit, None)
        }
    }

    fn activate_decoded_media(
        &mut self,
        media: &Arc<DecodedMedia>,
        target_page: TargetPage,
    ) -> Task<Message> {
        self.is_loading = false;
        self.load_error = None;
        let saved_state = self.pending_file_state.take();
        let pages = media.page_count().max(1);
        let page_idx = match target_page {
            TargetPage::First => 0,
            TargetPage::Last => pages.saturating_sub(1),
            TargetPage::Exact(idx) => idx.min(pages.saturating_sub(1)),
        };
        self.current_page = page_idx;
        self.apply_filmstrip_auto_visibility(pages > 1);

        self.svg_state.clear();
        self.active_media = Some(Arc::clone(media));

        let mut tasks = vec![self.ensure_filmstrip_item_visible(true)];
        if let DecodedMedia::MultiPageTiff(doc) = media.as_ref() {
            let doc_clone = doc.clone();
            if doc_clone.page_count() > 1 {
                self.insert_tiff_thumb_from_frame(0, doc_clone.first_page());
                self.sync_tiff_page_thumbs();
            }
            if page_idx > 0 {
                self.pending_tiff_state = saved_state;
                tasks.push(self.request_tiff_page(doc_clone, page_idx));
                return Task::batch(tasks);
            }
        }
        let reopen_edit = self.edit.pending_reopen_mode.is_some();
        let zoom = if reopen_edit {
            PendingImageZoom::FitEdit {
                allow_upscale: self.image_fit_allows_upscale(),
            }
        } else if let Some(st) = saved_state
            && !self.fullscreen
        {
            PendingImageZoom::SavedState(st)
        } else {
            PendingImageZoom::DefaultImage
        };
        let is_svg = matches!(media.as_ref(), DecodedMedia::VectorSvg(_));
        let primary = media.primary_frame().clone();
        tasks.push(self.schedule_frame_commit(primary.clone(), primary, zoom, true, is_svg));
        if reopen_edit {
            tasks.push(self.reopen_pending_edit_mode());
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

    pub(crate) fn schedule_svg_rerender(&mut self) {
        if self.is_image_unedited()
            && self
                .active_media
                .as_ref()
                .is_some_and(|media| matches!(media.as_ref(), DecodedMedia::VectorSvg(_)))
        {
            self.svg_state.debounce =
                Some(Instant::now() + Duration::from_millis(SVG_RERENDER_DEBOUNCE_MS));
        }
    }

    fn maybe_rerender_svg(&mut self) -> Task<Message> {
        if !self.is_image_unedited() {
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
            .compute(self.viewport_size, self.active_image_reserved_space());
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
        if self.svg_state.last_region == Some(cache_key) {
            return Task::none();
        }
        self.svg_state.last_region = Some(cache_key);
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
        self.close_pdf_modes_popover();
        self.persist();
        self.sync_pdf_fitter_for_mode();
        self.apply_default_zoom_for_pdf();
        self.pdf_scroll_x = 0.0;
        self.pdf_scroll_y = 0.0;
        self.pending_pdf_scroll_restore = None;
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
        self.pending_pdf_scroll_restore = None;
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
            self.refresh_pdf_compress_preview_for_zoom();
            pages_task
        } else {
            self.pdf_zoom_debounce =
                Some(Instant::now() + Duration::from_millis(PDF_ZOOM_DEBOUNCE_MS));
            Task::none()
        }
    }

    pub(crate) fn pdf_page_render_key(metric: PdfPageMetric, zoom: f32) -> PdfRenderKey {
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
        let (origin_x, origin_y) =
            pdf_layout_origin(layout, bounds, (self.pdf_scroll_x, self.pdf_scroll_y));
        let base_threshold = (PDF_INTERACTIVE_MAX_SIDE as f32) * 1.05;

        let mut regions = Vec::new();
        let mut active_region_pages = HashSet::new();
        for row in &layout.rows {
            let row_y = origin_y + row.top;
            if row_y + row.height < -PDF_REGION_OVERSCAN_PX || row_y > vp_h + PDF_REGION_OVERSCAN_PX
            {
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
                let raw_w = ((rect_right - rect_left) * PDF_REGION_SUPERSAMPLE)
                    .round()
                    .max(16.0);
                let raw_h = ((rect_bottom - rect_top) * PDF_REGION_SUPERSAMPLE)
                    .round()
                    .max(16.0);
                let cap = (MAX_REGION_DIM as f32 / raw_w)
                    .min(MAX_REGION_DIM as f32 / raw_h)
                    .min(1.0);
                let out_w = ((raw_w * cap).round() as u32).max(16);
                let out_h = ((raw_h * cap).round() as u32).max(16);
                active_region_pages.insert(page.page_index);
                regions.push(PdfRegionKey::from_uv(
                    page.page_index,
                    region_uv,
                    out_w,
                    out_h,
                ));
            }
        }

        self.pdf_regions
            .retain(|idx, _| active_region_pages.contains(idx));
        self.pdf_region_allocs
            .retain(|idx, _| self.pdf_regions.contains_key(idx));
        if regions != self.pdf_last_region_request {
            self.pdf_last_region_request.clone_from(&regions);
            self.pdf_cache
                .request_regions(self.pdf_generation, &regions);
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

    pub(crate) fn open_catalog_entry_at(
        &mut self,
        index: usize,
        target_page: TargetPage,
    ) -> Task<Message> {
        if self.catalog.current_index() == Some(index) {
            return Task::none();
        }
        if self.has_uncommitted_changes() {
            if index < self.catalog.len() {
                self.edit.pending_unsaved =
                    Some(PendingUnsavedAction::SelectCatalog { index, target_page });
            }
            return Task::none();
        }
        if let Some(entry) = self.catalog.select_index(index) {
            let path = entry.path.clone();
            return self.begin_load_file(path, target_page);
        }
        Task::none()
    }

    fn step_across_file_boundary(&mut self, delta: isize) -> Task<Message> {
        let target_page = if delta > 0 {
            TargetPage::First
        } else {
            TargetPage::Last
        };
        match self.active_boundary_mode() {
            FileNavBoundaryMode::Off => Task::none(),
            FileNavBoundaryMode::AllFiles => self
                .find_adjacent_catalog_index(delta, false)
                .map_or_else(Task::none, |idx| {
                    self.open_catalog_entry_at(idx, target_page)
                }),
            FileNavBoundaryMode::ImagesOnly => self
                .find_adjacent_catalog_index(delta, true)
                .map_or_else(Task::none, |idx| {
                    self.open_catalog_entry_at(idx, target_page)
                }),
            FileNavBoundaryMode::Ask => {
                let Some(idx) = self.find_adjacent_catalog_index(delta, false) else {
                    return Task::none();
                };
                if self.slideshow_playing {
                    return self.open_catalog_entry_at(idx, target_page);
                }
                let file_name = self.catalog.entries()[idx].file_name.clone();
                self.pending_boundary_nav = Some(PendingBoundaryNav {
                    catalog_index: idx,
                    file_name,
                    target_page,
                    forward: delta > 0,
                });
                Task::none()
            }
        }
    }

    fn step_navigation(&mut self, delta: isize, files_only: bool) -> Task<Message> {
        if files_only {
            return self
                .find_adjacent_catalog_index(delta, false)
                .map_or_else(Task::none, |idx| {
                    self.open_catalog_entry_at(idx, TargetPage::First)
                });
        }

        if self.is_pdf_active()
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
            return self.step_across_file_boundary(delta);
        }

        let total_pages = self.total_pages();
        if total_pages > 1 {
            if delta > 0 && self.current_page + 1 < total_pages {
                return self.select_page(self.current_page + 1);
            }
            if delta < 0 && self.current_page > 0 {
                return self.select_page(self.current_page - 1);
            }
        }
        self.step_across_file_boundary(delta)
    }

    pub(crate) fn select_page(&mut self, page_index: usize) -> Task<Message> {
        let total = self.total_pages();
        if page_index >= total {
            return Task::none();
        }
        if !self.is_pdf_active() && page_index != self.current_page {
            if self.has_uncommitted_changes() {
                self.edit.pending_unsaved = Some(PendingUnsavedAction::SelectPage(page_index));
                return Task::none();
            }
            let keep_tiff_export = self
                .compress
                .pdf_export
                .as_ref()
                .is_some_and(|panel| panel.session.kind() == DocExportKind::Tiff);
            if !keep_tiff_export {
                let preserve_edit_mode = if self
                    .compress
                    .panel
                    .as_ref()
                    .is_some_and(|panel| panel.tiff_session.is_some())
                {
                    self.active_edit_mode_kind()
                } else {
                    self.take_edit_mode_for_file_switch()
                };
                self.reset_edit_state_for_switch(preserve_edit_mode, false);
                if preserve_edit_mode.is_none() {
                    self.maybe_restore_sidebar_after_edit();
                }
            }
        }
        self.current_page = page_index;
        self.pending_pdf_scroll_restore = None;
        self.sync_page_input();
        let scroll_task = self.ensure_filmstrip_item_visible(false);

        if self.is_pdf_active() {
            self.on_pdf_page_changed_for_preview();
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
            return Task::batch([scroll_task, self.request_tiff_page(doc_clone, page_index)]);
        }
        scroll_task
    }

    fn enqueue_folder_thumbs(&mut self, same_folder: bool) {
        if same_folder {
            let valid: HashSet<&Path> = self
                .catalog
                .entries()
                .iter()
                .map(|entry| entry.path.as_path())
                .collect();
            self.file_thumbs
                .retain(|path, _| valid.contains(path.as_path()));
        } else {
            self.file_thumbs.clear();
            self.file_thumb_worker.reset_for_folder();
            self.file_thumb_generation = self.pdf_cache.reset_file_thumbs();
        }

        let focus_idx = self.catalog.current_index().unwrap_or(0);
        let mut indices: Vec<usize> = (0..self.catalog.len()).collect();
        indices.sort_by_key(|&idx| idx.abs_diff(focus_idx));

        let mut image_paths = Vec::new();
        let mut pdf_paths = Vec::new();
        for idx in indices {
            let entry = &self.catalog.entries()[idx];
            if same_folder && self.file_thumbs.contains_key(&entry.path) {
                continue;
            }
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
            let same_folder =
                self.catalog.dir().is_some() && self.catalog.dir() == scan.catalog.dir();
            self.catalog = scan.catalog;
            if let Some(active) = self.active_path.as_deref() {
                let _ = self.catalog.select_path(active);
            }
            self.compress.prune_missing_files();
            self.enqueue_folder_thumbs(same_folder);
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
                        if self.is_recent_in_place_save() {
                            continue;
                        }
                        if let Some(dir) = self.catalog.dir().map(Path::to_path_buf) {
                            let target = self.active_path.clone();
                            self.spawn_folder_scan(dir, target);
                        }
                    }
                    WatchEvent::FileModified(modified_path) => {
                        let active_busy = self.active_path.as_deref()
                            == Some(modified_path.as_path())
                            && (self.is_saving()
                                || self.has_unsaved_edits()
                                || self.is_editing_tool_active()
                                || self.is_compress_panel_open());
                        if self.is_recent_self_save(&modified_path) || active_busy {
                            continue;
                        }
                        self.preloader.invalidate_path(&modified_path);
                        self.file_thumb_worker.refresh(&modified_path);
                        self.compress.clear_disk_undo_for_path(&modified_path);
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

    fn handle_pdf_document_opened(
        &mut self,
        info: PdfDocumentInfo,
        tasks: &mut Vec<Task<Message>>,
    ) {
        self.is_loading = false;
        let saved_state = self.pending_file_state.take();
        let page_idx = match self.pending_target_page {
            TargetPage::First => 0,
            TargetPage::Last => info.page_count.saturating_sub(1),
            TargetPage::Exact(idx) => idx.min(info.page_count.saturating_sub(1)),
        };
        self.current_page = page_idx;
        let is_multipage = info.page_count > 1;
        let primary_dims = info
            .pages
            .get(page_idx)
            .map(|metric| metric.logical_size_at_zoom(1.0));
        self.pdf_info = Some(info);
        self.sync_pdf_fitter_for_mode();
        if let Some(st) = &saved_state
            && !self.fullscreen
        {
            self.apply_saved_fitter_state(st, true);
        } else {
            self.apply_default_zoom_for_pdf();
        }
        self.filmstrip_auto_opened_by_edit = false;
        self.apply_filmstrip_auto_visibility(is_multipage);
        if let Some((page_w, page_h)) = primary_dims {
            tasks.push(self.maybe_autofit_window((page_w.round() as u32, page_h.round() as u32)));
        }
        self.rebuild_pdf_layout_only();
        if let Some(st) = saved_state
            && !self.fullscreen
            && (st.pdf_scroll_x > 0.5 || st.pdf_scroll_y > 0.5)
        {
            self.pdf_scroll_x = st.pdf_scroll_x;
            self.pdf_scroll_y = st.pdf_scroll_y;
        } else if matches!(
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
        if self.edit.pending_reopen_mode.is_some() {
            tasks.push(self.reopen_pending_edit_mode());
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
                        self.frame_state.stale_visual = None;
                        self.edit.active_tool = None;
                        self.compress.close_panel();
                        self.edit.pending_reopen_mode = None;
                        self.maybe_restore_sidebar_after_edit();
                    }
                }
            }
        }

        for pdf_event in self.pdf_cache.poll_events() {
            match pdf_event {
                PdfCacheEvent::DocumentOpened { generation, info }
                    if generation == self.pdf_generation =>
                {
                    self.handle_pdf_document_opened(info, tasks);
                }
                PdfCacheEvent::DocumentFailed {
                    generation, error, ..
                } if generation == self.pdf_generation => {
                    self.is_loading = false;
                    self.load_error = Some(error.to_string());
                    self.frame_state.stale_visual = None;
                    self.edit.active_tool = None;
                    self.compress.close_panel();
                    self.edit.pending_reopen_mode = None;
                    self.maybe_restore_sidebar_after_edit();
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
                PdfCacheEvent::PreviewPageReady {
                    generation,
                    seq,
                    page_index,
                    page,
                } if generation == self.pdf_generation => {
                    if let Some(task) = self.handle_pdf_preview_page_ready(seq, page_index, &page) {
                        tasks.push(task);
                    }
                }
                PdfCacheEvent::PageFailed {
                    generation, error, ..
                } if generation == self.pdf_generation => {
                    self.frame_state.stale_visual = None;
                    self.show_toast(ToastTone::Warning, error.to_string(), None);
                }
                _ => {}
            }
        }
    }

    fn advance_timers(&mut self, now: Instant, tasks: &mut Vec<Task<Message>>) {
        if !self.anim.paused
            && self.is_image_unedited()
            && !self.is_editing_tool_active()
            && !self.is_compress_panel_open()
            && let Some(media) = &self.active_media
            && let DecodedMedia::Animated(anim) = media.as_ref()
            && !anim.frames.is_empty()
        {
            let cur_delay = anim.frames[self.anim.frame_index % anim.frames.len()].delay;
            if now.duration_since(self.anim.last_step) >= cur_delay {
                self.anim.frame_index = anim.next_index(self.anim.frame_index);
                self.anim.last_step = now;
                let frame = anim.frames[self.anim.frame_index].frame.clone();
                tasks.push(self.schedule_frame_commit(
                    frame.clone(),
                    frame,
                    PendingImageZoom::Unchanged,
                    false,
                    false,
                ));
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
            self.refresh_pdf_compress_preview_for_zoom();
        }
        if let Some(due) = self.pdf_region_debounce
            && now >= due
        {
            self.pdf_region_debounce = None;
            self.sync_pdf_highres_regions();
        }
        if let Some(due) = self.svg_state.debounce
            && now >= due
        {
            self.svg_state.debounce = None;
            tasks.push(self.maybe_rerender_svg());
        }
        if let Some(task) = self.poll_compress_debounce(now) {
            tasks.push(task);
        }
        if self.filmstrip_scroll_pending {
            self.filmstrip_scroll_pending = false;
            tasks.push(self.ensure_filmstrip_item_visible(true));
        }
        if let Some(due) = self.file_states_save_due
            && now >= due
        {
            self.file_states_save_due = None;
            self.file_states.save_if_dirty_async();
        }
        if let Some(due) = self.window_placement_save_due
            && now >= due
        {
            self.window_placement_save_due = None;
            self.record_window_placement();
            tasks.push(sync_linux_maximized_task(self.window_id));
        }
        if let Some(due) = self.floating_bar_hide_due
            && now >= due
        {
            self.floating_bar_hide_due = None;
            if self.config.ui_layout.floating_toolbar_autohide_secs > 0
                && !self.floating_bar_hovered
                && self.floating_drag.is_none()
            {
                self.floating_bar_visible = false;
            }
        }

        self.advance_hover_menu_timers(now);

        if let Some(toast) = &self.toast
            && now.duration_since(toast.created_at) >= Duration::from_secs(TOAST_VISIBLE_SECS)
        {
            self.toast = None;
        }
    }

    fn advance_hover_menu_timers(&mut self, now: Instant) {
        if let Some(due) = self.hover_menus.top_menu_open_due
            && now >= due
        {
            self.hover_menus.top_menu_open_due = None;
            if self.hover_menus.top_menu_hovered
                && !self.inline_menu_open
                && !self.settings_open
                && !self.fullscreen
            {
                self.inline_menu_open = true;
                self.hover_menus.inline_menu_pinned = false;
                self.sync_win32_chrome();
            }
        }
        if let Some(due) = self.hover_menus.top_menu_close_due
            && now >= due
        {
            self.hover_menus.top_menu_close_due = None;
            if !self.hover_menus.inline_menu_pinned
                && !self.hover_menus.top_menu_hovered
                && !self.hover_menus.top_popover_hovered
            {
                self.close_top_menu();
            }
        }
        if let Some(due) = self.hover_menus.pdf_popover_close_due
            && now >= due
        {
            self.hover_menus.pdf_popover_close_due = None;
            if !self.hover_menus.pdf_switcher_pinned
                && !self.hover_menus.pdf_switcher_hovered
                && !self.hover_menus.pdf_popover_hovered
            {
                self.close_pdf_modes_popover();
            }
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
        if let Some(rx) = &self.pending_states_rx {
            match rx.try_recv() {
                Ok(loaded) => {
                    self.file_states.merge_loaded(loaded);
                    self.pending_states_rx = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pending_states_rx = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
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
                    ImageHandle::from_rgba(
                        page_ready.frame.width,
                        page_ready.frame.height,
                        page_ready.frame.pixels,
                    ),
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
                    return Some(self.apply_pdf_zoom(None, true, |fitter, _, _| {
                        fitter.set_allow_upscale_on_fit(true);
                        fitter.set_fit_window();
                    }));
                }
                self.fitter
                    .set_allow_upscale_on_fit(self.image_fit_allows_upscale());
                self.fitter.set_fit_window();
                self.maybe_rerender_svg()
            }
            ActionId::ZoomActual100 => {
                if self.is_pdf_active() {
                    return Some(self.apply_pdf_zoom(None, true, ImageFitter::set_actual_size));
                }
                self.fitter
                    .set_actual_size(self.viewport_size, self.active_image_reserved_space());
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
        self.close_all_menus_and_popovers();
        self.matrix_drag_action = None;
        self.floating_drag = None;
        self.edge_nav_hover = EdgeHoverZone::None;
        self.edge_nav_btn_hover = EdgeHoverZone::None;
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
                self.filmstrip_auto_opened_by_edit = false;
                if !self.sidebar_has_doc_tabs() && self.active_edit_mode_kind().is_none() {
                    self.config.ui_layout.show_left_filmstrip = self.filmstrip_visible;
                    self.persist();
                }
                let mut tasks = Vec::new();
                if self.filmstrip_visible {
                    self.filmstrip_scroll_state = None;
                    self.filmstrip_last_revealed = None;
                    self.filmstrip_scroll_pending = true;
                    tasks.push(self.ensure_filmstrip_item_visible(true));
                    if self.is_pdf_active() {
                        tasks.push(self.sync_pdf_visible_pages(true));
                    }
                } else {
                    self.filmstrip_scroll_state = None;
                    self.filmstrip_last_revealed = None;
                    self.filmstrip_scroll_pending = false;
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
                self.anim.paused = !self.anim.paused;
                Task::none()
            }
            ActionId::OpenFile => self.open_file_dialog(),
            ActionId::CopyImage => {
                self.copy_active_image();
                Task::none()
            }
            ActionId::PasteImage => self.paste_clipboard_image(),
            ActionId::Undo => self.handle_undo(),
            ActionId::Redo => self.handle_redo(),
            ActionId::Save => self.handle_save_overwrite(),
            ActionId::SaveAs => self.handle_save_as_dialog(),
            ActionId::DeleteToTrash => self.delete_active_to_trash(),
            ActionId::OpenSettings => {
                self.open_settings(None);
                Task::none()
            }
            ActionId::EscapeOrExit => {
                if self.edit.pending_unsaved.is_some() {
                    self.cancel_unsaved_prompt();
                } else if self.pending_boundary_nav.is_some() {
                    self.pending_boundary_nav = None;
                } else if self.settings_reset_confirm {
                    self.settings_reset_confirm = false;
                } else if self.settings_open {
                    return self.close_settings();
                } else if self.active_popover.is_some() || self.inline_menu_open {
                    self.close_all_menus_and_popovers();
                } else if self.edit_ui_mode {
                    self.edit_ui_mode = false;
                } else if self.is_editing_tool_active() || self.is_compress_panel_open() {
                    return self.request_exit_edit_mode();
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
            let pct = self.fitter.zoom_percent(self.viewport_size, PDF_RESERVED);
            self.show_osd(format!("{pct}%"));
            return task;
        }
        let reserved = self.active_image_reserved_space();
        let avail = self.viewport_size.available(reserved);
        let anchor = cursor.map_or((avail.width * 0.5, avail.height * 0.5), |pt| {
            (
                f64::from(pt.x) - reserved.left,
                f64::from(pt.y) - reserved.top,
            )
        });
        self.fitter
            .zoom_at_cursor(factor, anchor, self.viewport_size, reserved);
        let pct = self.fitter.zoom_percent(self.viewport_size, reserved);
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
        self.pending_pdf_scroll_restore = None;
        self.pdf_scroll_y = next_y;
        self.pdf_scroll_x = next_x;
        let mut tasks = Vec::new();
        if let Some(active) =
            layout.active_page_at_scroll(self.pdf_scroll_y, self.viewport_size.height as f32)
            && active != self.current_page
        {
            self.current_page = active;
            self.sync_page_input();
            self.on_pdf_page_changed_for_preview();
            tasks.push(self.ensure_filmstrip_item_visible(false));
        }
        tasks.push(self.sync_pdf_visible_pages(false));
        self.schedule_pdf_region_debounce();
        Task::batch(tasks)
    }

    fn toggle_fullscreen(&mut self) -> Task<Message> {
        let entering = !self.fullscreen;
        self.fullscreen = entering;
        self.fullscreen_bar_visible = true;
        self.last_pointer_move = Instant::now();
        self.floating_drag = None;
        self.edge_nav_hover = EdgeHoverZone::None;
        self.edge_nav_btn_hover = EdgeHoverZone::None;
        self.sync_win32_chrome();

        let mut tasks = Vec::new();
        if entering {
            self.fullscreen_return = Some(FullscreenReturnState {
                path: self.active_path.clone(),
                fitter: self.fitter,
                pdf_scroll: (self.pdf_scroll_x, self.pdf_scroll_y),
            });
            self.pending_pdf_scroll_restore = None;
            self.fitter.set_allow_upscale_on_fit(true);
            self.fitter.set_fit_window();
            if self.is_pdf_active() {
                self.rebuild_pdf_layout_only();
                if let Some(top) = self
                    .pdf_layout
                    .as_ref()
                    .and_then(|layout| layout.scroll_top_for_page(self.current_page))
                {
                    self.pdf_scroll_x = 0.0;
                    self.pdf_scroll_y = top;
                }
                self.clamp_pdf_scroll();
                self.pdf_zoom_debounce =
                    Some(Instant::now() + Duration::from_millis(PDF_ZOOM_DEBOUNCE_MS));
            } else {
                if !self.is_horizon_preview_downscaled() {
                    self.fitter
                        .set_allow_upscale_on_fit(self.image_fit_allows_upscale());
                }
                self.fitter
                    .clamp_pan(self.viewport_size, self.active_image_reserved_space());
                self.schedule_svg_rerender();
            }
        } else {
            self.slideshow_playing = false;
            self.slideshow_elapsed = 0.0;
            self.restore_after_fullscreen(&mut tasks);
        }

        if let Some(id) = self.window_id {
            let mode = if self.fullscreen {
                window::Mode::Fullscreen
            } else {
                window::Mode::Windowed
            };
            tasks.push(window::set_mode(id, mode));
        }
        Task::batch(tasks)
    }

    fn restore_after_fullscreen(&mut self, tasks: &mut Vec<Task<Message>>) {
        let same_file_saved = self
            .fullscreen_return
            .take()
            .filter(|saved| saved.path == self.active_path);
        if let Some(saved) = same_file_saved {
            self.skip_next_shrink_reset = true;
            self.fitter.restore_view_raw(&saved.fitter);
            if self.is_pdf_active() {
                self.pending_pdf_scroll_restore = Some(saved.pdf_scroll);
                self.pdf_scroll_x = saved.pdf_scroll.0;
                self.pdf_scroll_y = saved.pdf_scroll.1;
                self.rebuild_pdf_layout_only();
                self.pdf_zoom_debounce =
                    Some(Instant::now() + Duration::from_millis(PDF_ZOOM_DEBOUNCE_MS));
            } else {
                self.schedule_svg_rerender();
            }
        } else {
            self.pending_pdf_scroll_restore = None;
            if self.is_pdf_active() {
                self.apply_default_zoom_for_pdf();
                tasks.push(self.rebuild_pdf_layout_and_request());
            } else {
                self.apply_default_zoom_for_image();
                self.schedule_svg_rerender();
            }
        }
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
        let Some(frame) = self.current_committed_rgba() else {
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

    pub(crate) fn paste_clipboard_image(&mut self) -> Task<Message> {
        if self.has_uncommitted_changes() {
            self.edit.pending_unsaved = Some(PendingUnsavedAction::PasteClipboard);
            return Task::none();
        }
        let Ok(clip) = paste_rgba_image() else {
            return Task::none();
        };
        let Ok(frame) = RgbaFrame::new(clip.width as u32, clip.height as u32, clip.bytes) else {
            return Task::none();
        };
        self.capture_stale_visual();
        self.pdf_cache.close_document();
        self.clear_pdf_buffers();
        self.active_path = None;
        self.svg_state.clear();
        self.reset_edit_state();
        self.maybe_restore_sidebar_after_edit();
        self.apply_filmstrip_auto_visibility(false);
        self.active_media = Some(Arc::new(DecodedMedia::Static(frame.clone())));
        self.show_toast(ToastTone::Info, t!("msg.pasted_image"), None);
        self.schedule_frame_commit(
            frame.clone(),
            frame,
            PendingImageZoom::DefaultImage,
            false,
            false,
        )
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
        self.file_states.remove(&path);
        self.compress.clear_disk_undo_for_path(&path);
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
        self.active_properties = None;
        self.reset_edit_state();
        self.frame_state = FrameTransitionState::default();
        self.clear_pdf_buffers();
        self.pdf_zoom_debounce = None;
        self.svg_state.clear();
        Task::none()
    }

    fn schedule_floating_bar_hide(&mut self) {
        let secs = self.config.ui_layout.floating_toolbar_autohide_secs;
        if secs > 0
            && self.config.ui_layout.floating_toolbar_enabled
            && !self.floating_bar_hovered
            && self.floating_drag.is_none()
        {
            self.floating_bar_hide_due =
                Some(Instant::now() + Duration::from_secs(u64::from(secs)));
        } else {
            self.floating_bar_hide_due = None;
        }
    }

    fn reset_floating_bar_autohide(&mut self) {
        self.floating_bar_visible = true;
        self.schedule_floating_bar_hide();
    }

    fn start_floating_bar_drag(&mut self) {
        self.floating_bar_visible = true;
        self.floating_bar_hide_due = None;
        let ui = self.ui_theme();
        let (start_px, start_rel) = floating_toolbar_origin(self, &ui);
        self.floating_drag = Some(FloatingDragState {
            start_px,
            anchor_cursor: None,
            current_rel: start_rel,
            moved: false,
        });
    }

    fn update_floating_bar_drag(&mut self, position: Point) {
        let Some(mut drag) = self.floating_drag else {
            return;
        };
        if let Some(anchor) = drag.anchor_cursor {
            let dx = position.x - anchor.x;
            let dy = position.y - anchor.y;
            let ui = self.ui_theme();
            let bar_size = floating_toolbar_bounds_size(self, &ui);
            let vp = (
                self.viewport_size.width as f32,
                self.viewport_size.height as f32,
            );
            let raw = (drag.start_px.0 + dx, drag.start_px.1 + dy);
            drag.current_rel = px_to_floating_rel(raw, vp, bar_size);
            if dx.abs() > 0.5 || dy.abs() > 0.5 {
                drag.moved = true;
            }
        } else {
            drag.anchor_cursor = Some(position);
        }
        self.floating_drag = Some(drag);
    }

    fn finish_floating_bar_drag(&mut self) {
        if let Some(drag) = self.floating_drag.take() {
            if drag.moved {
                self.config.ui_layout.floating_toolbar_rel =
                    Some(rel_permille_from_ratio(drag.current_rel));
                self.config.ui_layout.floating_toolbar_position = None;
                self.persist();
            }
            if !self.floating_bar_hovered {
                self.schedule_floating_bar_hide();
            }
        }
    }

    fn reset_zoom_on_window_shrink(&mut self) {
        if self.fitter.mode() == ZoomMode::FitWindow {
            return;
        }
        if self.is_pdf_active() {
            self.pending_pdf_scroll_restore = None;
            self.fitter.set_allow_upscale_on_fit(true);
            self.fitter.set_fit_window();
            self.rebuild_pdf_layout_only();
            if let Some(top) = self
                .pdf_layout
                .as_ref()
                .and_then(|layout| layout.scroll_top_for_page(self.current_page))
            {
                self.pdf_scroll_x = 0.0;
                self.pdf_scroll_y = top;
            }
            self.clamp_pdf_scroll();
            self.pdf_zoom_debounce =
                Some(Instant::now() + Duration::from_millis(PDF_ZOOM_DEBOUNCE_MS));
        } else if self.active_handle.is_some() {
            self.fitter
                .set_allow_upscale_on_fit(self.image_fit_allows_upscale());
            self.fitter.set_fit_window();
            self.schedule_svg_rerender();
        }
    }

    fn handle_boundary_dialog_key(
        &mut self,
        physical_key: keyboard::key::Physical,
    ) -> Task<Message> {
        match physical_key {
            keyboard::key::Physical::Code(keyboard::key::Code::Escape) => {
                self.pending_boundary_nav = None;
                Task::none()
            }
            keyboard::key::Physical::Code(
                keyboard::key::Code::Enter | keyboard::key::Code::NumpadEnter,
            ) => self.confirm_boundary_nav(),
            _ => Task::none(),
        }
    }

    fn handle_unsaved_dialog_key(
        &mut self,
        physical_key: keyboard::key::Physical,
    ) -> Task<Message> {
        match physical_key {
            keyboard::key::Physical::Code(keyboard::key::Code::Escape) => {
                self.cancel_unsaved_prompt();
                Task::none()
            }
            keyboard::key::Physical::Code(
                keyboard::key::Code::Enter | keyboard::key::Code::NumpadEnter,
            ) => self.confirm_unsaved_save(),
            _ => Task::none(),
        }
    }

    fn schedule_top_menu_close(&mut self) {
        if self.inline_menu_open
            && !self.hover_menus.inline_menu_pinned
            && !self.hover_menus.top_menu_hovered
            && !self.hover_menus.top_popover_hovered
        {
            self.hover_menus.top_menu_close_due =
                Some(Instant::now() + Duration::from_millis(HOVER_MENU_CLOSE_GRACE_MS));
        }
    }

    fn schedule_pdf_popover_close(&mut self) {
        if self.active_popover == Some(PopoverKind::PdfModes)
            && !self.hover_menus.pdf_switcher_pinned
            && !self.hover_menus.pdf_switcher_hovered
            && !self.hover_menus.pdf_popover_hovered
        {
            self.hover_menus.pdf_popover_close_due =
                Some(Instant::now() + Duration::from_millis(HOVER_MENU_CLOSE_GRACE_MS));
        }
    }

    fn close_top_menu(&mut self) {
        let was_open = self.inline_menu_open
            || matches!(
                self.active_popover,
                Some(PopoverKind::File | PopoverKind::Help)
            );
        self.inline_menu_open = false;
        self.hover_menus.inline_menu_pinned = false;
        self.hover_menus.top_menu_hovered = false;
        self.hover_menus.top_popover_hovered = false;
        self.hover_menus.top_menu_open_due = None;
        self.hover_menus.top_menu_close_due = None;
        if matches!(
            self.active_popover,
            Some(PopoverKind::File | PopoverKind::Help)
        ) {
            self.active_popover = None;
        }
        if was_open {
            self.sync_win32_chrome();
        }
    }

    fn close_pdf_modes_popover(&mut self) {
        self.hover_menus.pdf_switcher_pinned = false;
        self.hover_menus.pdf_popover_hovered = false;
        self.hover_menus.pdf_popover_close_due = None;
        if self.active_popover == Some(PopoverKind::PdfModes) {
            self.active_popover = None;
        }
    }

    pub(crate) fn close_all_menus_and_popovers(&mut self) {
        self.active_popover = None;
        self.hover_menus.suppress_top_hover_reopen = false;
        self.hover_menus.pdf_switcher_pinned = false;
        self.hover_menus.pdf_popover_hovered = false;
        self.hover_menus.pdf_popover_close_due = None;
        self.close_top_menu();
    }

    fn close_menus_on_outside_click(&mut self) {
        if self.inline_menu_open
            && !self.hover_menus.top_menu_hovered
            && !self.hover_menus.top_popover_hovered
        {
            self.close_top_menu();
        }
        if self.active_popover == Some(PopoverKind::PdfModes)
            && !self.hover_menus.pdf_switcher_hovered
            && !self.hover_menus.pdf_popover_hovered
        {
            self.close_pdf_modes_popover();
        }
    }

    fn handle_cursor_left(&mut self) {
        self.win_chrome.clear_max_hover();
        self.win_max_hovered = false;
        self.edge_nav_hover = EdgeHoverZone::None;
        self.edge_nav_btn_hover = EdgeHoverZone::None;
        if self.floating_bar_hovered {
            self.floating_bar_hovered = false;
            self.schedule_floating_bar_hide();
        }
        self.hover_menus.top_menu_hovered = false;
        self.hover_menus.top_popover_hovered = false;
        self.hover_menus.top_menu_open_due = None;
        self.hover_menus.suppress_top_hover_reopen = false;
        self.hover_menus.pdf_switcher_hovered = false;
        self.hover_menus.pdf_popover_hovered = false;
        if self.inline_menu_open && !self.hover_menus.inline_menu_pinned {
            self.close_top_menu();
        }
        if self.active_popover == Some(PopoverKind::PdfModes)
            && !self.hover_menus.pdf_switcher_pinned
        {
            self.close_pdf_modes_popover();
        }
    }

    fn handle_key_pressed(
        &mut self,
        physical_key: keyboard::key::Physical,
        modifiers: keyboard::Modifiers,
    ) -> Task<Message> {
        self.held_modifiers = map_modifiers(modifiers);
        if self.edit.pending_unsaved.is_some() {
            return self.handle_unsaved_dialog_key(physical_key);
        }
        if self.pending_boundary_nav.is_some() {
            return self.handle_boundary_dialog_key(physical_key);
        }
        if self.is_compress_panel_open()
            && !self.settings_open
            && self.active_popover.is_none()
            && self.held_modifiers == kadrj_viewer::Modifiers::NONE
            && physical_key == keyboard::key::Physical::Code(keyboard::key::Code::Backslash)
        {
            if let Some(panel) = self.compress.panel.as_mut() {
                panel.compare_original = !panel.compare_original;
            } else if let Some(pdf_panel) = self.compress.pdf_panel.as_mut() {
                pdf_panel.compare_original = !pdf_panel.compare_original;
            }
            return Task::none();
        }
        if let Some(key) = map_physical_key(physical_key) {
            if key == PhysicalKey::Space {
                self.space_held = true;
            }
            if self.settings_open {
                return if key == PhysicalKey::Escape {
                    self.handle_action(ActionId::EscapeOrExit)
                } else {
                    Task::none()
                };
            }
            if self.is_editing_tool_active()
                && self.active_popover.is_none()
                && self.held_modifiers == kadrj_viewer::Modifiers::NONE
                && key == PhysicalKey::Enter
            {
                return self.apply_active_edit_tool();
            }
            let binding = Binding::key_with(self.held_modifiers, key);
            if let Some(action) = self.keymap.resolve(self.active_input_mode(), binding) {
                return self.handle_action(action);
            }
        }
        Task::none()
    }

    fn handle_global_event(&mut self, event: Event) -> Task<Message> {
        match event {
            Event::Window(window::Event::Resized(size)) => {
                let prev_size = self.window_size;
                self.window_size = size;
                let shrunk =
                    size.width < prev_size.width - 2.0 || size.height < prev_size.height - 2.0;
                if !self.fullscreen {
                    let skip = std::mem::take(&mut self.skip_next_shrink_reset);
                    if !skip && shrunk && self.config.viewer.reset_zoom_on_window_shrink {
                        self.reset_zoom_on_window_shrink();
                    }
                }
                self.sync_win32_chrome();
                self.schedule_window_placement_save();
                Task::none()
            }
            Event::Window(window::Event::Moved(point)) => {
                self.window_pos = (point.x.round() as i32, point.y.round() as i32);
                self.schedule_window_placement_save();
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
            Event::Window(window::Event::CloseRequested) => self.request_close_window(),
            Event::Mouse(iced::mouse::Event::CursorLeft) => {
                self.handle_cursor_left();
                Task::none()
            }
            Event::Mouse(iced::mouse::Event::ButtonPressed(_)) => {
                self.close_menus_on_outside_click();
                Task::none()
            }
            Event::Mouse(iced::mouse::Event::CursorMoved { position }) => {
                self.update_floating_bar_drag(position);
                Task::none()
            }
            Event::Window(window::Event::Unfocused) => {
                self.win_chrome.clear_max_hover();
                self.win_max_hovered = false;
                self.space_held = false;
                self.held_modifiers = kadrj_viewer::Modifiers::NONE;
                self.close_all_menus_and_popovers();
                if self.floating_bar_hovered {
                    self.floating_bar_hovered = false;
                    self.schedule_floating_bar_hide();
                }
                self.matrix_drag_action = None;
                self.finish_floating_bar_drag();
                Task::none()
            }
            Event::Mouse(iced::mouse::Event::ButtonReleased(iced::mouse::Button::Left)) => {
                self.matrix_drag_action = None;
                self.finish_floating_bar_drag();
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
            }) => self.handle_key_pressed(physical_key, modifiers),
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
        let effective_mods = if self.is_editing_tool_active()
            && chord_button.is_none()
            && self.held_modifiers == kadrj_viewer::Modifiers::CTRL
        {
            kadrj_viewer::Modifiers::NONE
        } else {
            self.held_modifiers
        };
        let binding = Binding::mouse_with(effective_mods, input);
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
                    if let Some((scroll_horiz, scroll_vert)) =
                        self.pending_pdf_scroll_restore.take()
                    {
                        self.pdf_scroll_x = scroll_horiz;
                        self.pdf_scroll_y = scroll_vert;
                    } else if self.fullscreen
                        && matches!(
                            self.config.viewer.pdf_view_mode,
                            PdfViewMode::Continuous | PdfViewMode::ContinuousSpread
                        )
                        && let Some(top) = self
                            .pdf_layout
                            .as_ref()
                            .and_then(|layout| layout.scroll_top_for_page(self.current_page))
                    {
                        self.pdf_scroll_x = 0.0;
                        self.pdf_scroll_y = top;
                    }
                    self.clamp_pdf_scroll();
                    self.pdf_zoom_debounce =
                        Some(Instant::now() + Duration::from_millis(PDF_ZOOM_DEBOUNCE_MS));
                } else {
                    self.fitter
                        .clamp_pan(self.viewport_size, self.active_image_reserved_space());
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
                    self.active_image_reserved_space(),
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
                    && !self.is_editing_tool_active()
                    && !self.is_compress_panel_open()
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
            CanvasEvent::CropDragStart(handle) => {
                self.handle_crop_drag_start(handle);
                Task::none()
            }
            CanvasEvent::CropDragUpdate { dx, dy } => {
                self.handle_crop_drag_update(dx, dy);
                Task::none()
            }
            CanvasEvent::CropDragEnd => {
                self.handle_crop_drag_end();
                Task::none()
            }
            CanvasEvent::HorizonLineUpdate { start, end } => {
                self.handle_horizon_line_update(start, end);
                Task::none()
            }
            CanvasEvent::HorizonLineCommit { start, end } => {
                self.handle_horizon_line_commit(start, end)
            }
        }
    }

    fn schedule_window_placement_save(&mut self) {
        if !self.fullscreen {
            self.window_placement_save_due =
                Some(Instant::now() + Duration::from_millis(WINDOW_PLACEMENT_DEBOUNCE_MS));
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

    fn confirm_boundary_nav(&mut self) -> Task<Message> {
        let Some(pending) = self.pending_boundary_nav.take() else {
            return Task::none();
        };
        self.open_catalog_entry_at(pending.catalog_index, pending.target_page)
    }

    fn flush_before_exit(&mut self) {
        self.file_states_save_due = None;
        self.window_placement_save_due = None;
        self.record_active_file_state();
        let _ = self.file_states.flush_and_save();
        self.record_window_placement();
        if let Some(store) = &self.store {
            let _ = store.flush();
        }
    }

    pub(crate) fn shutdown_and_exit(&mut self) -> Task<Message> {
        self.flush_before_exit();
        iced::exit()
    }

    #[cfg(not(windows))]
    fn restart_with_active_file(&mut self) -> Task<Message> {
        self.flush_before_exit();
        let Ok(exe) = std::env::current_exe() else {
            self.show_toast(ToastTone::Warning, t!("settings.restart_failed"), None);
            return Task::none();
        };
        let mut cmd = Command::new(exe);
        if let Some(path) = &self.active_path {
            cmd.arg(path);
        }
        match cmd.spawn() {
            Ok(_) => iced::exit(),
            Err(err) => {
                self.show_toast(
                    ToastTone::Warning,
                    t!("settings.restart_failed"),
                    Some(err.to_string()),
                );
                Task::none()
            }
        }
    }

    fn close_settings(&mut self) -> Task<Message> {
        self.settings_open = false;
        self.settings_reset_confirm = false;
        self.matrix_drag_action = None;
        self.sync_win32_chrome();
        #[cfg(not(windows))]
        if self.config.viewer.linux_system_decorations != self.startup_linux_decorations {
            return self.restart_with_active_file();
        }
        Task::none()
    }

    fn update_floating_bar_message(&mut self, message: &Message) -> bool {
        match message {
            Message::ToggleFloatingToolbar => {
                self.config.ui_layout.floating_toolbar_enabled =
                    !self.config.ui_layout.floating_toolbar_enabled;
                self.reset_floating_bar_autohide();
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
            Message::ToggleFloatingShowOrient => {
                self.config.ui_layout.floating_toolbar_show_orient =
                    !self.config.ui_layout.floating_toolbar_show_orient;
                self.persist();
            }
            Message::ToggleFloatingShowSettings => {
                self.config.ui_layout.floating_toolbar_show_settings =
                    !self.config.ui_layout.floating_toolbar_show_settings;
                self.persist();
            }
            Message::SetFloatingAutohideSecs(secs) => {
                self.config.ui_layout.floating_toolbar_autohide_secs =
                    (*secs).min(MAX_FLOATING_AUTOHIDE_SECS);
                self.reset_floating_bar_autohide();
                self.persist();
            }
            Message::FloatingBarHover(hovered) => {
                self.floating_bar_hovered = *hovered;
                if *hovered {
                    self.floating_bar_visible = true;
                    self.floating_bar_hide_due = None;
                } else {
                    self.schedule_floating_bar_hide();
                }
            }
            Message::FloatingBarDragStart => self.start_floating_bar_drag(),
            Message::ResetFloatingToolbarPosition => {
                self.floating_drag = None;
                if self.config.ui_layout.floating_toolbar_rel.is_some()
                    || self.config.ui_layout.floating_toolbar_position.is_some()
                {
                    self.config.ui_layout.floating_toolbar_rel = None;
                    self.config.ui_layout.floating_toolbar_position = None;
                    self.persist();
                }
                self.reset_floating_bar_autohide();
                self.show_osd(t!("settings.floating_pos_reset"));
            }
            _ => return false,
        }
        true
    }

    fn update_top_menu_message(&mut self, message: &Message) -> bool {
        match message {
            Message::ToggleInlineMenu => {
                if self.inline_menu_open && self.hover_menus.inline_menu_pinned {
                    self.close_top_menu();
                    self.hover_menus.suppress_top_hover_reopen = true;
                } else {
                    let was_open = self.inline_menu_open;
                    self.inline_menu_open = true;
                    self.hover_menus.inline_menu_pinned = true;
                    self.hover_menus.suppress_top_hover_reopen = false;
                    self.hover_menus.top_menu_open_due = None;
                    self.hover_menus.top_menu_close_due = None;
                    if !was_open {
                        self.active_popover = None;
                    }
                    self.sync_win32_chrome();
                }
            }
            Message::TopMenuTriggerHover(hovered) => {
                self.hover_menus.top_menu_hovered = *hovered;
                if *hovered {
                    self.hover_menus.top_menu_close_due = None;
                    if !self.hover_menus.suppress_top_hover_reopen
                        && !self.inline_menu_open
                        && !self.settings_open
                        && !self.fullscreen
                    {
                        self.hover_menus.top_menu_open_due =
                            Some(Instant::now() + Duration::from_millis(TOP_MENU_HOVER_OPEN_MS));
                    }
                } else {
                    self.hover_menus.suppress_top_hover_reopen = false;
                    self.hover_menus.top_menu_open_due = None;
                    self.schedule_top_menu_close();
                }
            }
            Message::TopMenuAreaHover(hovered) => {
                self.hover_menus.top_menu_hovered = *hovered;
                if *hovered {
                    self.hover_menus.top_menu_close_due = None;
                } else {
                    self.hover_menus.top_menu_open_due = None;
                    self.schedule_top_menu_close();
                }
            }
            Message::TopMenuSubHover(sub) => {
                self.hover_menus.top_menu_hovered = true;
                self.hover_menus.top_menu_close_due = None;
                if let Some(kind) = sub {
                    if self.active_popover != Some(*kind) {
                        self.active_popover = Some(*kind);
                        self.sync_win32_chrome();
                    }
                } else if matches!(
                    self.active_popover,
                    Some(PopoverKind::File | PopoverKind::Help)
                ) {
                    self.active_popover = None;
                    self.sync_win32_chrome();
                }
            }
            Message::OpenTopSubmenu(kind) => {
                self.hover_menus.top_menu_close_due = None;
                if self.active_popover == Some(*kind) && self.hover_menus.inline_menu_pinned {
                    self.active_popover = None;
                } else {
                    self.inline_menu_open = true;
                    self.hover_menus.inline_menu_pinned = true;
                    self.active_popover = Some(*kind);
                }
                self.sync_win32_chrome();
            }
            Message::TopPopoverHover(hovered) => {
                self.hover_menus.top_popover_hovered = *hovered;
                if *hovered {
                    self.hover_menus.top_menu_close_due = None;
                } else {
                    self.schedule_top_menu_close();
                }
            }
            _ => return false,
        }
        true
    }

    fn update_pdf_switcher_message(&mut self, message: &Message) -> bool {
        match message {
            Message::TogglePdfModesPopover => {
                self.hover_menus.pdf_popover_close_due = None;
                if self.active_popover == Some(PopoverKind::PdfModes)
                    && self.hover_menus.pdf_switcher_pinned
                {
                    self.close_pdf_modes_popover();
                } else {
                    self.active_popover = Some(PopoverKind::PdfModes);
                    self.hover_menus.pdf_switcher_pinned = true;
                }
            }
            Message::PdfSwitcherHover(hovered) => {
                self.hover_menus.pdf_switcher_hovered = *hovered;
                let hover_opens = self.config.viewer.pdf_mode_switcher_style
                    != PdfModeSwitcherStyle::DropdownClick;
                if *hovered {
                    self.hover_menus.pdf_popover_close_due = None;
                    if hover_opens && self.active_popover.is_none() {
                        self.active_popover = Some(PopoverKind::PdfModes);
                        self.hover_menus.pdf_switcher_pinned = false;
                    }
                } else {
                    self.schedule_pdf_popover_close();
                }
            }
            Message::PdfPopoverHover(hovered) => {
                self.hover_menus.pdf_popover_hovered = *hovered;
                if *hovered {
                    self.hover_menus.pdf_popover_close_due = None;
                } else {
                    self.schedule_pdf_popover_close();
                }
            }
            _ => return false,
        }
        true
    }

    fn update_ui_layout_message(&mut self, message: &Message) -> bool {
        if self.update_floating_bar_message(message)
            || self.update_top_menu_message(message)
            || self.update_pdf_switcher_message(message)
        {
            return true;
        }
        match message {
            Message::OpenPopover(kind) => {
                self.active_popover = if self.active_popover == Some(*kind) {
                    None
                } else {
                    Some(*kind)
                };
            }
            Message::CloseOverlays => {
                self.close_all_menus_and_popovers();
            }
            Message::ToggleEditUiMode => {
                self.edit_ui_mode = !self.edit_ui_mode;
                self.close_all_menus_and_popovers();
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
            Message::SetPanelShadows(level) => {
                self.config.ui_layout.panel_shadows = *level;
                self.persist();
            }
            Message::SetEditPanelPosition(pos) => {
                if self.config.ui_layout.edit_panel_position != *pos {
                    self.config.ui_layout.edit_panel_position = *pos;
                    self.persist();
                }
            }
            Message::ToggleKeepEditModeOnFileSwitch => {
                self.config.ui_layout.keep_edit_mode_on_file_switch =
                    !self.config.ui_layout.keep_edit_mode_on_file_switch;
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
            Message::EdgeNavBtnHover(zone) => {
                self.edge_nav_btn_hover = *zone;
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
            Message::ToggleSingleInstance => {
                self.config.viewer.single_instance = !self.config.viewer.single_instance;
                self.persist();
            }
            #[cfg(not(windows))]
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

    fn update_settings_zoom_and_nav(&mut self, message: &Message) -> bool {
        match message {
            Message::SetWindowBehavior(mode) => {
                self.config.viewer.window_behavior = *mode;
                self.config.viewer.auto_fit_window = *mode == WindowBehaviorMode::AutoFitImage;
                self.persist();
            }
            Message::SetFixedWindowWidth(raw) => {
                let digits: String = raw.chars().filter(char::is_ascii_digit).take(4).collect();
                self.settings_fixed_width.clone_from(&digits);
                if let Ok(val) = digits.parse::<u32>()
                    && (MIN_FIXED_WINDOW_WIDTH..=MAX_FIXED_WINDOW_WIDTH).contains(&val)
                {
                    self.config.viewer.fixed_window_width = val;
                    self.persist();
                }
            }
            Message::SetFixedWindowHeight(raw) => {
                let digits: String = raw.chars().filter(char::is_ascii_digit).take(4).collect();
                self.settings_fixed_height.clone_from(&digits);
                if let Ok(val) = digits.parse::<u32>()
                    && (MIN_FIXED_WINDOW_HEIGHT..=MAX_FIXED_WINDOW_HEIGHT).contains(&val)
                {
                    self.config.viewer.fixed_window_height = val;
                    self.persist();
                }
            }
            Message::ToggleResetZoomOnWindowShrink => {
                self.config.viewer.reset_zoom_on_window_shrink =
                    !self.config.viewer.reset_zoom_on_window_shrink;
                self.persist();
            }
            Message::ToggleRememberFileState => {
                self.config.viewer.remember_file_state = !self.config.viewer.remember_file_state;
                self.persist();
            }
            Message::ClearFileStates => {
                self.file_states_save_due = None;
                let _ = self.file_states.clear();
                self.show_toast(ToastTone::Info, t!("settings.file_state_cleared"), None);
            }
            Message::ToggleBackupOriginalToTrash => {
                self.config.viewer.backup_original_to_trash =
                    !self.config.viewer.backup_original_to_trash;
                self.persist();
            }
            Message::ToggleShowHints => {
                self.config.show_hints = !self.config.show_hints;
                self.persist();
            }
            Message::SetDefaultImageZoom(mode) => {
                self.config.viewer.default_image_zoom = *mode;
                if !self.fullscreen && !self.is_pdf_active() && self.active_handle.is_some() {
                    self.apply_default_zoom_for_image();
                    self.schedule_svg_rerender();
                }
                self.persist();
            }
            Message::SetDefaultPdfZoom(mode) => {
                self.config.viewer.default_pdf_zoom = *mode;
                if !self.fullscreen && self.is_pdf_active() && self.pdf_info.is_some() {
                    self.apply_default_zoom_for_pdf();
                    self.rebuild_pdf_layout_only();
                    self.clamp_pdf_scroll();
                    self.pdf_zoom_debounce =
                        Some(Instant::now() + Duration::from_millis(PDF_ZOOM_DEBOUNCE_MS));
                }
                self.persist();
            }
            Message::SetNavBoundaryImages(mode) => {
                self.config.viewer.nav_boundary_images = *mode;
                self.persist();
            }
            Message::SetNavBoundaryTiff(mode) => {
                self.config.viewer.nav_boundary_tiff = *mode;
                self.persist();
            }
            Message::SetNavBoundaryPdf(mode) => {
                self.config.viewer.nav_boundary_pdf = *mode;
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
                self.refresh_ui_theme();
                self.persist();
            }
            Message::SetDarkVariant(variant) => {
                self.config.dark_variant = *variant;
                self.refresh_ui_theme();
                self.persist();
            }
            Message::SetAccentColor(color) => {
                self.config.accent_color.clone_from(color);
                self.settings_accent_hex = color.clone().unwrap_or_else(|| DEFAULT_ACCENT.to_hex());
                self.refresh_ui_theme();
                self.persist();
            }
            Message::ToggleAccentPicker => {
                self.settings_accent_picker_open = !self.settings_accent_picker_open;
            }
            Message::SettingsAccentHexChanged(raw) => {
                self.settings_accent_hex = raw.chars().take(7).collect();
                if let Some(valid_hex) = parse_hex_accent(&self.settings_accent_hex) {
                    self.config.accent_color = Some(valid_hex);
                    self.refresh_ui_theme();
                    self.persist();
                }
            }
            Message::SetBackgroundTint(tint) => {
                self.config.background_tint = (*tint).min(100);
                self.refresh_ui_theme();
                self.persist();
            }
            Message::SetUiScalePercent(pct) => {
                self.config.ui_scale_percent =
                    (*pct).clamp(MIN_UI_SCALE_PERCENT, MAX_UI_SCALE_PERCENT);
                self.refresh_ui_theme();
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
                    self.edge_nav_btn_hover = EdgeHoverZone::None;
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
            Message::SetPdfModeSwitcherStyle(style) => {
                self.config.viewer.pdf_mode_switcher_style = *style;
                self.close_pdf_modes_popover();
                self.persist();
            }
            Message::TogglePdfHighlightCurrentPage => {
                self.config.viewer.pdf_highlight_current_page =
                    !self.config.viewer.pdf_highlight_current_page;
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
                self.apply_filmstrip_auto_visibility(self.is_multipage_active());
                self.persist();
            }
            Message::SetSidebarDocAutoOpen(mode) => {
                self.config.ui_layout.sidebar_doc_auto_open = *mode;
                self.config.ui_layout.auto_open_multipage_sidebar =
                    *mode != SidebarDocAutoOpen::Off;
                self.apply_filmstrip_auto_visibility(self.is_multipage_active());
                self.persist();
            }
            Message::ToggleSidebarAutoOpenOnEdit => {
                self.config.ui_layout.sidebar_auto_open_on_edit =
                    !self.config.ui_layout.sidebar_auto_open_on_edit;
                if !self.config.ui_layout.sidebar_auto_open_on_edit {
                    self.maybe_restore_sidebar_after_edit();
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
                if self.sidebar_has_doc_tabs() {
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
        self.refresh_ui_theme();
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
        self.refresh_ui_theme();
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

    fn update_settings_resizer(&mut self, message: &Message) -> bool {
        match message {
            Message::SetResizerFormat(fmt) => {
                self.config.resizer.format = *fmt;
                self.persist();
            }
            Message::SetResizerResizeMode(mode) => {
                self.config.resizer.resize_mode = *mode;
                self.persist();
            }
            Message::SetResizerTargetWidth(raw) => {
                let digits: String = raw.chars().filter(char::is_ascii_digit).take(5).collect();
                self.settings_resizer_width.clone_from(&digits);
                if let Ok(val) = digits.parse::<u32>()
                    && (1..=MAX_COMPRESS_SIDE).contains(&val)
                {
                    self.config.resizer.target_width = val;
                    self.persist();
                }
            }
            Message::SetResizerQuality(quality) => {
                self.config.resizer.quality = (*quality).clamp(1, 100);
                self.persist();
            }
            Message::ToggleResizerNoUpscale => {
                self.config.resizer.no_upscale = !self.config.resizer.no_upscale;
                self.persist();
            }
            Message::ToggleResizerDeleteOriginals => {
                self.config.resizer.delete_originals = !self.config.resizer.delete_originals;
                self.persist();
            }
            Message::SetResizerPdfDpi(raw) => {
                let digits: String = raw.chars().filter(char::is_ascii_digit).take(3).collect();
                self.settings_pdf_dpi.clone_from(&digits);
                if let Ok(val) = digits.parse::<u32>()
                    && (MIN_PDF_COMPRESS_DPI..=MAX_PDF_COMPRESS_DPI).contains(&val)
                {
                    self.config.resizer.pdf_compress_dpi = val;
                    self.persist();
                }
            }
            Message::SetResizerPdfExportDpi(raw) => {
                let digits: String = raw.chars().filter(char::is_ascii_digit).take(3).collect();
                self.settings_pdf_export_dpi.clone_from(&digits);
                if let Ok(val) = digits.parse::<u32>()
                    && (MIN_PDF_COMPRESS_DPI..=MAX_PDF_COMPRESS_DPI).contains(&val)
                {
                    self.config.resizer.pdf_export_dpi = val;
                    self.persist();
                }
            }
            Message::SetResizerPdfQuality(quality) => {
                self.config.resizer.pdf_compress_quality = (*quality).clamp(1, 100);
                self.persist();
            }
            Message::ToggleResizerPdfReplace => {
                self.config.resizer.pdf_compress_replace =
                    !self.config.resizer.pdf_compress_replace;
                self.persist();
            }
            Message::ToggleResizerPdfMultipageFolder => {
                self.config.resizer.pdf_multipage_folder =
                    !self.config.resizer.pdf_multipage_folder;
                self.persist();
            }
            Message::ToggleResizerDeletePdfOriginals => {
                self.config.resizer.delete_pdf_originals =
                    !self.config.resizer.delete_pdf_originals;
                self.persist();
            }
            Message::ToggleResizerEnableImagesToPdf => {
                self.config.resizer.enable_images_to_pdf =
                    !self.config.resizer.enable_images_to_pdf;
                self.persist();
            }
            Message::ToggleResizerImagesToPdfUseOriginals => {
                self.config.resizer.images_to_pdf_use_originals =
                    !self.config.resizer.images_to_pdf_use_originals;
                self.persist();
            }
            Message::ToggleResizerEnableTiffToPdf => {
                self.config.resizer.enable_tiff_to_pdf = !self.config.resizer.enable_tiff_to_pdf;
                self.persist();
            }
            _ => return false,
        }
        true
    }

    fn update_settings_message(&mut self, message: &Message) -> bool {
        if self.update_settings_general(message)
            || self.update_settings_zoom_and_nav(message)
            || self.update_settings_appearance_and_viewer(message)
            || self.update_settings_sidebar(message)
            || self.update_settings_resizer(message)
            || self.update_settings_input_and_about(message)
        {
            return true;
        }
        match message {
            Message::OpenSettings => self.open_settings(None),
            Message::OpenSettingsTab(tab) => self.open_settings(Some(*tab)),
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
                self.refresh_ui_theme();
                self.settings_accent_hex = self
                    .config
                    .accent_color
                    .clone()
                    .unwrap_or_else(|| DEFAULT_ACCENT.to_hex());
                self.settings_fixed_width = self.config.viewer.fixed_window_width.to_string();
                self.settings_fixed_height = self.config.viewer.fixed_window_height.to_string();
                self.settings_resizer_width = self.config.resizer.target_width.to_string();
                self.settings_pdf_dpi = self.config.resizer.pdf_compress_dpi.to_string();
                self.settings_pdf_export_dpi = self.config.resizer.pdf_export_dpi.to_string();
                if *tab == SettingsTab::Sidebar {
                    self.filmstrip_last_revealed = None;
                    self.apply_filmstrip_auto_visibility(self.is_multipage_active());
                } else if *tab == SettingsTab::Actions {
                    self.floating_bar_hovered = false;
                    self.reset_floating_bar_autohide();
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
                self.refresh_ui_theme();
                self.settings_accent_hex = DEFAULT_ACCENT.to_hex();
                self.settings_fixed_width = self.config.viewer.fixed_window_width.to_string();
                self.settings_fixed_height = self.config.viewer.fixed_window_height.to_string();
                self.settings_resizer_width = self.config.resizer.target_width.to_string();
                self.settings_pdf_dpi = self.config.resizer.pdf_compress_dpi.to_string();
                self.settings_pdf_export_dpi = self.config.resizer.pdf_export_dpi.to_string();
                self.settings_accent_picker_open = false;
                self.settings_reset_confirm = false;
                self.filmstrip_last_revealed = None;
                self.apply_filmstrip_auto_visibility(self.is_multipage_active());
                self.floating_bar_hovered = false;
                self.reset_floating_bar_autohide();
                self.persist();
                self.sync_win32_chrome();
                self.show_toast(ToastTone::Info, t!("settings.reset_all_done"), None);
            }
            _ => return false,
        }
        true
    }

    fn handle_tiff_page_decoded(
        &mut self,
        generation: u64,
        page_index: usize,
        frame: Result<RgbaFrame, String>,
    ) -> Task<Message> {
        if generation == self.media_generation && page_index == self.current_page {
            match frame {
                Ok(rgba) => {
                    self.insert_tiff_thumb_from_frame(page_index, &rgba);
                    let reopen_edit = self.edit.pending_reopen_mode.is_some();
                    let saved_tiff = self.pending_tiff_state.take();
                    let zoom = if reopen_edit {
                        PendingImageZoom::FitEdit {
                            allow_upscale: self.image_fit_allows_upscale(),
                        }
                    } else if let Some(st) = saved_tiff
                        && !self.fullscreen
                    {
                        PendingImageZoom::SavedState(st)
                    } else {
                        PendingImageZoom::KeepIfSameDims
                    };
                    let commit_task =
                        self.schedule_frame_commit(rgba.clone(), rgba, zoom, true, false);
                    if reopen_edit {
                        return Task::batch([commit_task, self.reopen_pending_edit_mode()]);
                    }
                    return commit_task;
                }
                Err(err) => {
                    self.edit.active_tool = None;
                    self.compress.close_panel();
                    self.edit.pending_reopen_mode = None;
                    self.maybe_restore_sidebar_after_edit();
                    self.show_toast(ToastTone::Warning, err, None);
                }
            }
        }
        Task::none()
    }

    fn handle_async_media_message(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::TiffPageDecoded {
                generation,
                page_index,
                frame,
            } => self.handle_tiff_page_decoded(generation, page_index, frame),
            Message::SvgRerendered {
                generation,
                region_uv,
                frame,
            } => {
                if generation == self.media_generation
                    && self.is_image_unedited()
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
            Message::ImageFrameAllocated {
                seq,
                generation,
                allocation,
            } => {
                if generation == self.media_generation
                    && self
                        .frame_state
                        .pending_image
                        .as_ref()
                        .is_some_and(|pending| pending.seq == seq)
                    && let Some(commit) = self.frame_state.pending_image.take()
                {
                    return self.apply_committed_frame(commit, allocation);
                }
                Task::none()
            }
            Message::SvgOverlayAllocated {
                generation,
                region_uv,
                handle,
                allocation,
            } => {
                if generation == self.media_generation && self.is_image_unedited() {
                    self.svg_state.overlay = Some(SvgOverlay {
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
                    if self.frame_state.stale_visual.is_some()
                        && (key.page_index == self.current_page
                            || self.pdf_rendered.contains_key(&self.current_page))
                    {
                        self.frame_state.stale_visual = None;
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
                if generation == self.pdf_generation && self.pdf_last_region_request.contains(&key)
                {
                    self.pdf_regions
                        .insert(key.page_index, (handle, key.region_uv()));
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
            Message::SaveAsDialogPicked(path) => self.handle_save_as_picked(path),
            Message::EditSaveCompleted(result) => self.handle_save_completed(result),
            _ => Task::none(),
        }
    }

    fn update_window_and_async(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::WindowDrag => self.window_id.map_or_else(Task::none, window::drag),
            Message::WindowDragResize(direction) => self
                .window_id
                .map_or_else(Task::none, |id| window::drag_resize(id, direction)),
            Message::WindowMaximizedSynced(maximized) => {
                self.window_maximized = maximized;
                Task::none()
            }
            Message::WindowMinimize => self
                .window_id
                .map_or_else(Task::none, |id| window::minimize(id, true)),
            Message::WindowToggleMaximize => {
                self.window_maximized = !self.window_maximized;
                self.window_id
                    .map_or_else(Task::none, window::toggle_maximize)
            }
            Message::WindowClose => self.request_close_window(),
            Message::UnsavedEditsSave => self.confirm_unsaved_save(),
            Message::UnsavedEditsDiscard => self.confirm_unsaved_discard(),
            Message::UnsavedEditsCancel => {
                self.cancel_unsaved_prompt();
                Task::none()
            }
            Message::EditSetCropPreset(preset) => {
                self.handle_crop_preset(preset);
                Task::none()
            }
            Message::EditSetCropUnits(units) => {
                self.handle_crop_units(units);
                Task::none()
            }
            Message::EditCropWidthChanged(raw) => {
                self.handle_crop_width_input(&raw);
                Task::none()
            }
            Message::EditCropHeightChanged(raw) => {
                self.handle_crop_height_input(&raw);
                Task::none()
            }
            Message::EditToggleHorizonLineMode => {
                self.handle_toggle_horizon_line_mode();
                Task::none()
            }
            Message::EditSetHorizonDegrees(deg) => self.handle_horizon_degrees(deg),
            Message::EditStepHorizon(steps) => self.handle_horizon_step(steps),
            Message::EditToggleHorizonAutoCrop => self.handle_horizon_auto_crop(),
            Message::EditResetTool => self.handle_reset_active_tool(),
            Message::EditApplyTool => self.apply_active_edit_tool(),
            Message::EditCancelTool => self.request_exit_edit_mode(),
            Message::ConfirmBoundaryNav => self.confirm_boundary_nav(),
            Message::CancelBoundaryNav => {
                self.pending_boundary_nav = None;
                Task::none()
            }
            Message::FilmstripScrolled(viewport) => {
                let offset = viewport.absolute_offset();
                let bounds = viewport.bounds();
                self.filmstrip_scroll_state = Some((offset.y, bounds.height));
                if self.filmstrip_tab == FilmstripTab::Pages {
                    self.sync_tiff_page_thumbs();
                }
                Task::none()
            }
            other => {
                let mut slot = Some(other);
                if let Some(task) = self.try_update_compress_message(&mut slot) {
                    task
                } else if let Some(unhandled) = slot {
                    self.handle_async_media_message(unhandled)
                } else {
                    Task::none()
                }
            }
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
                let mut tasks = Vec::new();
                tasks.push(sync_linux_maximized_task(id));
                if self.config.viewer.always_on_top
                    && always_on_top_supported(self.backend)
                    && let Some(win) = id
                {
                    tasks.push(window::set_level(win, window::Level::AlwaysOnTop));
                }
                if let Some(dims) = self.pending_autofit_dims.take() {
                    tasks.push(self.maybe_autofit_window(dims));
                }
                Task::batch(tasks)
            }
            Message::Tick(now) => self.poll_workers(now),
            Message::GlobalEvent(ev) => self.handle_global_event(ev),
            Message::Canvas(ev) => self.handle_canvas_event(ev),
            Message::OpenFileDialog => self.open_file_dialog(),
            Message::CloseSettings => self.close_settings(),
            Message::TriggerAction(action) => self.handle_action(action),
            Message::SelectCatalogIndex(idx) => self.open_catalog_entry_at(idx, TargetPage::First),
            Message::SelectPage(page) => self.select_page(page),
            Message::PageInputSubmit => {
                if let Ok(num) = self.page_input_value.parse::<usize>()
                    && num >= 1
                {
                    if self.sidebar_has_doc_tabs() && self.filmstrip_tab == FilmstripTab::Pages {
                        let target = (num - 1).min(self.total_pages().saturating_sub(1));
                        return self.select_page(target);
                    }
                    if !self.catalog.is_empty() {
                        let target = (num - 1).min(self.catalog.len().saturating_sub(1));
                        return self.open_catalog_entry_at(target, TargetPage::First);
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
                    self.active_image_reserved_space(),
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
            Message::SetSlideshowIntervalLive(secs) => {
                self.config.viewer.slideshow_interval_secs = secs.clamp(1, 300);
                self.slideshow_elapsed = 0.0;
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
        self.close_all_menus_and_popovers();
        match tool {
            ToolActionId::Properties => self.handle_action(ActionId::ToggleProperties),
            ToolActionId::DeleteToTrash => self.handle_action(ActionId::DeleteToTrash),
            ToolActionId::RotateLeft => self.apply_edit_op(EditOp::RotateCcw),
            ToolActionId::RotateRight => self.apply_edit_op(EditOp::RotateCw),
            ToolActionId::FlipHorizontal => self.apply_edit_op(EditOp::FlipHorizontal),
            ToolActionId::FlipVertical => self.apply_edit_op(EditOp::FlipVertical),
            ToolActionId::CropAndHorizon => {
                if self.is_editing_tool_active() {
                    self.request_exit_edit_mode()
                } else {
                    self.open_crop_horizon_tool()
                }
            }
            ToolActionId::CompressResize => {
                if self.is_compress_panel_open() {
                    self.request_exit_edit_mode()
                } else {
                    self.open_compress_panel(false)
                }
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

    fn fit_for_compress_preview(
        &self,
        fit: FitResult,
        preview_dims: Option<(u32, u32)>,
    ) -> FitResult {
        let (Some((pw, ph)), Some(orig)) = (preview_dims, &self.active_rgba) else {
            return fit;
        };
        if pw == 0 || ph == 0 || orig.width == 0 || orig.height == 0 {
            return fit;
        }
        let orig_aspect = f64::from(orig.width) / f64::from(orig.height);
        let next_aspect = f64::from(pw) / f64::from(ph);
        if (orig_aspect - next_aspect).abs() <= 0.015 {
            return fit;
        }
        let box_w = fit.display_width;
        let box_h = fit.display_height;
        let (dw, dh) = if next_aspect > box_w / box_h.max(1.0) {
            (box_w, box_w / next_aspect)
        } else {
            (box_h * next_aspect, box_h)
        };
        FitResult {
            display_width: dw.max(1.0),
            display_height: dh.max(1.0),
            ..fit
        }
    }

    fn resolve_canvas_content(&self, fit: FitResult) -> (CanvasContent<'_>, BackdropMode) {
        let pdf_ready = self.pdf_layout.is_some()
            && (self.frame_state.stale_visual.is_none()
                || self.pdf_rendered.contains_key(&self.current_page));
        if pdf_ready && let Some(layout) = &self.pdf_layout {
            let preview_page = self
                .compress
                .pdf_panel
                .as_ref()
                .filter(|p| !p.compare_original)
                .and_then(|p| p.preview_page_index.zip(p.preview_handle.as_ref()));
            return (
                CanvasContent::Pdf(PdfDrawData {
                    layout,
                    scroll_x: self.pdf_scroll_x,
                    scroll_y: self.pdf_scroll_y,
                    current_page: self.current_page,
                    highlight_current_page: self.config.viewer.pdf_highlight_current_page,
                    rendered_pages: &self.pdf_rendered,
                    thumb_pages: &self.pdf_thumbs,
                    region_overlays: &self.pdf_regions,
                    preview_page,
                }),
                BackdropMode::Auto,
            );
        }
        if let Some(panel) = &self.compress.panel
            && !panel.compare_original
            && self.active_handle.is_some()
        {
            if panel.is_tiff_pdf() {
                if let Some(preview_handle) = &panel.tiff_preview_handle {
                    return (
                        CanvasContent::Image {
                            handle: preview_handle,
                            overlay: None,
                            fit,
                        },
                        self.config.viewer.backdrop,
                    );
                }
            } else if let Some(preview_handle) = &panel.preview_handle {
                return (
                    CanvasContent::Image {
                        handle: preview_handle,
                        overlay: None,
                        fit: self.fit_for_compress_preview(fit, panel.preview_dims),
                    },
                    self.config.viewer.backdrop,
                );
            }
        }
        if let Some(handle) = &self.active_handle {
            let overlay = self
                .svg_state
                .overlay
                .as_ref()
                .map(|ov| (&ov.handle, ov.region_uv));
            return (
                CanvasContent::Image {
                    handle,
                    overlay,
                    fit,
                },
                self.config.viewer.backdrop,
            );
        }
        if let Some(stale) = &self.frame_state.stale_visual {
            return match stale {
                StaleVisual::Image {
                    handle,
                    fit: stale_fit,
                    backdrop: stale_bg,
                    ..
                } => (
                    CanvasContent::Image {
                        handle,
                        overlay: None,
                        fit: *stale_fit,
                    },
                    *stale_bg,
                ),
                StaleVisual::Pdf {
                    layout,
                    scroll,
                    current_page,
                    rendered_pages,
                    thumb_pages,
                    region_overlays,
                    ..
                } => (
                    CanvasContent::Pdf(PdfDrawData {
                        layout,
                        scroll_x: scroll.0,
                        scroll_y: scroll.1,
                        current_page: *current_page,
                        highlight_current_page: self.config.viewer.pdf_highlight_current_page,
                        rendered_pages,
                        thumb_pages,
                        region_overlays,
                        preview_page: None,
                    }),
                    BackdropMode::Auto,
                ),
            };
        }
        (CanvasContent::Empty, self.config.viewer.backdrop)
    }

    fn is_compare_original_active(&self) -> bool {
        self.compress
            .panel
            .as_ref()
            .is_some_and(|p| p.compare_original)
            || self
                .compress
                .pdf_panel
                .as_ref()
                .is_some_and(|p| p.compare_original)
    }

    pub(crate) fn view_viewport(&self, ui: &UiTheme) -> Element<'_, Message> {
        let fit = self
            .fitter
            .compute(self.viewport_size, self.active_image_reserved_space());
        let (content, backdrop) = self.resolve_canvas_content(fit);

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

        let interactive_overlay = if self.frame_state.stale_visual.is_some() {
            None
        } else {
            self.active_edit_overlay()
        };
        let visual_overlay = if self.frame_state.stale_visual.is_some() {
            let keep_crop_scrim = self.is_editing_tool_active()
                || self.edit.pending_reopen_mode == Some(ActiveEditModeKind::CropHorizon);
            keep_crop_scrim.then_some(EditOverlay::Crop {
                rect: OrientedRect::new(0, 0, 1, 1),
                frame_size: (1, 1),
            })
        } else {
            interactive_overlay
        };
        let edit_overlay_layer = match (&content, visual_overlay) {
            (CanvasContent::Image { fit: img_fit, .. }, Some(overlay)) => Some((*img_fit, overlay)),
            _ => None,
        };

        let canvas_view: Element<'_, Message> = container(
            Canvas::new(ViewerCanvas {
                ui: *ui,
                backdrop,
                content,
                edit_overlay: interactive_overlay,
                can_pan,
                space_held: self.space_held,
                track_pointer_activity: self.fullscreen,
                track_edge_hover: self.config.viewer.edge_nav_mode == EdgeNavMode::Hover
                    && !self.is_editing_tool_active()
                    && !self.is_compress_panel_open(),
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

        if let Some((img_fit, overlay)) = edit_overlay_layer {
            let overlay_view: Element<'_, Message> = container(
                Canvas::new(EditOverlayCanvas {
                    ui: *ui,
                    fit: img_fit,
                    overlay,
                })
                .width(Length::Fill)
                .height(Length::Fill),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .clip(true)
            .into();
            layers = layers.push(overlay_view);
        }

        if self.active_handle.is_none()
            && self.pdf_layout.is_none()
            && self.frame_state.stale_visual.is_none()
            && !self.is_loading
        {
            layers = layers.push(self.view_empty_state(ui));
        }

        if !self.is_editing_tool_active() && !self.is_compress_panel_open() {
            for edge_btn in view_edge_nav_buttons(self, ui) {
                layers = layers.push(edge_btn);
            }
            if let Some(floating) = view_floating_toolbar(self, ui) {
                layers = layers.push(floating);
            }
        }

        if let Some((osd_text, _)) = &self.osd_message {
            layers = layers.push(Self::view_osd_pill(ui, osd_text));
        } else if self.is_compare_original_active() {
            layers = layers.push(Self::view_osd_pill(ui, &t!("compress.compare_badge")));
        }

        if let Some((pct, is_saving)) = self.active_progress_overlay() {
            layers = layers.push(view_progress_overlay(
                ui,
                self.config.ui_layout.panel_shadows,
                pct,
                is_saving,
            ));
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

    fn view_active_side_tool_panel(
        &self,
        ui: &UiTheme,
        overlay: bool,
    ) -> Option<Element<'_, Message>> {
        if let Some(panel) = view_active_edit_panel(self, ui, overlay) {
            return Some(panel);
        }
        view_compress_panel(self, ui, overlay)
    }

    fn view_fullscreen_shell(&self, ui: &UiTheme) -> Element<'_, Message> {
        let viewport = self.view_viewport(ui);
        if let Some(edit_panel) = self.view_active_side_tool_panel(ui, false) {
            return match self.config.ui_layout.edit_panel_position {
                EditPanelPosition::Right => row![viewport, edit_panel]
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into(),
                EditPanelPosition::Top => column![edit_panel, viewport]
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into(),
                EditPanelPosition::Bottom => column![viewport, edit_panel]
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into(),
            };
        }
        let mut fs_layers = stack![viewport];
        if self.fullscreen_bar_visible {
            fs_layers = fs_layers.push(view_fullscreen_capsule(self, ui));
        }
        fs_layers.into()
    }

    fn view_windowed_shell(&self, ui: &UiTheme) -> Element<'_, Message> {
        let editing = self.is_editing_tool_active() || self.is_compress_panel_open();
        let edit_pos = self.config.ui_layout.edit_panel_position;
        let side_overlay = self.window_size.width < 900.0;
        let show_right_edit = editing && edit_pos == EditPanelPosition::Right;
        let show_props = self.config.ui_layout.show_properties_panel && !show_right_edit;

        let mut body_row = Row::new().width(Length::Fill).height(Length::Fill);
        if self.filmstrip_visible {
            body_row = body_row.push(view_left_filmstrip(self, ui));
        }
        body_row = body_row.push(self.view_viewport(ui));
        if show_right_edit
            && !side_overlay
            && let Some(panel) = self.view_active_side_tool_panel(ui, false)
        {
            body_row = body_row.push(panel);
        } else if show_props && !side_overlay {
            body_row = body_row.push(view_properties_panel(self, ui, false));
        }

        let right_drawer = if show_right_edit && side_overlay {
            self.view_active_side_tool_panel(ui, true)
        } else if show_props && side_overlay {
            Some(view_properties_panel(self, ui, true))
        } else {
            None
        };
        let mut body_layers = stack![body_row];
        if let Some(drawer) = right_drawer {
            let right_overlay = container(drawer)
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Horizontal::Right);
            body_layers = body_layers.push(right_overlay);
        }
        let body_area: Element<'_, Message> = body_layers.into();

        let mut root_col = column![view_top_bar(self, ui)]
            .width(Length::Fill)
            .height(Length::Fill);
        if editing
            && edit_pos == EditPanelPosition::Top
            && let Some(panel) = self.view_active_side_tool_panel(ui, false)
        {
            root_col = root_col.push(panel);
        }
        root_col = root_col.push(body_area);

        if editing
            && edit_pos == EditPanelPosition::Bottom
            && let Some(panel) = self.view_active_side_tool_panel(ui, false)
        {
            root_col = root_col.push(panel);
        }

        if !editing && self.edit_ui_mode {
            root_col = root_col.push(view_edit_ui_banner(ui));
        }

        let use_capsule = self.config.ui_layout.bottom_bar_style == BottomBarStyle::Capsule
            && !self.edit_ui_mode
            && !(editing && edit_pos == EditPanelPosition::Bottom);
        if use_capsule {
            let capsule_overlay = container(view_bottom_bar(self, ui))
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
            root_col.push(view_bottom_bar(self, ui)).into()
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        let ui = self.ui_theme();

        let main_shell: Element<'_, Message> = if self.fullscreen {
            self.view_fullscreen_shell(&ui)
        } else {
            self.view_windowed_shell(&ui)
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
        if let Some(pending) = &self.pending_boundary_nav {
            layers = layers.push(view_boundary_nav_confirm_dialog(pending, &ui));
        }
        if self.edit.pending_unsaved.is_some() {
            layers = layers.push(view_unsaved_edits_dialog(self, &ui));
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
        if let Some(resize_frame) = view_window_resize_border(self) {
            layers = layers.push(resize_frame);
        }

        layers.into()
    }
}
