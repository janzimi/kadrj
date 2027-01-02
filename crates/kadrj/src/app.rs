//! Main KadrJ application state, non-blocking startup (`Window -> Image -> Navigation`),
//! worker polling, input dispatch, and window lifecycle.

mod canvas_input;
mod doc_scrollbar;
mod media;
mod navigation;
mod pdf;
mod settings_layout;
mod types;
mod view;
mod window_input;

pub(crate) use self::media::{TiffEditUpdate, reindex_tiff_after_edit_bg};
pub(crate) use self::pdf::{pdf_password_input_id, pdf_reading_mode_label_key};
pub(crate) use self::types::{
    ActiveToast, GPU_SYNC_UPLOAD_LIMIT, PDF_RESERVED, PdfPasswordPrompt, PendingBoundaryNav,
    PendingImageZoom,
};
pub use self::types::{AppBoot, FilmstripTab, Message, PopoverKind};

use self::types::{
    AnimPlaybackState, AppRuntime, BgChannels, DeferredTimers, FeedbackState, FloatingDragState,
    FrameTransitionState, FullscreenReturnState, HoverMenusState, PdfAuthState, SvgRenderState,
    TiffRuntime,
};
use self::window_input::{
    listen_events_dragging, listen_events_idle, listen_events_menu_open, sync_linux_maximized_task,
    sync_window_scale_task,
};

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use iced::widget::image::{Allocation, Handle as ImageHandle};
use iced::{Point, Size, Subscription, Task, Theme, time, window};
use kadrj_pdf::{PdfDocumentInfo, PdfDocumentLayout, PdfPageCache, PdfRegionKey, PdfRenderKey};
use kadrj_platform::{
    AppNotificationMode, BottomBarStyle, ConfigStore, DarkVariant, DisplayBackend,
    EditPanelPosition, FileStateStore, FileViewState, KadrjConfig, LanguageMode,
    NotificationCategory, SystemPrefs, SystemTheme, TaskbarProgress, Win32Chrome,
    always_on_top_supported, copy_text, detect_display_backend, detect_pdf_cache_budget_bytes,
    detect_pdf_max_interactive_side, detect_pdf_rendered_budget_bytes,
    detect_preloader_budget_bytes, detect_system_prefs, open_local_path,
};
use kadrj_ui::{
    DEFAULT_ACCENT, IconName, ThemePalette, ThemeVariant, ToastTone, UiTheme, UiTokens,
};
use kadrj_viewer::{
    ActionId, DecodedMedia, FolderCatalog, FolderWatcher, ImageFitter, InputMode, Keymap,
    MediaProperties, Preloader, ReservedSpace, RgbaFrame, SizeUnits, TargetPage, TitleContext,
    ToolActionId, ViewportSize, decode_image_path, format_label_from_path, format_title,
};
use rust_i18n::t;

use crate::annotate_flow::AnnotateState;
use crate::compress_flow::CompressState;
use crate::delete_flow::{DeletePageState, PendingDeleteConfirm};
use crate::edit_flow::EditState;
use crate::notifications::{
    ToastNotice, ToastSample, dispatch_notice_native_toast, is_alert_notification,
};
use crate::pdf_sign::PdfSignState;
use crate::pdf_tools::PdfToolsState;
use crate::rotate_flow::RotateState;
use crate::settings_view::SettingsTab;
use crate::thumb_worker::FileThumbWorker;
use crate::viewer_canvas::EdgeHoverZone;

const POLL_TICK_MS: u64 = 16;
const ACTIVE_POLL_MS: u64 = 33;
const PROGRESS_POLL_MS: u64 = 100;
const IDLE_WATCHER_POLL_MS: u64 = 500;
const EDIT_RESERVED: ReservedSpace = ReservedSpace::new(24.0, 24.0, 24.0, 24.0);
const FULLSCREEN_HIDE_SECS: u64 = 2;
const OSD_VISIBLE_MS: u64 = 1200;

pub struct KadrjApp {
    pub(crate) window_id: Option<window::Id>,
    pub(crate) backend: DisplayBackend,
    rt: AppRuntime,
    pub(crate) store: Option<ConfigStore>,
    pub(crate) user_modified: bool,
    pub(crate) config: KadrjConfig,
    pub(crate) system_prefs: SystemPrefs,
    pub(crate) keymap: Keymap,
    pub(crate) taskbar: TaskbarProgress,
    pub(crate) file_states: FileStateStore,
    pub(crate) pending_file_state: Option<FileViewState>,
    pub(crate) tiff: TiffRuntime,

    pub(crate) catalog: FolderCatalog,
    pub(crate) watcher: Option<FolderWatcher>,
    pub(crate) preloader: Preloader<DecodedMedia>,
    pub(crate) pdf_cache: PdfPageCache,
    pub(crate) file_thumb_worker: FileThumbWorker,
    pub(crate) file_thumb_generation: u64,
    pub(crate) file_thumbs_pending: bool,
    pub(crate) file_thumbs: HashMap<PathBuf, ImageHandle>,
    pub(crate) tiff_thumbs: HashMap<usize, ImageHandle>,

    pub(crate) active_path: Option<PathBuf>,
    pub(crate) active_media: Option<Arc<DecodedMedia>>,
    pub(crate) active_handle: Option<ImageHandle>,
    pub(crate) source_rgba: Option<RgbaFrame>,
    pub(crate) active_rgba: Option<RgbaFrame>,
    pub(crate) frame_state: FrameTransitionState,
    pub(crate) edit: EditState,
    pub(crate) rotate: RotateState,
    pub(crate) compress: CompressState,
    pub(crate) annotate: AnnotateState,
    pub(crate) delete_page: DeletePageState,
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
    pub(crate) pdf_rendered_sizes: HashMap<usize, (u32, u32)>,
    pub(crate) pdf_rendered_budget_bytes: usize,
    pub(crate) pdf_max_interactive_side: u32,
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
    pub(crate) pdf_auth: PdfAuthState,
    pub(crate) pdf_tools: PdfToolsState,
    pub(crate) pdf_sign: PdfSignState,

    pub(crate) fitter: ImageFitter,
    pub(crate) viewport_size: ViewportSize,
    pub(crate) window_pos: (i32, i32),
    pub(crate) window_size: Size,
    pub(crate) display_scale_factor: f32,
    pub(crate) window_maximized: bool,
    pub(crate) window_focused: bool,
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
    pub(crate) settings_open: bool,
    pub(crate) settings_tab: SettingsTab,
    pub(crate) settings_search: String,
    pub(crate) settings_accent_hex: String,
    pub(crate) settings_fixed_width: String,
    pub(crate) settings_fixed_height: String,
    pub(crate) settings_resizer_width: String,
    pub(crate) settings_pdf_dpi: String,
    pub(crate) settings_pdf_export_dpi: String,
    pub(crate) settings_notif_duration: String,
    pub(crate) settings_accent_picker_open: bool,
    pub(crate) settings_reset_confirm: bool,
    pub(crate) settings_notif_preview_category: NotificationCategory,
    pub(crate) pending_boundary_nav: Option<PendingBoundaryNav>,
    pub(crate) pending_delete_confirm: Option<PendingDeleteConfirm>,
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
    pub(crate) feedback: FeedbackState,
}

pub fn apply_locale(mode: LanguageMode) {
    rust_i18n::set_locale(mode.resolve().code());
}

struct BootInit {
    config: KadrjConfig,
    store: Option<ConfigStore>,
    rt: AppRuntime,
    file_states: FileStateStore,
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
    initial_notif_duration: String,
    system_prefs: SystemPrefs,
    backend: DisplayBackend,
    keymap: Keymap,
    preloader: Preloader<DecodedMedia>,
    pdf_cache: PdfPageCache,
    pdf_rendered_budget_bytes: usize,
    pdf_max_interactive_side: u32,
    tiff: TiffRuntime,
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
        let pdf_cache = PdfPageCache::spawn(detect_pdf_cache_budget_bytes());
        let pdf_rendered_budget_bytes = detect_pdf_rendered_budget_bytes();
        let pdf_max_interactive_side = detect_pdf_max_interactive_side();
        pdf_cache.set_reading_mode(boot.config.viewer.pdf_reading_mode);
        let tiff = TiffRuntime::spawn(budget);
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
        let initial_notif_duration = boot.config.notifications.duration_secs.to_string();
        let now = Instant::now();
        let autohide_secs = boot.config.ui_layout.floating_toolbar_autohide_secs;
        let floating_bar_hide_due =
            (autohide_secs > 0).then(|| now + Duration::from_secs(u64::from(autohide_secs)));
        let viewport_size = ViewportSize::new(
            f64::from(boot.initial_size.width),
            f64::from(boot.initial_size.height),
        );
        let rt = AppRuntime {
            channels: BgChannels::new(boot.pending_loader, pending_states_rx),
            timers: DeferredTimers::with_floating_hide(floating_bar_hide_due),
            ui_theme: cached_ui_theme,
        };
        let mut app = Self::from_boot(BootInit {
            config: boot.config,
            store: boot.store,
            rt,
            file_states,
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
            initial_notif_duration,
            system_prefs,
            backend,
            keymap,
            preloader,
            pdf_cache,
            pdf_rendered_budget_bytes,
            pdf_max_interactive_side,
            tiff,
            taskbar,
            now,
        });
        if boot.cli_open_sign {
            app.pdf_sign.pending_open_on_load = true;
            if !boot.cli_sign_files.is_empty() {
                app.pdf_sign.batch.push_unique_pdfs(boot.cli_sign_files);
            }
        }
        let init_tasks = Task::batch([
            window::oldest().map(Message::WindowIdReady),
            Task::done(Message::BootstrapTarget(boot.cli_target)),
        ]);
        (app, init_tasks)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "flat KadrjApp struct literal in boot constructor"
    )]
    fn from_boot(init: BootInit) -> Self {
        Self {
            window_id: None,
            backend: init.backend,
            rt: init.rt,
            store: init.store,
            user_modified: false,
            config: init.config,
            system_prefs: init.system_prefs,
            keymap: init.keymap,
            taskbar: init.taskbar,
            file_states: init.file_states,
            pending_file_state: None,
            tiff: init.tiff,
            catalog: FolderCatalog::default(),
            watcher: None,
            preloader: init.preloader,
            pdf_cache: init.pdf_cache,
            file_thumb_worker: FileThumbWorker::spawn(),
            file_thumb_generation: 0,
            file_thumbs_pending: false,
            file_thumbs: HashMap::new(),
            tiff_thumbs: HashMap::new(),
            active_path: None,
            active_media: None,
            active_handle: None,
            source_rgba: None,
            active_rgba: None,
            frame_state: FrameTransitionState::default(),
            edit: EditState::default(),
            rotate: RotateState::default(),
            compress: CompressState::default(),
            annotate: AnnotateState::default(),
            delete_page: DeletePageState::default(),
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
            pdf_rendered_sizes: HashMap::new(),
            pdf_rendered_budget_bytes: init.pdf_rendered_budget_bytes,
            pdf_max_interactive_side: init.pdf_max_interactive_side,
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
            pdf_auth: PdfAuthState::default(),
            pdf_tools: PdfToolsState::default(),
            pdf_sign: PdfSignState::default(),
            fitter: ImageFitter::default(),
            viewport_size: init.viewport_size,
            window_pos: (0, 0),
            window_size: init.initial_size,
            display_scale_factor: 1.0,
            window_maximized: init.initial_maximized,
            window_focused: true,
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
            settings_open: false,
            settings_tab: SettingsTab::General,
            settings_search: String::new(),
            settings_accent_hex: init.initial_accent_hex,
            settings_fixed_width: init.initial_fixed_width,
            settings_fixed_height: init.initial_fixed_height,
            settings_resizer_width: init.initial_resizer_width,
            settings_pdf_dpi: init.initial_pdf_dpi,
            settings_pdf_export_dpi: init.initial_pdf_export_dpi,
            settings_notif_duration: init.initial_notif_duration,
            settings_accent_picker_open: false,
            settings_reset_confirm: false,
            settings_notif_preview_category: NotificationCategory::Compression,
            pending_boundary_nav: None,
            pending_delete_confirm: None,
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
            feedback: FeedbackState::default(),
        }
    }

    pub fn app_title(&self) -> String {
        let marker = if self.has_unsaved_edits() || self.has_unsaved_annotations() {
            "• "
        } else {
            ""
        };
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
        self.rt.ui_theme = Self::compute_ui_theme(&self.config, self.system_prefs);
    }

    pub fn ui_theme(&self) -> UiTheme {
        self.rt.ui_theme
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
            && !self.is_annotate_active()
            && !self.has_unsaved_annotations()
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
        let has_fast_work =
            self.is_loading
                || self.filmstrip_scroll_pending
                || self.is_apply_blink_active()
                || self.rt.channels.has_pending()
                || self.pdf_zoom_debounce.is_some()
                || self.pdf_region_debounce.is_some()
                || self.svg_state.debounce.is_some()
                || self.tiff.downscale_debounce.is_some()
                || self.feedback.osd_message.is_some()
                || self.feedback.toast.as_ref().is_some_and(|toast| {
                    !(toast.hovered && self.config.notifications.pause_on_hover)
                })
                || (self.fullscreen && self.fullscreen_bar_visible)
                || self.hover_menus.has_pending_timer()
                || self.annotate.has_pending_timer()
                || self.pdf_cache.has_pending_work()
                || self.tiff.cache.has_pending_work()
                || self.file_thumb_worker.has_pending_work()
                || self.compress.has_pending_work()
                || self.pdf_sign.committing
                || self.annotate.saving
                || self.rotate.is_pending();
        if has_fast_work {
            return Some(ACTIVE_POLL_MS);
        }
        let has_progress_work = self.is_saving()
            || self.rotate.has_pending_work()
            || self.feedback.progress_tracker.needs_poll()
            || self.active_progress_source().is_some();
        if has_progress_work {
            return Some(PROGRESS_POLL_MS);
        }
        (self.watcher.is_some() || self.rt.timers.has_pending()).then_some(IDLE_WATCHER_POLL_MS)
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
            if let Some(mut loader) = self.rt.channels.pending_loader.take() {
                let _ = loader.wait_blocking();
            }
            self.store = Some(ConfigStore::open(self.config.clone()));
        }
        if let Some(store) = &self.store {
            let _ = store.schedule_save(self.config.clone());
        }
    }

    pub(crate) fn is_pdf_active(&self) -> bool {
        self.pdf_info.is_some() || self.frame_state.active_is_pdf
    }

    pub(crate) fn is_multipage_active(&self) -> bool {
        self.total_pages() > 1
    }

    pub(crate) fn sidebar_has_doc_tabs(&self) -> bool {
        self.is_multipage_active() || self.is_pdf_active()
    }

    pub(crate) fn pdf_has_outline(&self) -> bool {
        self.pdf_info
            .as_ref()
            .is_some_and(PdfDocumentInfo::has_outline)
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
        if self.is_annotate_active() {
            return InputMode::Annotate;
        }
        if self.is_pdf_active() && self.pdf_tools.text_tool_active {
            return InputMode::PdfTextSelect;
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
        let format_label = self
            .active_properties
            .as_ref()
            .map(|p| p.format_label.clone())
            .or_else(|| format_label_from_path(path));
        let ctx = TitleContext {
            filename,
            index: self.catalog.current_index(),
            total: (!self.catalog.is_empty()).then_some(self.catalog.len()),
            dimensions,
            size_bytes,
            zoom_percent,
            page: (total_pages > 1).then_some((self.current_page, total_pages)),
            folder_name,
            format_label,
        };
        format_title(&self.config.viewer.title_template, &ctx, self.size_units())
    }

    pub(crate) fn show_toast(
        &mut self,
        tone: ToastTone,
        title: impl Into<String>,
        body: Option<String>,
    ) {
        let category = match tone {
            ToastTone::Warning | ToastTone::Danger => NotificationCategory::Alerts,
            ToastTone::Info | ToastTone::Success => NotificationCategory::Interface,
        };
        let mut notice = ToastNotice::new(category, tone, title);
        if let Some(detail) = body {
            notice = notice.with_body(detail);
        }
        self.notify_toast(notice);
    }

    pub(crate) fn flush_config_before_native_toast(&self) {
        if cfg!(windows)
            && let Some(store) = &self.store
        {
            let _ = store.flush();
        }
    }

    pub(crate) fn push_active_toast(
        &mut self,
        category: NotificationCategory,
        sample: ToastSample,
    ) {
        let is_alert = is_alert_notification(category, sample.tone);
        let secs = self.config.notifications.effective_duration_secs(is_alert);
        self.feedback.toast = Some(ActiveToast {
            tone: sample.tone,
            icon: sample.icon,
            title: sample.title,
            body: sample.body,
            delta: sample.delta,
            remaining: Duration::from_secs(u64::from(secs)),
            last_updated: Instant::now(),
            hovered: false,
        });
    }

    pub(crate) fn notify_toast(&mut self, notice: ToastNotice) {
        let notif = &self.config.notifications;
        if !notif.is_category_enabled(notice.category) {
            return;
        }
        let route_to_os = notif.app_mode == AppNotificationMode::Os
            || (!self.window_focused
                && notice.allow_background_native
                && notif.native_background_enabled);
        if route_to_os {
            self.flush_config_before_native_toast();
            let _ = dispatch_notice_native_toast(&notice, &self.config.notifications);
            return;
        }
        if self.config.notifications.app_mode != AppNotificationMode::InApp {
            return;
        }
        let icon = (notice.category == NotificationCategory::Deletion).then_some(IconName::Trash);
        self.push_active_toast(
            notice.category,
            ToastSample {
                tone: notice.tone,
                icon,
                title: notice.title,
                body: notice.body,
                delta: notice.delta,
            },
        );
    }

    pub(crate) fn show_toast_preview(&mut self, category: NotificationCategory) {
        let sample = crate::notifications::sample_toast_for_category(category);
        self.push_active_toast(category, sample);
    }

    fn advance_toast_timer(&mut self, now: Instant) {
        if let Some(toast) = self.feedback.toast.as_mut() {
            let step = now.saturating_duration_since(toast.last_updated);
            toast.last_updated = now;
            let paused = toast.hovered && self.config.notifications.pause_on_hover;
            if !paused {
                toast.remaining = toast.remaining.saturating_sub(step);
                if toast.remaining.is_zero() {
                    self.feedback.toast = None;
                }
            }
        }
    }

    fn copy_active_file_path(&mut self) {
        if let Some(path) = &self.active_path
            && copy_text(&path.to_string_lossy()).is_ok()
        {
            self.notify_toast(ToastNotice::new(
                NotificationCategory::Clipboard,
                ToastTone::Success,
                t!("msg.copied_path"),
            ));
        }
    }

    pub(crate) fn show_osd(&mut self, text_msg: impl Into<String>) {
        self.feedback.osd_message = Some((text_msg.into(), Instant::now()));
    }

    fn sync_pending_loader(&mut self) {
        let Some(loader) = self.rt.channels.pending_loader.as_mut() else {
            return;
        };
        let Some(disk_config) = loader.try_poll().map(|report| report.config.clone()) else {
            return;
        };
        self.rt.channels.pending_loader = None;
        if self.user_modified {
            let store = ConfigStore::open(self.config.clone());
            let _ = store.schedule_save(self.config.clone());
            self.store = Some(store);
        } else {
            apply_locale(disk_config.language);
            self.keymap = Keymap::from_config(&disk_config.keymap, &disk_config.viewer);
            self.taskbar
                .set_enabled(disk_config.viewer.taskbar_progress, None);
            self.pdf_cache
                .set_reading_mode(disk_config.viewer.pdf_reading_mode);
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
            self.settings_notif_duration = disk_config.notifications.duration_secs.to_string();
            self.config = disk_config;
            self.refresh_ui_theme();
            self.reset_floating_bar_autohide();
        }
    }

    fn advance_timers(&mut self, now: Instant, tasks: &mut Vec<Task<Message>>) {
        if !self.anim.paused
            && self.is_image_unedited()
            && !self.is_editing_tool_active()
            && !self.is_compress_panel_open()
            && !self.is_annotate_active()
            && !self.has_unsaved_annotations()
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
            && !self.annotate.popover_open()
            && now.duration_since(self.last_pointer_move)
                >= Duration::from_secs(FULLSCREEN_HIDE_SECS)
        {
            self.fullscreen_bar_visible = false;
        }

        if let Some((_, at)) = &self.feedback.osd_message
            && now.duration_since(*at) >= Duration::from_millis(OSD_VISIBLE_MS)
        {
            self.feedback.osd_message = None;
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
        if let Some(due) = self.tiff.downscale_debounce
            && now >= due
        {
            self.tiff.downscale_debounce = None;
            tasks.push(self.maybe_downscale_tiff());
        }
        if let Some(task) = self.poll_compress_debounce(now) {
            tasks.push(task);
        }
        if self.pending_delete_confirm.is_none()
            && !self.delete_page.active
            && let Some(task) = self.poll_rotate_debounce(now)
        {
            tasks.push(task);
        }
        self.sync_progress_overlay(now);
        if self.filmstrip_scroll_pending {
            self.filmstrip_scroll_pending = false;
            tasks.push(self.ensure_filmstrip_item_visible(true));
        }
        if let Some(due) = self.rt.timers.file_states_save
            && now >= due
        {
            self.rt.timers.file_states_save = None;
            self.file_states.save_if_dirty_async();
        }
        if let Some(due) = self.rt.timers.window_placement_save
            && now >= due
        {
            self.rt.timers.window_placement_save = None;
            self.record_window_placement();
            tasks.push(sync_linux_maximized_task(self.window_id));
        }
        if let Some(due) = self.rt.timers.floating_bar_hide
            && now >= due
        {
            self.rt.timers.floating_bar_hide = None;
            if self.config.ui_layout.floating_toolbar_autohide_secs > 0
                && !self.floating_bar_hovered
                && self.floating_drag.is_none()
                && !self.annotate.popover_open()
            {
                self.floating_bar_visible = false;
            }
        }

        self.advance_hover_menu_timers(now);
        self.advance_annotate_popover_timer(now);
        self.advance_toast_timer(now);
    }

    fn poll_workers(&mut self, now: Instant) -> Task<Message> {
        self.sync_pending_loader();
        if let Some(rx) = &self.rt.channels.pending_states_rx {
            match rx.try_recv() {
                Ok(loaded) => {
                    self.file_states.merge_loaded(loaded);
                    self.rt.channels.pending_states_rx = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.rt.channels.pending_states_rx = None;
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
                ImageHandle::from_rgba(
                    ready.frame.width,
                    ready.frame.height,
                    ready.frame.into_pixels_vec(),
                ),
            );
        }
        for page_ready in self.file_thumb_worker.poll_tiff_pages() {
            if page_ready.generation == self.media_generation {
                self.tiff_thumbs.insert(
                    page_ready.page_index,
                    ImageHandle::from_rgba(
                        page_ready.frame.width,
                        page_ready.frame.height,
                        page_ready.frame.into_pixels_vec(),
                    ),
                );
            }
        }
        self.advance_timers(now, &mut tasks);
        Task::batch(tasks)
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
            Message::WindowScaleFactorSynced(scale) => self.handle_window_scale_synced(scale),
            Message::WindowMinimize => self
                .window_id
                .map_or_else(Task::none, |id| window::minimize(id, true)),
            Message::WindowToggleMaximize => {
                self.window_maximized = !self.window_maximized;
                self.window_id
                    .map_or_else(Task::none, window::toggle_maximize)
            }
            Message::WindowClose => self.request_close_window(),
            Message::CancelActiveProgress => {
                self.cancel_active_progress();
                Task::none()
            }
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
            Message::ToggleDeleteDontAskAgain => {
                if let Some(pending) = self.pending_delete_confirm.as_mut()
                    && pending.shows_dont_ask_checkbox()
                {
                    pending.dont_ask_again = !pending.dont_ask_again;
                }
                Task::none()
            }
            Message::ConfirmDeleteToTrash => self.confirm_delete_to_trash(),
            Message::ConfirmDeleteTiffPage => self.confirm_delete_tiff_page(),
            Message::DeleteCurrentTiffPage => self.start_delete_tiff_page(self.current_page),
            Message::CancelDeleteToTrash => {
                self.pending_delete_confirm = None;
                Task::none()
            }
            Message::PdfPasswordChanged(val) => {
                self.handle_pdf_password_changed(val);
                Task::none()
            }
            Message::PdfPasswordSubmit => self.submit_pdf_password(),
            Message::PdfPasswordCancel => {
                self.cancel_pdf_password_prompt();
                Task::none()
            }
            Message::ReopenPdfPasswordPrompt => self.reopen_pdf_password_prompt(),
            Message::FilmstripScrolled(viewport) => {
                let offset = viewport.absolute_offset();
                let bounds = viewport.bounds();
                self.filmstrip_scroll_state = Some((offset.y, bounds.height));
                if self.filmstrip_tab == FilmstripTab::Pages {
                    self.sync_tiff_page_thumbs();
                }
                Task::none()
            }
            Message::DocScrollbarSetRatio(ratio) => self.handle_doc_scrollbar_ratio(ratio),
            Message::Annotate(ann_msg) => self.handle_annotate_message(ann_msg),
            Message::PdfSign(sign_msg) => self.handle_pdf_sign_message(sign_msg),
            other => {
                let mut slot = Some(other);
                if let Some(task) = self.try_update_compress_message(&mut slot) {
                    task
                } else if let Some(task) = self.try_update_pdf_search_message(&mut slot) {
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
                self.refresh_display_scale_factor();
                self.sync_win32_chrome();
                let mut tasks = Vec::new();
                tasks.push(sync_linux_maximized_task(id));
                tasks.push(sync_window_scale_task(id));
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
                    if self.sidebar_has_doc_tabs() && self.filmstrip_tab != FilmstripTab::Files {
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
                self.schedule_tiff_downscale();
                Task::none()
            }
            Message::SetFilmstripTab(tab) => {
                self.filmstrip_tab = tab;
                self.sync_page_input();
                self.sync_tiff_page_thumbs();
                self.maybe_enqueue_pending_folder_thumbs();
                self.ensure_filmstrip_item_visible(true)
            }
            Message::SetPdfViewMode(mode) => {
                self.config.viewer.pdf_view_mode = mode;
                self.refresh_pdf_view_mode()
            }
            Message::SetPdfReadingMode(mode) => self.set_pdf_reading_mode(mode, false),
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
                self.copy_active_file_path();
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
}
