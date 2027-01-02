//! Shared types, messages, state structs, and constants for [`super::KadrjApp`].

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use iced::widget::image::{Allocation, Handle as ImageHandle};
use iced::widget::scrollable::Viewport as ScrollViewport;
use iced::{Event, Point, Size, window};
use kadrj_pdf::{PdfDocumentLayout, PdfRegionKey, PdfRenderKey};
use kadrj_platform::viewer_config::PdfHighlightColor;
use kadrj_platform::{
    ActionPlacement, AnnotateUnsavedBehavior, AppNotificationMode, BackdropMode, BottomBarStyle,
    ConfigStore, DarkVariant, EdgeNavIconStyle, EdgeNavMode, EditPanelPosition, FallbackSortField,
    FileManagerSort, FileNavBoundaryMode, FileStateStore, FileViewState, FilmstripThumbSize,
    FloatingBarOrientation, FullscreenClickNav, ImageDefaultZoom, KadrjConfig, KeymapPreset,
    LanguageMode, NotificationCategory, PdfDefaultZoom, PdfModeSwitcherStyle, PdfReadingMode,
    PdfTextSelectMode, PdfViewMode, ResizerFormat, ResizerResizeMode, SidebarDefaultTab,
    SidebarDocAutoOpen, StartupConfigLoader, ThemePreference, ToastCardPreset, ToastPosition,
    ToastSize, ToastTextSize, ToastTextStyle, ToastTextWrap, UiShadowLevel, WheelAction,
    WindowBehaviorMode,
};
use kadrj_resizer::{OutputFormat, ResizeMode};
use kadrj_ui::{IconName, ToastDelta, ToastTone, UiTheme};
use kadrj_viewer::{
    ActionId, CropPreset, CropUnits, FitResult, FolderCatalog, ImageFitter, MediaProperties,
    PdfExportScope, PdfExportSizeMode, PdfQualityProfile, PdfSaveMode, QatActionId, ReservedSpace,
    ResizePreset, ResizePresetAxis, ResizeUnits, RgbaFrame, TargetPage, TiffPageCache, TitleToken,
    ToolActionId,
};

use crate::annotate_flow::AnnotateMessage;
use crate::compress_flow::{CompressEstimateResult, DiskUndoResult, LiveCompressResult};
use crate::delete_flow::TiffPageDeleteResult;
use crate::edit_flow::EditSaveResult;
use crate::pdf_compress_flow::{
    PdfCompressCommitResult, PdfCompressEstimateResult, TiffPdfExportResult, TiffPdfPreviewResult,
};
use crate::pdf_export_flow::PdfExportCompletedResult;
use crate::pdf_sign::PdfSignMessage;
use crate::progress::ProgressOverlayTracker;
use crate::rotate_flow::{PdfRotateSaveResult, RotateSaveResult};
use crate::settings_view::SettingsTab;
use crate::viewer_canvas::{CanvasEvent, EdgeHoverZone};

pub(crate) const PDF_RESERVED: ReservedSpace = ReservedSpace::new(20.0, 20.0, 20.0, 20.0);
pub(crate) const GPU_SYNC_UPLOAD_LIMIT: usize = 1_500_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopoverKind {
    File,
    Edit,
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
    Outline,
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
    SetPdfReadingMode(PdfReadingMode),
    SetPdfTextSelectMode(PdfTextSelectMode),
    SetPdfSelectionColor(PdfHighlightColor),
    SetPdfModeSwitcherStyle(PdfModeSwitcherStyle),
    TogglePdfCoverSeparate,
    TogglePdfHighlightCurrentPage,
    SetPdfCurrentPageColor(PdfHighlightColor),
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
    ToggleConfirmDeleteToTrash,
    EdgeNavBtnHover(EdgeHoverZone),
    ConfirmBoundaryNav,
    CancelBoundaryNav,
    ToggleDeleteDontAskAgain,
    ConfirmDeleteToTrash,
    ConfirmDeleteTiffPage,
    DeleteCurrentTiffPage,
    CancelDeleteToTrash,
    RunToolAction(ToolActionId),
    ToggleSlideshow,
    SetSlideshowInterval(u16),
    SetSlideshowIntervalLive(u16),
    CopyFilePath,
    OpenContainingFolder,
    WindowDrag,
    WindowDragResize(window::Direction),
    WindowMaximizedSynced(bool),
    WindowScaleFactorSynced(f32),
    WindowMinimize,
    WindowToggleMaximize,
    WindowClose,
    DismissToast,
    ToastHover(bool),
    CancelActiveProgress,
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
    SetAnnotateUnsavedBehavior(AnnotateUnsavedBehavior),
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
    SetNotifAppMode(AppNotificationMode),
    ToggleNotifNativeBackground,
    ToggleNotifOsContextMenu,
    ToggleNotifOsShowDelta,
    SetNotifPosition(ToastPosition),
    SetNotifNativePosition(ToastPosition),
    SetNotifSize(ToastSize),
    SetNotifCardPreset(ToastCardPreset),
    SetNotifTextWrap(ToastTextWrap),
    SetNotifTextSize(ToastTextSize),
    SetNotifTextStyle(ToastTextStyle),
    SetNotifDurationSecs(u8),
    SetNotifDurationInput(String),
    ToggleNotifPauseOnHover,
    ToggleNotifCategory(NotificationCategory),
    SetNotifPreviewCategory(NotificationCategory),
    TestInAppToast,
    TestNativeToast,
    ToggleSigAutoSave,
    ToggleSigRememberPosition,
    SetSigDefaultWidthPercent(u8),
    SetSigCopySuffix(String),
    ToggleSigFlattenCryptoStamp,
    OpenSignaturesFolder,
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
    ShowPlannedFeature,
    FilmstripScrolled(ScrollViewport),
    DocScrollbarSetRatio(f32),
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
    TiffDownscaled {
        generation: u64,
        seq: u64,
        frame: Option<RgbaFrame>,
    },
    TiffDownscaleAllocated {
        generation: u64,
        seq: u64,
        handle: ImageHandle,
        allocation: Option<Allocation>,
    },
    PdfPageAllocated {
        generation: u64,
        reading_mode: PdfReadingMode,
        key: PdfRenderKey,
        handle: ImageHandle,
        allocation: Option<Allocation>,
    },
    PdfRegionAllocated {
        generation: u64,
        reading_mode: PdfReadingMode,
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
    RotateSaveCompleted(RotateSaveResult),
    PdfRotateSaveCompleted(PdfRotateSaveResult),
    TiffPageDeleteCompleted(TiffPageDeleteResult),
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
    DiskUndoCompleted(DiskUndoResult),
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
    PdfPasswordChanged(String),
    PdfPasswordSubmit,
    PdfPasswordCancel,
    ReopenPdfPasswordPrompt,
    PdfSearchQueryChanged(String),
    PdfSearchSubmit,
    PdfSearchNext,
    PdfSearchPrev,
    PdfSearchToggleCase,
    PdfSearchClose,
    Annotate(AnnotateMessage),
    PdfSign(PdfSignMessage),
}

pub(super) struct BgScanResult {
    pub(super) catalog: FolderCatalog,
}

pub(crate) struct ActiveToast {
    pub(crate) tone: ToastTone,
    pub(crate) icon: Option<IconName>,
    pub(crate) title: String,
    pub(crate) body: Option<String>,
    pub(crate) delta: Option<ToastDelta>,
    pub(super) remaining: Duration,
    pub(super) last_updated: Instant,
    pub(super) hovered: bool,
}

pub(super) struct BgChannels {
    pub(super) pending_loader: Option<StartupConfigLoader>,
    pub(super) pending_states_rx: Option<mpsc::Receiver<FileStateStore>>,
    pub(super) catalog_rx: Option<mpsc::Receiver<BgScanResult>>,
    pub(super) fm_sort_rx: Option<mpsc::Receiver<Option<FileManagerSort>>>,
}

impl BgChannels {
    pub(super) const fn new(
        pending_loader: Option<StartupConfigLoader>,
        pending_states_rx: Option<mpsc::Receiver<FileStateStore>>,
    ) -> Self {
        Self {
            pending_loader,
            pending_states_rx,
            catalog_rx: None,
            fm_sort_rx: None,
        }
    }

    pub(super) const fn has_pending(&self) -> bool {
        self.pending_loader.is_some()
            || self.pending_states_rx.is_some()
            || self.catalog_rx.is_some()
            || self.fm_sort_rx.is_some()
    }
}

#[derive(Default)]
pub(super) struct DeferredTimers {
    pub(super) file_states_save: Option<Instant>,
    pub(super) window_placement_save: Option<Instant>,
    pub(super) floating_bar_hide: Option<Instant>,
}

impl DeferredTimers {
    pub(super) const fn with_floating_hide(floating_bar_hide: Option<Instant>) -> Self {
        Self {
            file_states_save: None,
            window_placement_save: None,
            floating_bar_hide,
        }
    }

    pub(super) const fn has_pending(&self) -> bool {
        self.file_states_save.is_some()
            || self.window_placement_save.is_some()
            || self.floating_bar_hide.is_some()
    }
}

pub(super) struct AppRuntime {
    pub(super) channels: BgChannels,
    pub(super) timers: DeferredTimers,
    pub(super) ui_theme: UiTheme,
}

#[derive(Default)]
pub(crate) struct FeedbackState {
    pub(super) osd_message: Option<(String, Instant)>,
    pub(super) toast: Option<ActiveToast>,
    pub(crate) progress_tracker: ProgressOverlayTracker,
}

pub(crate) struct SvgOverlay {
    pub(crate) handle: ImageHandle,
    pub(crate) region_uv: [f32; 4],
    pub(super) _allocation: Option<Allocation>,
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
    pub(super) const fn new(now: Instant) -> Self {
        Self {
            frame_index: 0,
            paused: false,
            last_step: now,
        }
    }

    pub(super) fn reset(&mut self) {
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

pub(super) struct PendingImageCommit {
    pub(super) seq: u64,
    pub(super) handle: ImageHandle,
    pub(super) source: RgbaFrame,
    pub(super) transformed: RgbaFrame,
    pub(super) zoom: PendingImageZoom,
    pub(super) autofit: bool,
    pub(super) rerender_svg: bool,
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
    pub(super) pending_image: Option<PendingImageCommit>,
    pub(crate) stale_visual: Option<StaleVisual>,
    pub(crate) active_is_pdf: bool,
}

impl FrameTransitionState {
    pub(crate) fn pending_source(&self) -> Option<&RgbaFrame> {
        self.pending_image.as_ref().map(|p| &p.source)
    }

    pub(crate) fn pending_displayed(&self) -> Option<&RgbaFrame> {
        self.pending_image.as_ref().map(|p| &p.transformed)
    }

    pub(crate) fn clear_pending_image(&mut self) {
        self.pending_image = None;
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
    pub cli_open_sign: bool,
    pub cli_sign_files: Vec<PathBuf>,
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
    pub(super) const fn has_pending_timer(&self) -> bool {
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

#[derive(Debug, Clone)]
pub(crate) struct PdfPasswordPrompt {
    pub(crate) path: PathBuf,
    pub(crate) file_name: String,
    pub(crate) input: String,
    pub(crate) attempted_password: Option<String>,
    pub(crate) wrong_password: bool,
    pub(crate) submitting: bool,
}

#[derive(Debug, Default)]
pub(crate) struct PdfAuthState {
    pub(crate) passwords: HashMap<String, String>,
    pub(crate) prompt: Option<PdfPasswordPrompt>,
    pub(crate) password_needed: bool,
}

pub(crate) struct TiffDownscaleOverlay {
    pub(crate) handle: ImageHandle,
    pub(super) _allocation: Option<Allocation>,
}

pub(crate) struct TiffRuntime {
    pub(crate) cache: TiffPageCache,
    pub(crate) pending_state: Option<FileViewState>,
    pub(crate) active_is_tiff: bool,
    pub(crate) downscale_overlay: Option<TiffDownscaleOverlay>,
    pub(crate) downscale_last_target: Option<(u64, u32, u32)>,
    pub(crate) downscale_debounce: Option<Instant>,
}

impl TiffRuntime {
    pub(crate) fn spawn(budget_bytes: usize) -> Self {
        Self {
            cache: TiffPageCache::spawn(budget_bytes),
            pending_state: None,
            active_is_tiff: false,
            downscale_overlay: None,
            downscale_last_target: None,
            downscale_debounce: None,
        }
    }

    pub(crate) fn clear_downscale(&mut self) {
        self.downscale_overlay = None;
        self.downscale_last_target = None;
        self.downscale_debounce = None;
    }
}
