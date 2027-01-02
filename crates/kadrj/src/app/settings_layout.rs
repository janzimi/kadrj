//! Settings handlers, UI layout controls, hover menus, and floating toolbar logic for
//! [`KadrjApp`].

use std::time::{Duration, Instant};

use iced::{Point, Task};
use kadrj_platform::{
    DEFAULT_TITLE_TEMPLATE, DarkVariant, EdgeNavMode, FloatingBarOrientation, KadrjConfig,
    KeymapConfig, MAX_EDGE_NAV_SIZE_PX, MAX_FIXED_WINDOW_HEIGHT, MAX_FIXED_WINDOW_WIDTH,
    MAX_FLOATING_AUTOHIDE_SECS, MAX_SIDEBAR_WIDTH_PX, MAX_TOAST_DURATION_SECS,
    MIN_EDGE_NAV_SIZE_PX, MIN_FIXED_WINDOW_HEIGHT, MIN_FIXED_WINDOW_WIDTH, MIN_SIDEBAR_WIDTH_PX,
    MIN_TOAST_DURATION_SECS, NotificationCategory, PdfModeSwitcherStyle, SidebarDefaultTab,
    SidebarDocAutoOpen, SignatureStore, ThemePreference, WindowBehaviorMode, open_allowed_url,
    open_local_path,
};
use kadrj_ui::{
    ACCENT_PRESETS, DEFAULT_ACCENT, MAX_UI_SCALE_PERCENT, MIN_UI_SCALE_PERCENT, ThemeVariant,
    ToastTone,
};
use kadrj_viewer::{
    CatalogSort, Keymap, MAX_COMPRESS_SIDE, MAX_PDF_COMPRESS_DPI, MIN_PDF_COMPRESS_DPI,
    reorder_tool_action, reset_bottom_bar_layout, set_action_placement, toggle_qat_action,
    toggle_token,
};
use rust_i18n::t;

use crate::notifications::ToastSample;
use crate::overlays::{
    floating_toolbar_bounds_size, floating_toolbar_origin, px_to_floating_rel,
    rel_permille_from_ratio,
};
use crate::settings_sections::parse_hex_accent;
use crate::settings_view::{SettingsTab, reset_tab_defaults};
use crate::viewer_canvas::EdgeHoverZone;

use super::pdf::PDF_ZOOM_DEBOUNCE_MS;
use super::types::{FilmstripTab, FloatingDragState, PopoverKind};
use super::{KadrjApp, Message, apply_locale};

const TOP_MENU_HOVER_OPEN_MS: u64 = 120;
const HOVER_MENU_CLOSE_GRACE_MS: u64 = 180;

impl KadrjApp {
    pub(super) fn open_settings(&mut self, tab: Option<SettingsTab>) {
        self.close_all_menus_and_popovers();
        self.matrix_drag_action = None;
        self.floating_drag = None;
        self.edge_nav_hover = EdgeHoverZone::None;
        self.edge_nav_btn_hover = EdgeHoverZone::None;
        self.settings_open = true;
        self.settings_notif_duration = self.config.notifications.duration_secs.to_string();
        if let Some(target) = tab {
            self.settings_tab = target;
        }
        self.sync_win32_chrome();
    }

    pub(super) fn close_settings(&mut self) -> Task<Message> {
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

    pub(super) fn advance_hover_menu_timers(&mut self, now: Instant) {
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

    pub(super) fn schedule_floating_bar_hide(&mut self) {
        let secs = self.config.ui_layout.floating_toolbar_autohide_secs;
        if secs > 0
            && self.config.ui_layout.floating_toolbar_enabled
            && !self.floating_bar_hovered
            && self.floating_drag.is_none()
        {
            self.rt.timers.floating_bar_hide =
                Some(Instant::now() + Duration::from_secs(u64::from(secs)));
        } else {
            self.rt.timers.floating_bar_hide = None;
        }
    }

    pub(super) fn reset_floating_bar_autohide(&mut self) {
        self.floating_bar_visible = true;
        self.schedule_floating_bar_hide();
    }

    fn start_floating_bar_drag(&mut self) {
        self.annotate.close_popover();
        self.floating_bar_visible = true;
        self.rt.timers.floating_bar_hide = None;
        let ui = self.ui_theme();
        let (start_px, start_rel) = floating_toolbar_origin(self, &ui);
        self.floating_drag = Some(FloatingDragState {
            start_px,
            anchor_cursor: None,
            current_rel: start_rel,
            moved: false,
        });
    }

    pub(super) fn update_floating_bar_drag(&mut self, position: Point) {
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

    pub(super) fn finish_floating_bar_drag(&mut self) {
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

    pub(super) fn close_top_menu(&mut self) {
        let was_open = self.inline_menu_open
            || matches!(
                self.active_popover,
                Some(PopoverKind::File | PopoverKind::Edit | PopoverKind::Help)
            );
        self.inline_menu_open = false;
        self.hover_menus.inline_menu_pinned = false;
        self.hover_menus.top_menu_hovered = false;
        self.hover_menus.top_popover_hovered = false;
        self.hover_menus.top_menu_open_due = None;
        self.hover_menus.top_menu_close_due = None;
        if matches!(
            self.active_popover,
            Some(PopoverKind::File | PopoverKind::Edit | PopoverKind::Help)
        ) {
            self.active_popover = None;
        }
        if was_open {
            self.sync_win32_chrome();
        }
    }

    pub(super) fn close_pdf_modes_popover(&mut self) {
        self.hover_menus.pdf_switcher_pinned = false;
        self.hover_menus.pdf_popover_hovered = false;
        self.hover_menus.pdf_popover_close_due = None;
        if self.active_popover == Some(PopoverKind::PdfModes) {
            self.active_popover = None;
        }
    }

    pub(crate) fn close_all_menus_and_popovers(&mut self) {
        self.active_popover = None;
        self.annotate.close_popover();
        self.hover_menus.suppress_top_hover_reopen = false;
        self.hover_menus.pdf_switcher_pinned = false;
        self.hover_menus.pdf_popover_hovered = false;
        self.hover_menus.pdf_popover_close_due = None;
        self.close_top_menu();
    }

    pub(super) fn close_menus_on_outside_click(&mut self) {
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
                    self.rt.timers.floating_bar_hide = None;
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
                    Some(PopoverKind::File | PopoverKind::Edit | PopoverKind::Help)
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

    pub(super) fn update_ui_layout_message(&mut self, message: &Message) -> bool {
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
            Message::DismissToast => self.feedback.toast = None,
            Message::ToastHover(hovered) => {
                if let Some(toast) = self.feedback.toast.as_mut() {
                    toast.hovered = *hovered;
                    toast.last_updated = Instant::now();
                }
            }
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
                self.rt.timers.file_states_save = None;
                let _ = self.file_states.clear();
                self.show_toast(ToastTone::Info, t!("settings.file_state_cleared"), None);
            }
            Message::ToggleBackupOriginalToTrash => {
                self.config.viewer.backup_original_to_trash =
                    !self.config.viewer.backup_original_to_trash;
                self.persist();
            }
            Message::SetAnnotateUnsavedBehavior(mode) => {
                self.config.viewer.annotate_unsaved_behavior = *mode;
                self.persist();
            }
            Message::ToggleConfirmDeleteToTrash => {
                self.config.viewer.confirm_delete_to_trash =
                    !self.config.viewer.confirm_delete_to_trash;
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
            Message::SetPdfCurrentPageColor(color) => {
                if self.config.viewer.pdf_current_page_color != *color {
                    self.config.viewer.pdf_current_page_color = *color;
                    self.persist();
                }
            }
            Message::SetPdfTextSelectMode(mode) => {
                if self.config.viewer.pdf_text_select_mode != *mode {
                    self.config.viewer.pdf_text_select_mode = *mode;
                    self.persist();
                    self.sync_pdf_visible_text_layers();
                }
            }
            Message::SetPdfSelectionColor(color) => {
                if self.config.viewer.pdf_selection_color != *color {
                    self.config.viewer.pdf_selection_color = *color;
                    self.persist();
                }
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
                    self.maybe_enqueue_pending_folder_thumbs();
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
            Message::ShowPlannedFeature => {
                self.active_popover = None;
                self.show_toast(ToastTone::Info, t!("msg.future_feature"), None);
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

    fn update_settings_notifications(&mut self, message: &Message) -> bool {
        match message {
            Message::SetNotifAppMode(mode) => {
                self.config.notifications.set_app_mode(*mode);
                self.config.show_notifications = self.config.notifications.any_enabled();
                if !self.config.notifications.in_app_enabled {
                    self.feedback.toast = None;
                }
                self.persist();
            }
            Message::ToggleNotifNativeBackground => {
                if !self.config.notifications.native_bg_locked() {
                    self.config.notifications.native_background_enabled =
                        !self.config.notifications.native_background_enabled;
                    self.config.show_notifications = self.config.notifications.any_enabled();
                    self.persist();
                }
            }
            Message::ToggleNotifOsContextMenu => {
                self.config.notifications.os_context_menu_enabled =
                    !self.config.notifications.os_context_menu_enabled;
                self.config.show_notifications = self.config.notifications.any_enabled();
                self.persist();
            }
            Message::ToggleNotifOsShowDelta => {
                self.config.notifications.os_context_menu_show_delta =
                    !self.config.notifications.os_context_menu_show_delta;
                self.persist();
            }
            Message::SetNotifPosition(pos) => {
                self.config.notifications.position = *pos;
                self.persist();
            }
            Message::SetNotifNativePosition(pos) => {
                self.config.notifications.native_position = *pos;
                self.persist();
            }
            Message::SetNotifSize(size) => {
                self.config.notifications.size = *size;
                self.persist();
            }
            Message::SetNotifCardPreset(preset) => {
                self.config.notifications.card_preset = *preset;
                self.persist();
            }
            Message::SetNotifTextWrap(wrap) => {
                self.config.notifications.text_wrap = *wrap;
                self.persist();
            }
            Message::SetNotifTextSize(text_size) => {
                self.config.notifications.text_size = *text_size;
                self.persist();
            }
            Message::SetNotifTextStyle(text_style) => {
                self.config.notifications.text_style = *text_style;
                self.persist();
            }
            Message::SetNotifDurationSecs(secs) => {
                self.config.notifications.duration_secs =
                    (*secs).clamp(MIN_TOAST_DURATION_SECS, MAX_TOAST_DURATION_SECS);
                self.settings_notif_duration = self.config.notifications.duration_secs.to_string();
                self.persist();
            }
            Message::SetNotifDurationInput(raw) => {
                let digits: String = raw.chars().filter(char::is_ascii_digit).take(2).collect();
                self.settings_notif_duration.clone_from(&digits);
                if let Ok(val) = digits.parse::<u8>()
                    && (MIN_TOAST_DURATION_SECS..=MAX_TOAST_DURATION_SECS).contains(&val)
                {
                    self.config.notifications.duration_secs = val;
                    self.persist();
                }
            }
            Message::ToggleNotifPauseOnHover => {
                self.config.notifications.pause_on_hover =
                    !self.config.notifications.pause_on_hover;
                self.persist();
            }
            Message::ToggleNotifCategory(category) => {
                self.config.notifications.categories.toggle(*category);
                self.persist();
            }
            Message::SetNotifPreviewCategory(category) => {
                self.settings_notif_preview_category = *category;
            }
            Message::TestInAppToast => {
                self.show_toast_preview(self.settings_notif_preview_category);
            }
            Message::TestNativeToast => {
                self.flush_config_before_native_toast();
                if let Err(err) = crate::notifications::dispatch_sample_native_toast(
                    self.settings_notif_preview_category,
                    &self.config.notifications,
                ) {
                    self.push_active_toast(
                        NotificationCategory::Alerts,
                        ToastSample {
                            tone: ToastTone::Warning,
                            icon: None,
                            title: err,
                            body: None,
                            delta: None,
                        },
                    );
                }
            }
            _ => return false,
        }
        true
    }

    fn update_settings_signatures(&mut self, message: &Message) -> bool {
        match message {
            Message::ToggleSigAutoSave => {
                self.config.signatures.auto_save_on_place =
                    !self.config.signatures.auto_save_on_place;
                self.persist();
            }
            Message::ToggleSigRememberPosition => {
                self.config.signatures.remember_last_position =
                    !self.config.signatures.remember_last_position;
                self.persist();
            }
            Message::SetSigDefaultWidthPercent(pct) => {
                let clamped = (*pct).clamp(10, 60);
                self.config.signatures.default_width_ratio = f32::from(clamped) / 100.0;
                self.persist();
            }
            Message::SetSigCopySuffix(raw) => {
                let cleaned: String = raw
                    .chars()
                    .filter(|ch| {
                        !matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
                            && !ch.is_control()
                    })
                    .take(32)
                    .collect();
                self.config.signatures.signed_copy_suffix =
                    (!cleaned.trim().is_empty()).then_some(cleaned);
                self.persist();
            }
            Message::ToggleSigFlattenCryptoStamp => {
                self.config.signatures.flatten_crypto_stamp =
                    !self.config.signatures.flatten_crypto_stamp;
                self.persist();
            }
            Message::OpenSignaturesFolder => {
                let dir = SignatureStore::default_dir();
                if let Err(err) = open_local_path(&dir) {
                    self.show_toast(ToastTone::Warning, err.to_string(), None);
                }
            }
            _ => return false,
        }
        true
    }

    pub(super) fn update_settings_message(&mut self, message: &Message) -> bool {
        if self.update_settings_general(message)
            || self.update_settings_zoom_and_nav(message)
            || self.update_settings_appearance_and_viewer(message)
            || self.update_settings_sidebar(message)
            || self.update_settings_resizer(message)
            || self.update_settings_signatures(message)
            || self.update_settings_notifications(message)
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
                self.settings_notif_duration = self.config.notifications.duration_secs.to_string();
                if *tab == SettingsTab::Viewer {
                    self.sync_pdf_reading_mode_after_reset();
                } else if *tab == SettingsTab::Sidebar {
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
                self.settings_notif_duration = self.config.notifications.duration_secs.to_string();
                self.settings_accent_picker_open = false;
                self.settings_reset_confirm = false;
                self.filmstrip_last_revealed = None;
                self.apply_filmstrip_auto_visibility(self.is_multipage_active());
                self.sync_pdf_reading_mode_after_reset();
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
}
