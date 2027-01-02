//! Full-window `Arke`-inspired settings overlay (`opaque`) with left navigation,
//! live search across all settings, modified counters, and per-page reset.

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{
    Column, Space, column, container, mouse_area, opaque, row, scrollable, stack, text, text_input,
};
use iced::{Background, Border, Color, Element, Length, Padding};
use kadrj_platform::{
    AppNotificationMode, KadrjConfig, NotificationCategory, always_on_top_supported,
    detect_display_backend, native_toast_position_supported,
};
use kadrj_ui::{
    ButtonTone, IconName, TooltipPosition, UiTheme, action_button, card, divider, hairline_h,
    hairline_v, icon, icon_button, modal_dialog, nav_item, setting_row_item, settings_group,
    ui_tooltip,
};
use rust_i18n::t;

use crate::app::{KadrjApp, Message};
use crate::settings_sections::{
    view_about_section, view_actions_section, view_appearance_section, view_compression_section,
    view_general_section, view_input_section, view_notifications_section, view_sidebar_section,
    view_signatures_section, view_viewer_section,
};

const SETTINGS_HEADER_HEIGHT: f32 = 44.0;
const SETTINGS_SIDEBAR_WIDTH: f32 = 220.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsTab {
    General,
    Appearance,
    Viewer,
    Sidebar,
    Actions,
    Compression,
    Signatures,
    Notifications,
    Input,
    About,
}

impl SettingsTab {
    pub const ALL: &'static [Self] = &[
        Self::General,
        Self::Appearance,
        Self::Viewer,
        Self::Sidebar,
        Self::Actions,
        Self::Compression,
        Self::Signatures,
        Self::Notifications,
        Self::Input,
        Self::About,
    ];

    #[must_use]
    pub const fn title_key(self) -> &'static str {
        match self {
            Self::General => "nav.general",
            Self::Appearance => "nav.appearance",
            Self::Viewer => "nav.viewer",
            Self::Sidebar => "nav.sidebar",
            Self::Actions => "nav.actions",
            Self::Compression => "nav.compression",
            Self::Signatures => "nav.signatures",
            Self::Notifications => "nav.notifications",
            Self::Input => "nav.input",
            Self::About => "nav.about",
        }
    }

    #[must_use]
    pub const fn icon_name(self) -> IconName {
        match self {
            Self::General => IconName::Sliders,
            Self::Appearance => IconName::Sun,
            Self::Viewer => IconName::Image,
            Self::Sidebar => IconName::SidebarLeft,
            Self::Actions => IconName::LayoutOrientation,
            Self::Compression => IconName::Compress,
            Self::Signatures => IconName::Check,
            Self::Notifications => IconName::Bell,
            Self::Input => IconName::Monitor,
            Self::About => IconName::Info,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct SearchEntry {
    pub tab: SettingsTab,
    pub title_key: &'static str,
    pub desc_key: Option<&'static str>,
    pub keywords: &'static str,
}

const SEARCH_INDEX: &[SearchEntry] = &[
    SearchEntry {
        tab: SettingsTab::General,
        title_key: "row.language",
        desc_key: Some("row.language_desc"),
        keywords: "language locale язык русский english auto",
    },
    SearchEntry {
        tab: SettingsTab::General,
        title_key: "settings.window_behavior",
        desc_key: Some("settings.window_behavior_desc"),
        keywords: "window geometry autofit maximized fixed size окно размер автоподгонка развёрнутым",
    },
    SearchEntry {
        tab: SettingsTab::General,
        title_key: "settings.reset_zoom_on_shrink",
        desc_key: Some("settings.reset_zoom_on_shrink_desc"),
        keywords: "window shrink unmaximize fit zoom reset уменьшение окна вписать масштаб сброс",
    },
    SearchEntry {
        tab: SettingsTab::General,
        title_key: "settings.single_instance",
        desc_key: Some("settings.single_instance_desc"),
        keywords: "single instance window одно окно",
    },
    #[cfg(not(windows))]
    SearchEntry {
        tab: SettingsTab::General,
        title_key: "settings.linux_decorations",
        desc_key: Some("settings.linux_decorations_desc"),
        keywords: "linux kde plasma frame decorations рамка",
    },
    SearchEntry {
        tab: SettingsTab::General,
        title_key: "settings.taskbar_progress",
        desc_key: Some("settings.taskbar_progress_desc"),
        keywords: "taskbar progress панель задач прогресс",
    },
    SearchEntry {
        tab: SettingsTab::General,
        title_key: "settings.follow_fm_sort",
        #[cfg(windows)]
        desc_key: Some("settings.follow_fm_sort_desc_win"),
        #[cfg(not(windows))]
        desc_key: Some("settings.follow_fm_sort_desc_linux"),
        keywords: "sort explorer dolphin сортировка проводник",
    },
    SearchEntry {
        tab: SettingsTab::General,
        title_key: "settings.sort_field",
        desc_key: Some("settings.sort_field_desc"),
        keywords: "sort natural date size extension сортировка",
    },
    SearchEntry {
        tab: SettingsTab::General,
        title_key: "settings.loop_folder",
        desc_key: Some("settings.loop_folder_desc"),
        keywords: "loop wrap folder кольцо цикл папка",
    },
    SearchEntry {
        tab: SettingsTab::General,
        title_key: "settings.group_boundary_nav",
        desc_key: Some("settings.boundary_nav_tiff_desc"),
        keywords: "boundary navigation pdf tiff images ask off перелистывание границы сквозное спрашивать",
    },
    SearchEntry {
        tab: SettingsTab::General,
        title_key: "settings.remember_file_state",
        desc_key: Some("settings.remember_file_state_desc"),
        keywords: "remember file state memory zoom page rotation clear память состояние файл масштаб страница",
    },
    SearchEntry {
        tab: SettingsTab::General,
        title_key: "settings.backup_original",
        desc_key: Some("settings.backup_original_desc"),
        keywords: "backup original trash save edit overwrite бэкап оригинал корзина сохранение правка",
    },
    SearchEntry {
        tab: SettingsTab::General,
        title_key: "settings.annotate_unsaved",
        desc_key: Some("settings.annotate_unsaved_desc"),
        keywords: "annotate draw highlight unsaved save ask discard рисование пометки маркер несохранённые смена файла",
    },
    SearchEntry {
        tab: SettingsTab::General,
        title_key: "settings.show_hints",
        desc_key: Some("settings.show_hints_desc"),
        keywords: "hints tips replace original toast ctrl z подсказки замена оригинал тост",
    },
    SearchEntry {
        tab: SettingsTab::General,
        title_key: "settings.slideshow_interval",
        desc_key: Some("settings.slideshow_interval_desc"),
        keywords: "slideshow interval timer слайд-шоу интервал",
    },
    SearchEntry {
        tab: SettingsTab::General,
        title_key: "settings.reset_all",
        desc_key: Some("settings.reset_all_desc"),
        keywords: "reset default сброс умолчанию",
    },
    SearchEntry {
        tab: SettingsTab::Appearance,
        title_key: "row.theme",
        desc_key: Some("row.dark_variant_desc"),
        keywords: "theme dark light gray graphite тема светлая тёмная графит",
    },
    SearchEntry {
        tab: SettingsTab::Appearance,
        title_key: "row.accent",
        desc_key: Some("row.accent_desc"),
        keywords: "accent color hex oklch hue акцент цвет edb814",
    },
    SearchEntry {
        tab: SettingsTab::Appearance,
        title_key: "row.tint",
        desc_key: Some("row.tint_desc"),
        keywords: "tint background оттенок фон",
    },
    SearchEntry {
        tab: SettingsTab::Appearance,
        title_key: "row.scale",
        desc_key: Some("row.scale_desc"),
        keywords: "scale dpi zoom ui масштаб интерфейс",
    },
    SearchEntry {
        tab: SettingsTab::Appearance,
        title_key: "settings.bottom_bar_style",
        desc_key: Some("settings.bottom_bar_style_desc"),
        keywords: "bottom bar docked capsule нижняя панель капсула",
    },
    SearchEntry {
        tab: SettingsTab::Appearance,
        title_key: "settings.panel_shadows",
        desc_key: Some("settings.panel_shadows_desc"),
        keywords: "shadow drop elevation capsule floating arrows тени панели кнопки",
    },
    SearchEntry {
        tab: SettingsTab::Actions,
        title_key: "settings.edit_panel_position",
        desc_key: Some("settings.edit_panel_position_desc"),
        keywords: "edit panel position crop horizon resize sidebar right bottom top панель редактирования положение справа снизу сверху",
    },
    SearchEntry {
        tab: SettingsTab::Actions,
        title_key: "settings.keep_edit_mode_on_switch",
        desc_key: Some("settings.keep_edit_mode_on_switch_desc"),
        keywords: "keep edit mode switch photo crop compress сохранять режим редактирования переключение фото",
    },
    SearchEntry {
        tab: SettingsTab::Actions,
        title_key: "settings.confirm_delete",
        desc_key: Some("settings.confirm_delete_desc"),
        keywords: "delete trash confirm dialog ask удалить корзина подтверждение спрашивать диалог",
    },
    SearchEntry {
        tab: SettingsTab::Actions,
        title_key: "settings.floating_bar",
        desc_key: Some("settings.floating_bar_desc"),
        keywords: "floating toolbar orientation settings autohide hide position drag reset плавающая панель автоскрытие ориентация настройки позиция",
    },
    SearchEntry {
        tab: SettingsTab::Appearance,
        title_key: "settings.backdrop",
        desc_key: Some("settings.backdrop_desc"),
        keywords: "backdrop checker transparency подложка шахматка прозрачность",
    },
    SearchEntry {
        tab: SettingsTab::Viewer,
        title_key: "settings.default_image_zoom",
        desc_key: Some("settings.default_image_zoom_desc"),
        keywords: "default zoom image fit stretch width 100 scale масштаб по умолчанию фото вписать ширина",
    },
    SearchEntry {
        tab: SettingsTab::Viewer,
        title_key: "settings.default_pdf_zoom",
        desc_key: Some("settings.default_pdf_zoom_desc"),
        keywords: "default zoom pdf fit width 100 масштаб по умолчанию документ страница",
    },
    SearchEntry {
        tab: SettingsTab::Viewer,
        title_key: "qat.title",
        desc_key: Some("settings.qat_desc"),
        keywords: "qat quick access toolbar top bar быстрые действия",
    },
    SearchEntry {
        tab: SettingsTab::Viewer,
        title_key: "settings.group_top_right",
        desc_key: Some("settings.top_theme_desc"),
        keywords: "pin theme accent top bar шапка закрепить тема цвет кнопки",
    },
    SearchEntry {
        tab: SettingsTab::Viewer,
        title_key: "settings.title_template",
        desc_key: Some("settings.title_template_desc"),
        keywords: "title template token header заголовок шаблон токены",
    },
    SearchEntry {
        tab: SettingsTab::Viewer,
        title_key: "settings.pdf_mode",
        desc_key: Some("settings.pdf_mode_desc"),
        keywords: "pdf single continuous spread cover switcher dropdown hover разворот обложка переключатель список",
    },
    SearchEntry {
        tab: SettingsTab::Viewer,
        title_key: "settings.pdf_highlight_page",
        desc_key: Some("settings.pdf_highlight_page_desc"),
        keywords: "pdf highlight current page border frame outline подсветка текущий лист страница рамка",
    },
    SearchEntry {
        tab: SettingsTab::Viewer,
        title_key: "settings.pdf_current_page_color",
        desc_key: Some("settings.pdf_current_page_color_desc"),
        keywords: "pdf current page border color pastel subtle рамка текущий лист цвет пастельный",
    },
    SearchEntry {
        tab: SettingsTab::Viewer,
        title_key: "settings.pdf_reading_mode",
        desc_key: Some("settings.pdf_reading_mode_desc"),
        keywords: "pdf reading mode paper sepia night dark invert режим чтения бумага сепия ночь",
    },
    SearchEntry {
        tab: SettingsTab::Viewer,
        title_key: "settings.pdf_text_select_mode",
        desc_key: Some("settings.pdf_text_select_mode_desc"),
        keywords: "pdf text select hover toggle copy ocr выделение текста наведение кнопка копировать",
    },
    SearchEntry {
        tab: SettingsTab::Viewer,
        title_key: "settings.pdf_selection_color",
        desc_key: Some("settings.pdf_selection_color_desc"),
        keywords: "pdf text selection color pastel highlight выделение текста цвет пастельный",
    },
    SearchEntry {
        tab: SettingsTab::Viewer,
        title_key: "settings.edge_nav_mode",
        desc_key: Some("settings.edge_nav_mode_desc"),
        keywords: "arrows edge overlay chevron triangle backdrop shadow стрелки края значки подложка тень",
    },
    SearchEntry {
        tab: SettingsTab::Sidebar,
        title_key: "settings.sidebar_single_open",
        desc_key: Some("settings.sidebar_single_open_desc"),
        keywords: "sidebar filmstrip panel боковая панель лента миниатюры сайдбар",
    },
    SearchEntry {
        tab: SettingsTab::Sidebar,
        title_key: "settings.sidebar_doc_auto",
        desc_key: Some("settings.sidebar_doc_auto_desc"),
        keywords: "sidebar pdf single page multipage tiff auto open боковая панель одностраничный документ автооткрытие",
    },
    SearchEntry {
        tab: SettingsTab::Sidebar,
        title_key: "settings.sidebar_auto_open_on_edit",
        desc_key: Some("settings.sidebar_auto_open_on_edit_desc"),
        keywords: "sidebar edit crop horizon compress auto open боковая панель редактирование автооткрытие",
    },
    SearchEntry {
        tab: SettingsTab::Sidebar,
        title_key: "settings.sidebar_width",
        desc_key: Some("settings.sidebar_width_desc"),
        keywords: "sidebar width thumbnail size labels ширина размер миниатюры подписи",
    },
    SearchEntry {
        tab: SettingsTab::Sidebar,
        title_key: "settings.sidebar_auto_scroll",
        desc_key: Some("settings.sidebar_auto_scroll_desc"),
        keywords: "sidebar scroll multipage properties автопрокрутка свойства",
    },
    SearchEntry {
        tab: SettingsTab::Actions,
        title_key: "settings.open_matrix",
        desc_key: Some("settings.open_matrix_desc"),
        keywords: "matrix right actions floating матрица действий",
    },
    SearchEntry {
        tab: SettingsTab::Compression,
        title_key: "settings.compress_format",
        desc_key: Some("settings.compress_format_desc"),
        keywords: "compress convert format jpg png webp avif сжатие конвертация формат",
    },
    SearchEntry {
        tab: SettingsTab::Compression,
        title_key: "settings.compress_target_size",
        desc_key: Some("settings.compress_target_size_desc"),
        keywords: "compress resize width height px no upscale сжатие размер ширина высота",
    },
    SearchEntry {
        tab: SettingsTab::Compression,
        title_key: "settings.compress_quality",
        desc_key: Some("settings.compress_quality_desc"),
        keywords: "compress quality replace delete original сжатие качество заменить оригинал",
    },
    SearchEntry {
        tab: SettingsTab::Compression,
        title_key: "settings.export_pdf_dpi",
        desc_key: Some("settings.export_pdf_dpi_desc"),
        keywords: "pdf img export dpi resolution разрешение экспорт pdf dpi",
    },
    SearchEntry {
        tab: SettingsTab::Compression,
        title_key: "settings.pdf_multipage_folder",
        desc_key: Some("settings.pdf_multipage_folder_desc"),
        keywords: "pdf tiff img images folder subfolder delete original pdf tiff фото папка подпапка удалять",
    },
    SearchEntry {
        tab: SettingsTab::Compression,
        title_key: "settings.compress_pdf_dpi",
        desc_key: Some("settings.compress_pdf_dpi_desc"),
        keywords: "pdf compress dpi quality replace tiff сжатие pdf качество заменить",
    },
    SearchEntry {
        tab: SettingsTab::Compression,
        title_key: "settings.enable_tiff_to_pdf",
        desc_key: Some("settings.enable_tiff_to_pdf_desc"),
        keywords: "tiff to pdf context menu export ос меню экспорт tiff pdf",
    },
    SearchEntry {
        tab: SettingsTab::Compression,
        title_key: "settings.images_to_pdf_enable",
        desc_key: Some("settings.images_to_pdf_enable_desc"),
        keywords: "images to pdf merge originals из фото в pdf сборка оригиналы",
    },
    SearchEntry {
        tab: SettingsTab::Compression,
        title_key: "settings.docs_to_pdf_planned",
        desc_key: Some("settings.docs_to_pdf_planned_desc"),
        keywords: "office documents docx odt xlsx ods pptx odp pdf офис документы",
    },
    SearchEntry {
        tab: SettingsTab::Signatures,
        title_key: "settings.sig_auto_save",
        desc_key: Some("settings.sig_auto_save_desc"),
        keywords: "signature stamp sign pdf auto save подпись факсимиле штамп автосохранение",
    },
    SearchEntry {
        tab: SettingsTab::Signatures,
        title_key: "settings.sig_remember_pos",
        desc_key: Some("settings.sig_remember_pos_desc"),
        keywords: "signature position size width stamp подпись позиция размер ширина штамп",
    },
    SearchEntry {
        tab: SettingsTab::Signatures,
        title_key: "settings.sig_copy_suffix",
        desc_key: Some("settings.sig_copy_suffix_desc"),
        keywords: "signature copy suffix filename signed подпись копия суффикс имя файла подписан",
    },
    SearchEntry {
        tab: SettingsTab::Signatures,
        title_key: "settings.sig_flatten_crypto",
        desc_key: Some("settings.sig_flatten_crypto_desc"),
        keywords: "signature pfx flatten layer stamp crypto подпись сертификат впечь слой штамп крипто",
    },
    SearchEntry {
        tab: SettingsTab::Signatures,
        title_key: "settings.sig_library_folder",
        desc_key: Some("settings.sig_library_folder_desc"),
        keywords: "signature library pfx folder explorer dolphin подпись библиотека сертификат папка",
    },
    SearchEntry {
        tab: SettingsTab::Notifications,
        title_key: "settings.notif_in_app",
        desc_key: Some("settings.notif_in_app_desc"),
        keywords: "notifications toast popup in-app system уведомления тосты всплывающие системные",
    },
    SearchEntry {
        tab: SettingsTab::Notifications,
        title_key: "settings.notif_native_bg",
        desc_key: Some("settings.notif_native_bg_desc"),
        keywords: "native system background dbus windows уведомления системные фон",
    },
    SearchEntry {
        tab: SettingsTab::Notifications,
        title_key: "settings.notif_position",
        desc_key: Some("settings.notif_position_desc"),
        keywords: "toast position corner in-app позиция угол приложение",
    },
    SearchEntry {
        tab: SettingsTab::Notifications,
        title_key: "settings.notif_native_position",
        #[cfg(windows)]
        desc_key: Some("settings.notif_native_position_desc_win"),
        #[cfg(not(windows))]
        desc_key: Some("settings.notif_native_position_desc_linux"),
        keywords: "native system toast position corner screen системный позиция угол экран",
    },
    SearchEntry {
        tab: SettingsTab::Notifications,
        title_key: "settings.notif_size",
        desc_key: Some("settings.notif_card_preset_desc"),
        keywords: "toast size preset compact minimal размер вид компактный минимальный",
    },
    SearchEntry {
        tab: SettingsTab::Notifications,
        title_key: "settings.notif_text_size",
        desc_key: Some("settings.notif_text_style_desc"),
        keywords: "toast text font wrap truncate текст шрифт перенос обрезка стиль",
    },
    SearchEntry {
        tab: SettingsTab::Notifications,
        title_key: "settings.notif_duration",
        desc_key: Some("settings.notif_duration_desc"),
        keywords: "toast duration seconds hover pause длительность секунды пауза наведение",
    },
    SearchEntry {
        tab: SettingsTab::Notifications,
        title_key: "settings.group_notif_categories",
        desc_key: Some("notif.cat_alerts_desc"),
        keywords: "categories clipboard editing compression deletion alerts log категории буфер сжатие удаление ошибки лог",
    },
    SearchEntry {
        tab: SettingsTab::Notifications,
        title_key: "settings.notif_os_menu",
        desc_key: Some("settings.notif_os_menu_desc"),
        keywords: "context menu explorer dolphin delta контекстное меню проводник дельта вес",
    },
    SearchEntry {
        tab: SettingsTab::Input,
        title_key: "settings.group_wheel_image",
        desc_key: None,
        keywords: "mouse wheel zoom scroll ctrl колесо мышь фото",
    },
    SearchEntry {
        tab: SettingsTab::Input,
        title_key: "settings.group_wheel_pdf",
        desc_key: None,
        keywords: "mouse wheel pdf scroll navigate колесо мышь страницы",
    },
    SearchEntry {
        tab: SettingsTab::Input,
        title_key: "settings.fs_click_nav",
        desc_key: Some("settings.fs_click_nav_desc"),
        keywords: "fullscreen click mouse flip pdf полный экран клик щелчок мышь листание",
    },
    SearchEntry {
        tab: SettingsTab::Input,
        title_key: "settings.keymap_preset",
        desc_key: Some("settings.keymap_preset_desc"),
        keywords: "keymap shortcuts hotkeys picview kadrj клавиши хоткеи",
    },
    SearchEntry {
        tab: SettingsTab::About,
        title_key: "nav.about",
        desc_key: Some("about.license"),
        keywords: "about version license agpl github gitverse config о программе лицензия",
    },
];

fn general_changed_count(cfg: &KadrjConfig, def: &KadrjConfig) -> usize {
    #[cfg(not(windows))]
    let linux_deco_changed =
        usize::from(cfg.viewer.linux_system_decorations != def.viewer.linux_system_decorations);
    #[cfg(windows)]
    let linux_deco_changed = 0;

    usize::from(cfg.language != def.language)
        + usize::from(cfg.viewer.window_behavior != def.viewer.window_behavior)
        + usize::from(cfg.viewer.fixed_window_width != def.viewer.fixed_window_width)
        + usize::from(cfg.viewer.fixed_window_height != def.viewer.fixed_window_height)
        + usize::from(
            cfg.viewer.reset_zoom_on_window_shrink != def.viewer.reset_zoom_on_window_shrink,
        )
        + usize::from(cfg.viewer.single_instance != def.viewer.single_instance)
        + linux_deco_changed
        + usize::from(cfg.viewer.taskbar_progress != def.viewer.taskbar_progress)
        + usize::from(cfg.viewer.follow_file_manager_sort != def.viewer.follow_file_manager_sort)
        + usize::from(cfg.viewer.fallback_sort_field != def.viewer.fallback_sort_field)
        + usize::from(cfg.viewer.fallback_sort_descending != def.viewer.fallback_sort_descending)
        + usize::from(cfg.viewer.loop_folder != def.viewer.loop_folder)
        + usize::from(cfg.viewer.nav_boundary_images != def.viewer.nav_boundary_images)
        + usize::from(cfg.viewer.nav_boundary_tiff != def.viewer.nav_boundary_tiff)
        + usize::from(cfg.viewer.nav_boundary_pdf != def.viewer.nav_boundary_pdf)
        + usize::from(cfg.viewer.remember_file_state != def.viewer.remember_file_state)
        + usize::from(cfg.viewer.backup_original_to_trash != def.viewer.backup_original_to_trash)
        + usize::from(cfg.viewer.annotate_unsaved_behavior != def.viewer.annotate_unsaved_behavior)
        + usize::from(cfg.show_hints != def.show_hints)
        + usize::from(cfg.viewer.slideshow_interval_secs != def.viewer.slideshow_interval_secs)
        + usize::from(cfg.viewer.slideshow_loop != def.viewer.slideshow_loop)
}

fn appearance_changed_count(cfg: &KadrjConfig, def: &KadrjConfig) -> usize {
    usize::from(cfg.theme != def.theme)
        + usize::from(cfg.dark_variant != def.dark_variant)
        + usize::from(cfg.accent_color != def.accent_color)
        + usize::from(cfg.background_tint != def.background_tint)
        + usize::from(cfg.ui_scale_percent != def.ui_scale_percent)
        + usize::from(cfg.ui_layout.bottom_bar_style != def.ui_layout.bottom_bar_style)
        + usize::from(cfg.ui_layout.panel_shadows != def.ui_layout.panel_shadows)
        + usize::from(cfg.viewer.backdrop != def.viewer.backdrop)
}

fn viewer_changed_count(cfg: &KadrjConfig, def: &KadrjConfig) -> usize {
    let pin_changed = usize::from(
        always_on_top_supported(detect_display_backend())
            && cfg.ui_layout.show_top_pin != def.ui_layout.show_top_pin,
    );
    usize::from(cfg.viewer.default_image_zoom != def.viewer.default_image_zoom)
        + usize::from(cfg.viewer.default_pdf_zoom != def.viewer.default_pdf_zoom)
        + usize::from(cfg.ui_layout.qat_actions != def.ui_layout.qat_actions)
        + pin_changed
        + usize::from(cfg.ui_layout.show_top_theme_toggle != def.ui_layout.show_top_theme_toggle)
        + usize::from(cfg.ui_layout.show_top_accent_cycle != def.ui_layout.show_top_accent_cycle)
        + usize::from(cfg.viewer.title_template != def.viewer.title_template)
        + usize::from(cfg.viewer.pdf_view_mode != def.viewer.pdf_view_mode)
        + usize::from(cfg.viewer.pdf_mode_switcher_style != def.viewer.pdf_mode_switcher_style)
        + usize::from(cfg.viewer.pdf_cover_separate != def.viewer.pdf_cover_separate)
        + usize::from(cfg.viewer.pdf_reading_mode != def.viewer.pdf_reading_mode)
        + usize::from(cfg.viewer.pdf_text_select_mode != def.viewer.pdf_text_select_mode)
        + usize::from(cfg.viewer.pdf_selection_color != def.viewer.pdf_selection_color)
        + usize::from(
            cfg.viewer.pdf_highlight_current_page != def.viewer.pdf_highlight_current_page,
        )
        + usize::from(cfg.viewer.pdf_current_page_color != def.viewer.pdf_current_page_color)
        + usize::from(cfg.viewer.edge_nav_mode != def.viewer.edge_nav_mode)
        + usize::from(cfg.viewer.edge_nav_backdrop != def.viewer.edge_nav_backdrop)
        + usize::from(cfg.viewer.edge_nav_shadow != def.viewer.edge_nav_shadow)
        + usize::from(cfg.viewer.edge_nav_icon_style != def.viewer.edge_nav_icon_style)
        + usize::from(cfg.viewer.edge_nav_size_px != def.viewer.edge_nav_size_px)
}

fn sidebar_changed_count(cfg: &KadrjConfig, def: &KadrjConfig) -> usize {
    usize::from(cfg.ui_layout.show_left_filmstrip != def.ui_layout.show_left_filmstrip)
        + usize::from(cfg.ui_layout.sidebar_doc_auto_open != def.ui_layout.sidebar_doc_auto_open)
        + usize::from(
            cfg.ui_layout.sidebar_auto_open_on_edit != def.ui_layout.sidebar_auto_open_on_edit,
        )
        + usize::from(cfg.ui_layout.sidebar_width_px != def.ui_layout.sidebar_width_px)
        + usize::from(cfg.ui_layout.sidebar_thumb_size != def.ui_layout.sidebar_thumb_size)
        + usize::from(cfg.ui_layout.sidebar_show_labels != def.ui_layout.sidebar_show_labels)
        + usize::from(cfg.ui_layout.sidebar_auto_scroll != def.ui_layout.sidebar_auto_scroll)
        + usize::from(cfg.ui_layout.sidebar_multipage_tab != def.ui_layout.sidebar_multipage_tab)
        + usize::from(cfg.ui_layout.show_properties_panel != def.ui_layout.show_properties_panel)
}

fn actions_changed_count(cfg: &KadrjConfig, def: &KadrjConfig) -> usize {
    usize::from(cfg.ui_layout.edit_panel_position != def.ui_layout.edit_panel_position)
        + usize::from(
            cfg.ui_layout.keep_edit_mode_on_file_switch
                != def.ui_layout.keep_edit_mode_on_file_switch,
        )
        + usize::from(cfg.viewer.confirm_delete_to_trash != def.viewer.confirm_delete_to_trash)
        + usize::from(
            cfg.ui_layout.floating_toolbar_enabled != def.ui_layout.floating_toolbar_enabled,
        )
        + usize::from(
            cfg.ui_layout.floating_toolbar_orientation
                != def.ui_layout.floating_toolbar_orientation,
        )
        + usize::from(cfg.ui_layout.floating_toolbar_rel != def.ui_layout.floating_toolbar_rel)
        + usize::from(
            cfg.ui_layout.floating_toolbar_show_orient
                != def.ui_layout.floating_toolbar_show_orient,
        )
        + usize::from(
            cfg.ui_layout.floating_toolbar_show_settings
                != def.ui_layout.floating_toolbar_show_settings,
        )
        + usize::from(
            cfg.ui_layout.floating_toolbar_autohide_secs
                != def.ui_layout.floating_toolbar_autohide_secs,
        )
        + usize::from(cfg.ui_layout.action_placements != def.ui_layout.action_placements)
        + usize::from(cfg.ui_layout.action_order != def.ui_layout.action_order)
}

fn compression_changed_count(cfg: &KadrjConfig, def: &KadrjConfig) -> usize {
    usize::from(cfg.resizer.format != def.resizer.format)
        + usize::from(cfg.resizer.target_width != def.resizer.target_width)
        + usize::from(cfg.resizer.resize_mode != def.resizer.resize_mode)
        + usize::from(cfg.resizer.no_upscale != def.resizer.no_upscale)
        + usize::from(cfg.resizer.quality != def.resizer.quality)
        + usize::from(cfg.resizer.delete_originals != def.resizer.delete_originals)
        + usize::from(cfg.resizer.pdf_compress_dpi != def.resizer.pdf_compress_dpi)
        + usize::from(cfg.resizer.pdf_export_dpi != def.resizer.pdf_export_dpi)
        + usize::from(cfg.resizer.pdf_compress_quality != def.resizer.pdf_compress_quality)
        + usize::from(cfg.resizer.pdf_compress_replace != def.resizer.pdf_compress_replace)
        + usize::from(cfg.resizer.pdf_multipage_folder != def.resizer.pdf_multipage_folder)
        + usize::from(cfg.resizer.delete_pdf_originals != def.resizer.delete_pdf_originals)
        + usize::from(cfg.resizer.enable_images_to_pdf != def.resizer.enable_images_to_pdf)
        + usize::from(
            cfg.resizer.images_to_pdf_use_originals != def.resizer.images_to_pdf_use_originals,
        )
        + usize::from(cfg.resizer.enable_tiff_to_pdf != def.resizer.enable_tiff_to_pdf)
}

fn signatures_changed_count(cfg: &KadrjConfig, def: &KadrjConfig) -> usize {
    let cur = &cfg.signatures;
    let base = &def.signatures;
    let width_changed = (cur.default_width_ratio * 100.0).round() as u8
        != (base.default_width_ratio * 100.0).round() as u8;
    usize::from(cur.auto_save_on_place != base.auto_save_on_place)
        + usize::from(cur.remember_last_position != base.remember_last_position)
        + usize::from(width_changed)
        + usize::from(cur.signed_copy_suffix != base.signed_copy_suffix)
        + usize::from(cur.flatten_crypto_stamp != base.flatten_crypto_stamp)
}

fn notifications_changed_count(cfg: &KadrjConfig, def: &KadrjConfig) -> usize {
    let cur = &cfg.notifications;
    let base = &def.notifications;
    let cat_changes = NotificationCategory::ALL
        .iter()
        .filter(|&&cat| cur.is_category_enabled(cat) != base.is_category_enabled(cat))
        .count();
    let native_bg_changed = usize::from(
        !cur.native_bg_locked() && cur.native_background_enabled != base.native_background_enabled,
    );
    let in_app_pos_changed =
        usize::from(cur.app_mode == AppNotificationMode::InApp && cur.position != base.position);
    let native_pos_changed = usize::from(
        native_toast_position_supported() && cur.native_position != base.native_position,
    );
    usize::from(cur.app_mode != base.app_mode)
        + native_bg_changed
        + usize::from(cur.os_context_menu_enabled != base.os_context_menu_enabled)
        + usize::from(cur.os_context_menu_show_delta != base.os_context_menu_show_delta)
        + in_app_pos_changed
        + native_pos_changed
        + usize::from(cur.size != base.size)
        + usize::from(cur.card_preset != base.card_preset)
        + usize::from(cur.text_wrap != base.text_wrap)
        + usize::from(cur.text_size != base.text_size)
        + usize::from(cur.text_style != base.text_style)
        + usize::from(cur.duration_secs != base.duration_secs)
        + usize::from(cur.pause_on_hover != base.pause_on_hover)
        + cat_changes
}

fn input_changed_count(cfg: &KadrjConfig, def: &KadrjConfig) -> usize {
    usize::from(cfg.viewer.wheel_image != def.viewer.wheel_image)
        + usize::from(cfg.viewer.ctrl_wheel_image != def.viewer.ctrl_wheel_image)
        + usize::from(cfg.viewer.wheel_pdf != def.viewer.wheel_pdf)
        + usize::from(cfg.viewer.ctrl_wheel_pdf != def.viewer.ctrl_wheel_pdf)
        + usize::from(cfg.viewer.fullscreen_click_nav != def.viewer.fullscreen_click_nav)
        + usize::from(cfg.keymap != def.keymap)
}

#[must_use]
pub fn changed_count_for_tab(cfg: &KadrjConfig, tab: SettingsTab) -> usize {
    let def = KadrjConfig::default();
    match tab {
        SettingsTab::General => general_changed_count(cfg, &def),
        SettingsTab::Appearance => appearance_changed_count(cfg, &def),
        SettingsTab::Viewer => viewer_changed_count(cfg, &def),
        SettingsTab::Sidebar => sidebar_changed_count(cfg, &def),
        SettingsTab::Actions => actions_changed_count(cfg, &def),
        SettingsTab::Compression => compression_changed_count(cfg, &def),
        SettingsTab::Signatures => signatures_changed_count(cfg, &def),
        SettingsTab::Notifications => notifications_changed_count(cfg, &def),
        SettingsTab::Input => input_changed_count(cfg, &def),
        SettingsTab::About => 0,
    }
}

#[must_use]
pub fn total_changed_count(cfg: &KadrjConfig) -> usize {
    changed_count_for_tab(cfg, SettingsTab::General)
        + changed_count_for_tab(cfg, SettingsTab::Appearance)
        + changed_count_for_tab(cfg, SettingsTab::Viewer)
        + changed_count_for_tab(cfg, SettingsTab::Sidebar)
        + changed_count_for_tab(cfg, SettingsTab::Actions)
        + changed_count_for_tab(cfg, SettingsTab::Compression)
        + changed_count_for_tab(cfg, SettingsTab::Signatures)
        + changed_count_for_tab(cfg, SettingsTab::Notifications)
        + changed_count_for_tab(cfg, SettingsTab::Input)
}

fn reset_general_tab(cfg: &mut KadrjConfig, def: &KadrjConfig) {
    cfg.language = def.language;
    cfg.viewer.auto_fit_window = def.viewer.auto_fit_window;
    cfg.viewer.window_behavior = def.viewer.window_behavior;
    cfg.viewer.fixed_window_width = def.viewer.fixed_window_width;
    cfg.viewer.fixed_window_height = def.viewer.fixed_window_height;
    cfg.viewer.reset_zoom_on_window_shrink = def.viewer.reset_zoom_on_window_shrink;
    cfg.viewer.remember_file_state = def.viewer.remember_file_state;
    cfg.viewer.backup_original_to_trash = def.viewer.backup_original_to_trash;
    cfg.viewer.annotate_unsaved_behavior = def.viewer.annotate_unsaved_behavior;
    cfg.show_hints = def.show_hints;
    cfg.viewer.nav_boundary_images = def.viewer.nav_boundary_images;
    cfg.viewer.nav_boundary_tiff = def.viewer.nav_boundary_tiff;
    cfg.viewer.nav_boundary_pdf = def.viewer.nav_boundary_pdf;
    cfg.viewer.single_instance = def.viewer.single_instance;
    cfg.viewer.linux_system_decorations = def.viewer.linux_system_decorations;
    cfg.viewer.taskbar_progress = def.viewer.taskbar_progress;
    cfg.viewer.follow_file_manager_sort = def.viewer.follow_file_manager_sort;
    cfg.viewer.fallback_sort_field = def.viewer.fallback_sort_field;
    cfg.viewer.fallback_sort_descending = def.viewer.fallback_sort_descending;
    cfg.viewer.loop_folder = def.viewer.loop_folder;
    cfg.viewer.slideshow_interval_secs = def.viewer.slideshow_interval_secs;
    cfg.viewer.slideshow_loop = def.viewer.slideshow_loop;
}

pub fn reset_tab_defaults(cfg: &mut KadrjConfig, tab: SettingsTab) {
    let def = KadrjConfig::default();
    match tab {
        SettingsTab::General => reset_general_tab(cfg, &def),
        SettingsTab::Appearance => {
            cfg.theme = def.theme;
            cfg.dark_variant = def.dark_variant;
            cfg.accent_color = def.accent_color;
            cfg.background_tint = def.background_tint;
            cfg.ui_scale_percent = def.ui_scale_percent;
            cfg.ui_layout.bottom_bar_style = def.ui_layout.bottom_bar_style;
            cfg.ui_layout.panel_shadows = def.ui_layout.panel_shadows;
            cfg.viewer.backdrop = def.viewer.backdrop;
        }
        SettingsTab::Viewer => {
            cfg.viewer.default_image_zoom = def.viewer.default_image_zoom;
            cfg.viewer.default_pdf_zoom = def.viewer.default_pdf_zoom;
            cfg.ui_layout.qat_actions = def.ui_layout.qat_actions;
            cfg.ui_layout.show_top_pin = def.ui_layout.show_top_pin;
            cfg.ui_layout.show_top_theme_toggle = def.ui_layout.show_top_theme_toggle;
            cfg.ui_layout.show_top_accent_cycle = def.ui_layout.show_top_accent_cycle;
            cfg.viewer.title_template = def.viewer.title_template;
            cfg.viewer.pdf_view_mode = def.viewer.pdf_view_mode;
            cfg.viewer.pdf_mode_switcher_style = def.viewer.pdf_mode_switcher_style;
            cfg.viewer.pdf_cover_separate = def.viewer.pdf_cover_separate;
            cfg.viewer.pdf_highlight_current_page = def.viewer.pdf_highlight_current_page;
            cfg.viewer.pdf_current_page_color = def.viewer.pdf_current_page_color;
            cfg.viewer.pdf_reading_mode = def.viewer.pdf_reading_mode;
            cfg.viewer.pdf_text_select_mode = def.viewer.pdf_text_select_mode;
            cfg.viewer.pdf_selection_color = def.viewer.pdf_selection_color;
            cfg.viewer.edge_nav_mode = def.viewer.edge_nav_mode;
            cfg.viewer.edge_nav_backdrop = def.viewer.edge_nav_backdrop;
            cfg.viewer.edge_nav_shadow = def.viewer.edge_nav_shadow;
            cfg.viewer.edge_nav_icon_style = def.viewer.edge_nav_icon_style;
            cfg.viewer.edge_nav_size_px = def.viewer.edge_nav_size_px;
        }
        SettingsTab::Sidebar => {
            cfg.ui_layout.show_left_filmstrip = def.ui_layout.show_left_filmstrip;
            cfg.ui_layout.auto_open_multipage_sidebar = def.ui_layout.auto_open_multipage_sidebar;
            cfg.ui_layout.sidebar_doc_auto_open = def.ui_layout.sidebar_doc_auto_open;
            cfg.ui_layout.sidebar_auto_open_on_edit = def.ui_layout.sidebar_auto_open_on_edit;
            cfg.ui_layout.sidebar_width_px = def.ui_layout.sidebar_width_px;
            cfg.ui_layout.sidebar_thumb_size = def.ui_layout.sidebar_thumb_size;
            cfg.ui_layout.sidebar_show_labels = def.ui_layout.sidebar_show_labels;
            cfg.ui_layout.sidebar_auto_scroll = def.ui_layout.sidebar_auto_scroll;
            cfg.ui_layout.sidebar_multipage_tab = def.ui_layout.sidebar_multipage_tab;
            cfg.ui_layout.show_properties_panel = def.ui_layout.show_properties_panel;
        }
        SettingsTab::Actions => {
            cfg.ui_layout.edit_panel_position = def.ui_layout.edit_panel_position;
            cfg.ui_layout.keep_edit_mode_on_file_switch =
                def.ui_layout.keep_edit_mode_on_file_switch;
            cfg.viewer.confirm_delete_to_trash = def.viewer.confirm_delete_to_trash;
            cfg.ui_layout.floating_toolbar_enabled = def.ui_layout.floating_toolbar_enabled;
            cfg.ui_layout.floating_toolbar_orientation = def.ui_layout.floating_toolbar_orientation;
            cfg.ui_layout.floating_toolbar_position = def.ui_layout.floating_toolbar_position;
            cfg.ui_layout.floating_toolbar_rel = def.ui_layout.floating_toolbar_rel;
            cfg.ui_layout.floating_toolbar_show_orient = def.ui_layout.floating_toolbar_show_orient;
            cfg.ui_layout.floating_toolbar_show_settings =
                def.ui_layout.floating_toolbar_show_settings;
            cfg.ui_layout.floating_toolbar_autohide_secs =
                def.ui_layout.floating_toolbar_autohide_secs;
            cfg.ui_layout.action_placements = def.ui_layout.action_placements;
            cfg.ui_layout.action_order = def.ui_layout.action_order;
        }
        SettingsTab::Compression => {
            cfg.resizer.format = def.resizer.format;
            cfg.resizer.target_width = def.resizer.target_width;
            cfg.resizer.resize_mode = def.resizer.resize_mode;
            cfg.resizer.no_upscale = def.resizer.no_upscale;
            cfg.resizer.quality = def.resizer.quality;
            cfg.resizer.delete_originals = def.resizer.delete_originals;
            cfg.resizer.pdf_compress_dpi = def.resizer.pdf_compress_dpi;
            cfg.resizer.pdf_export_dpi = def.resizer.pdf_export_dpi;
            cfg.resizer.pdf_compress_quality = def.resizer.pdf_compress_quality;
            cfg.resizer.pdf_compress_replace = def.resizer.pdf_compress_replace;
            cfg.resizer.pdf_multipage_folder = def.resizer.pdf_multipage_folder;
            cfg.resizer.delete_pdf_originals = def.resizer.delete_pdf_originals;
            cfg.resizer.enable_images_to_pdf = def.resizer.enable_images_to_pdf;
            cfg.resizer.images_to_pdf_use_originals = def.resizer.images_to_pdf_use_originals;
            cfg.resizer.enable_tiff_to_pdf = def.resizer.enable_tiff_to_pdf;
        }
        SettingsTab::Signatures => {
            cfg.signatures.auto_save_on_place = def.signatures.auto_save_on_place;
            cfg.signatures.remember_last_position = def.signatures.remember_last_position;
            cfg.signatures.default_width_ratio = def.signatures.default_width_ratio;
            cfg.signatures.signed_copy_suffix = def.signatures.signed_copy_suffix;
            cfg.signatures.flatten_crypto_stamp = def.signatures.flatten_crypto_stamp;
        }
        SettingsTab::Notifications => {
            cfg.notifications = def.notifications;
            cfg.show_notifications = cfg.notifications.any_enabled();
        }
        SettingsTab::Input => {
            cfg.viewer.wheel_image = def.viewer.wheel_image;
            cfg.viewer.ctrl_wheel_image = def.viewer.ctrl_wheel_image;
            cfg.viewer.wheel_pdf = def.viewer.wheel_pdf;
            cfg.viewer.ctrl_wheel_pdf = def.viewer.ctrl_wheel_pdf;
            cfg.viewer.fullscreen_click_nav = def.viewer.fullscreen_click_nav;
            cfg.keymap = def.keymap;
        }
        SettingsTab::About => {}
    }
}

#[must_use]
pub(crate) fn filter_search_entries(query: &str) -> Vec<&'static SearchEntry> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    let terms: Vec<&str> = needle.split_whitespace().collect();
    SEARCH_INDEX
        .iter()
        .filter(|entry| {
            let title = t!(entry.title_key).to_lowercase();
            let desc = entry
                .desc_key
                .map_or_else(String::new, |key| t!(key).to_lowercase());
            let section = t!(entry.tab.title_key()).to_lowercase();
            terms.iter().all(|term| {
                title.contains(term)
                    || desc.contains(term)
                    || section.contains(term)
                    || entry.keywords.contains(term)
            })
        })
        .collect()
}

fn view_settings_header<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let header_bg = ui.palette.sidebar_bg.to_iced();
    let search_bg = ui.palette.surface_sunken.to_iced();
    let search_border = ui.palette.border.to_iced();
    let text_primary = ui.palette.text_primary.to_iced();
    let text_muted = ui.palette.text_muted.to_iced();
    let accent_sel = ui.palette.accent.to_iced_alpha(0.35);
    let search_radius = ui.tokens.radius.md;
    let border_w = ui.tokens.control.border_width;

    let left = row![
        icon(IconName::Settings, ui.tokens.control.icon_md, text_primary),
        text(t!("settings.title").into_owned())
            .size(ui.tokens.text.body)
            .font(ui.tokens.fonts.semibold)
            .color(text_primary),
    ]
    .spacing(ui.tokens.spacing.sm)
    .align_y(Vertical::Center);

    let placeholder = t!("settings.search_placeholder").into_owned();
    let input = text_input(&placeholder, &app.settings_search)
        .on_input(Message::SettingsSearchChanged)
        .size(ui.tokens.text.body)
        .font(ui.tokens.fonts.regular)
        .width(Length::Fill)
        .padding(Padding::from([4.0, 2.0]))
        .style(move |theme, status| {
            let mut style = text_input::default(theme, status);
            style.background = Background::Color(Color::TRANSPARENT);
            style.border = Border::default();
            style.value = text_primary;
            style.placeholder = text_muted;
            style.selection = accent_sel;
            style
        });

    let mut search_row = row![
        icon(IconName::Search, ui.tokens.control.icon_sm, text_muted),
        input,
    ]
    .spacing(ui.tokens.spacing.sm)
    .align_y(Vertical::Center);

    if !app.settings_search.is_empty() {
        let clear_btn = icon_button(
            ui,
            IconName::Close,
            ButtonTone::Ghost,
            Some(Message::SettingsSearchChanged(String::new())),
        );
        search_row = search_row.push(ui_tooltip(
            ui,
            clear_btn,
            t!("settings.search_clear"),
            TooltipPosition::Bottom,
        ));
    }

    let search_box = container(search_row)
        .width(Length::Fixed(ui.tokens.scaled(320.0)))
        .height(Length::Fixed(ui.tokens.control.height_md))
        .padding(Padding::from([0.0, ui.tokens.spacing.sm]))
        .align_y(Vertical::Center)
        .style(move |_| container::Style {
            background: Some(Background::Color(search_bg)),
            border: Border {
                color: search_border,
                width: border_w,
                radius: search_radius.into(),
            },
            ..container::Style::default()
        });

    let header_row = row![
        container(left)
            .width(Length::FillPortion(1))
            .align_x(Horizontal::Left)
            .align_y(Vertical::Center),
        search_box,
        container(ui_tooltip(
            ui,
            icon_button(
                ui,
                IconName::Close,
                ButtonTone::Ghost,
                Some(Message::CloseSettings),
            ),
            t!("btn.close"),
            TooltipPosition::Bottom,
        ))
        .width(Length::FillPortion(1))
        .align_x(Horizontal::Right)
        .align_y(Vertical::Center),
    ]
    .width(Length::Fill)
    .height(Length::Fixed(ui.tokens.scaled(SETTINGS_HEADER_HEIGHT)))
    .padding(Padding::from([0.0, ui.tokens.spacing.md]))
    .align_y(Vertical::Center);

    let drag_backdrop = mouse_area(Space::new().width(Length::Fill).height(Length::Fill))
        .on_press(Message::WindowDrag)
        .on_double_click(Message::WindowToggleMaximize);

    let bar = container(stack![drag_backdrop, header_row])
        .width(Length::Fill)
        .height(Length::Fixed(ui.tokens.scaled(SETTINGS_HEADER_HEIGHT)))
        .style(move |_| container::Style {
            background: Some(Background::Color(header_bg)),
            ..container::Style::default()
        });

    column![bar, hairline_h(ui)].width(Length::Fill).into()
}

fn view_settings_sidebar<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let sidebar_bg = ui.palette.sidebar_bg.to_iced();
    let searching = !app.settings_search.trim().is_empty();

    let mut nav = Column::new()
        .spacing(ui.tokens.spacing.xs)
        .padding(Padding::from([ui.tokens.spacing.md, ui.tokens.spacing.sm]));

    for &tab in &[
        SettingsTab::General,
        SettingsTab::Appearance,
        SettingsTab::Viewer,
        SettingsTab::Sidebar,
        SettingsTab::Actions,
        SettingsTab::Compression,
        SettingsTab::Signatures,
        SettingsTab::Notifications,
        SettingsTab::Input,
    ] {
        nav = nav.push(nav_item(
            ui,
            tab.icon_name(),
            t!(tab.title_key()),
            !searching && app.settings_tab == tab,
            Message::SelectSettingsTab(tab),
        ));
    }

    nav = nav
        .push(Space::new().height(Length::Fixed(ui.tokens.spacing.xs)))
        .push(divider(ui))
        .push(Space::new().height(Length::Fixed(ui.tokens.spacing.xs)))
        .push(nav_item(
            ui,
            SettingsTab::About.icon_name(),
            t!(SettingsTab::About.title_key()),
            !searching && app.settings_tab == SettingsTab::About,
            Message::SelectSettingsTab(SettingsTab::About),
        ));

    let panel = container(nav)
        .width(Length::Fixed(ui.tokens.scaled(SETTINGS_SIDEBAR_WIDTH)))
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(sidebar_bg)),
            ..container::Style::default()
        });

    row![panel, hairline_v(ui)].height(Length::Fill).into()
}

pub(crate) fn view_page_header<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let tab = app.settings_tab;
    let changed = changed_count_for_tab(&app.config, tab);

    let mut header_row = row![
        text(t!(tab.title_key()).into_owned())
            .size(ui.tokens.text.display)
            .font(ui.tokens.fonts.semibold)
            .color(ui.palette.text_primary.to_iced()),
        Space::new().width(Length::Fill),
    ]
    .align_y(Vertical::Center);

    if changed > 0 && tab != SettingsTab::About {
        let label = format!(
            "{} ({}: {changed})",
            t!("settings.reset_page"),
            t!("settings.modified_count"),
        );
        header_row = header_row.push(action_button(
            ui,
            label,
            Some(IconName::Refresh),
            ButtonTone::Ghost,
            Some(Message::ResetSettingsTab(tab)),
        ));
    }

    header_row.into()
}

fn view_search_results<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let matches = filter_search_entries(&app.settings_search);
    let header = row![
        text(format!(
            "{} ({})",
            t!("settings.search_results"),
            matches.len()
        ))
        .size(ui.tokens.text.title)
        .font(ui.tokens.fonts.semibold)
        .color(ui.palette.text_primary.to_iced()),
        Space::new().width(Length::Fill),
        action_button(
            ui,
            t!("settings.search_clear"),
            Some(IconName::Close),
            ButtonTone::Ghost,
            Some(Message::SettingsSearchChanged(String::new())),
        ),
    ]
    .align_y(Vertical::Center);

    let mut content = Column::new().spacing(ui.tokens.spacing.lg).push(header);

    if matches.is_empty() {
        content = content.push(card(
            ui,
            container(
                text(t!("settings.search_empty").into_owned())
                    .size(ui.tokens.text.body)
                    .color(ui.palette.text_muted.to_iced()),
            )
            .padding(Padding::from([ui.tokens.spacing.lg, 0.0]))
            .width(Length::Fill)
            .align_x(Horizontal::Center),
        ));
        return content.into();
    }

    for &tab in SettingsTab::ALL {
        let rows: Vec<Element<'a, Message>> = matches
            .iter()
            .filter(|entry| entry.tab == tab)
            .map(|entry| {
                let desc = entry.desc_key.map(|key| t!(key).into_owned());
                setting_row_item(
                    ui,
                    Some(tab.icon_name()),
                    t!(entry.title_key),
                    desc,
                    false,
                    action_button(
                        ui,
                        t!("settings.go_to_section"),
                        Some(IconName::ChevronRight),
                        ButtonTone::Secondary,
                        Some(Message::SelectSettingsTab(tab)),
                    ),
                )
            })
            .collect();
        if !rows.is_empty() {
            content = content.push(settings_group(
                ui,
                Some(t!(tab.title_key()).into_owned()),
                rows,
            ));
        }
    }

    content.into()
}

#[must_use]
pub fn view_reset_all_confirm_dialog<'a>(ui: &UiTheme) -> Element<'a, Message> {
    let body = text(t!("settings.reset_confirm_body").into_owned())
        .size(ui.tokens.text.body)
        .color(ui.palette.text_secondary.to_iced());
    let footer = row![
        action_button(
            ui,
            t!("btn.close"),
            None,
            ButtonTone::Secondary,
            Some(Message::CancelResetAllConfirm),
        ),
        action_button(
            ui,
            t!("settings.reset_confirm_yes"),
            Some(IconName::Refresh),
            ButtonTone::Danger,
            Some(Message::ConfirmResetAllSettings),
        ),
    ]
    .spacing(ui.tokens.spacing.sm);

    modal_dialog(
        ui,
        t!("settings.reset_confirm_title"),
        body,
        footer,
        Some((
            Message::CancelResetAllConfirm,
            t!("edit.unsaved_cancel").into_owned(),
        )),
    )
}

#[must_use]
pub fn view_settings_overlay<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let canvas_bg = ui.palette.canvas.to_iced();
    let inner: Element<'a, Message> = if app.settings_search.trim().is_empty() {
        match app.settings_tab {
            SettingsTab::General => view_general_section(app, ui),
            SettingsTab::Appearance => view_appearance_section(app, ui),
            SettingsTab::Viewer => view_viewer_section(app, ui),
            SettingsTab::Sidebar => view_sidebar_section(app, ui),
            SettingsTab::Actions => view_actions_section(app, ui),
            SettingsTab::Compression => view_compression_section(app, ui),
            SettingsTab::Signatures => view_signatures_section(app, ui),
            SettingsTab::Notifications => view_notifications_section(app, ui),
            SettingsTab::Input => view_input_section(app, ui),
            SettingsTab::About => view_about_section(app, ui),
        }
    } else {
        view_search_results(app, ui)
    };

    let centered_body = container(
        container(inner)
            .max_width(ui.tokens.control.content_max_width)
            .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding(Padding::from([ui.tokens.spacing.xl, ui.tokens.spacing.xxl]))
    .align_x(Horizontal::Center);

    let main_area = container(
        scrollable(centered_body)
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(move |_| container::Style {
        background: Some(Background::Color(canvas_bg)),
        ..container::Style::default()
    });

    let root = column![
        view_settings_header(app, ui),
        row![view_settings_sidebar(app, ui), main_area]
            .width(Length::Fill)
            .height(Length::Fill),
    ]
    .width(Length::Fill)
    .height(Length::Fill);

    opaque(root)
}

#[cfg(test)]
mod tests {
    use kadrj_platform::{
        AppNotificationMode, KadrjConfig, LanguageMode, PdfReadingMode, ThemePreference,
        ToastPosition,
    };

    use crate::app::apply_locale;

    use super::{SettingsTab, changed_count_for_tab, filter_search_entries, reset_tab_defaults};

    #[test]
    fn changed_count_tracks_modifications_and_resets_only_target_tab() {
        let mut cfg = KadrjConfig::default();
        assert_eq!(changed_count_for_tab(&cfg, SettingsTab::General), 0);
        assert_eq!(changed_count_for_tab(&cfg, SettingsTab::Appearance), 0);

        cfg.language = LanguageMode::En;
        cfg.viewer.loop_folder = true;
        cfg.theme = ThemePreference::Light;
        cfg.viewer.pdf_reading_mode = PdfReadingMode::Night;
        cfg.resizer.quality = 80;
        cfg.resizer.pdf_compress_dpi = 200;
        cfg.resizer.pdf_export_dpi = 300;
        cfg.resizer.images_to_pdf_use_originals = true;
        cfg.resizer.enable_tiff_to_pdf = false;
        cfg.resizer.pdf_multipage_folder = false;
        cfg.resizer.delete_pdf_originals = true;
        cfg.notifications.duration_secs = 8;
        cfg.notifications.categories.clipboard = false;
        cfg.signatures.auto_save_on_place = false;
        cfg.signatures.default_width_ratio = 0.40;
        cfg.signatures.flatten_crypto_stamp = true;

        assert_eq!(changed_count_for_tab(&cfg, SettingsTab::General), 2);
        assert_eq!(changed_count_for_tab(&cfg, SettingsTab::Appearance), 1);
        assert_eq!(changed_count_for_tab(&cfg, SettingsTab::Viewer), 1);
        assert_eq!(changed_count_for_tab(&cfg, SettingsTab::Compression), 7);
        assert_eq!(changed_count_for_tab(&cfg, SettingsTab::Signatures), 3);
        assert_eq!(changed_count_for_tab(&cfg, SettingsTab::Notifications), 2);

        reset_tab_defaults(&mut cfg, SettingsTab::Viewer);
        assert_eq!(changed_count_for_tab(&cfg, SettingsTab::Viewer), 0);
        reset_tab_defaults(&mut cfg, SettingsTab::Compression);
        assert_eq!(changed_count_for_tab(&cfg, SettingsTab::Compression), 0);
        reset_tab_defaults(&mut cfg, SettingsTab::Signatures);
        assert_eq!(changed_count_for_tab(&cfg, SettingsTab::Signatures), 0);
        reset_tab_defaults(&mut cfg, SettingsTab::Notifications);
        assert_eq!(changed_count_for_tab(&cfg, SettingsTab::Notifications), 0);
        cfg.notifications.set_app_mode(AppNotificationMode::Os);
        cfg.notifications.position = ToastPosition::TopLeft;
        assert_eq!(changed_count_for_tab(&cfg, SettingsTab::Notifications), 1);
        reset_tab_defaults(&mut cfg, SettingsTab::Notifications);
        reset_tab_defaults(&mut cfg, SettingsTab::General);
        assert_eq!(changed_count_for_tab(&cfg, SettingsTab::General), 0);
        assert_eq!(changed_count_for_tab(&cfg, SettingsTab::Appearance), 1);
    }

    #[test]
    fn search_filter_finds_ru_and_en_settings() {
        apply_locale(LanguageMode::Ru);
        let accent_hits = filter_search_entries("акцент");
        assert!(accent_hits.iter().any(|e| e.tab == SettingsTab::Appearance));
        let notif_hits = filter_search_entries("уведомления");
        assert!(
            notif_hits
                .iter()
                .any(|e| e.tab == SettingsTab::Notifications)
        );
        let sepia_hits = filter_search_entries("сепия");
        assert!(sepia_hits.iter().any(|e| e.tab == SettingsTab::Viewer));
        let sig_hits_ru = filter_search_entries("подпись");
        assert!(sig_hits_ru.iter().any(|e| e.tab == SettingsTab::Signatures));

        apply_locale(LanguageMode::En);
        let pdf_hits = filter_search_entries("pdf");
        assert!(pdf_hits.iter().any(|e| e.tab == SettingsTab::Viewer));
        let folder_hits = filter_search_entries("subfolder");
        assert!(
            folder_hits
                .iter()
                .any(|e| e.tab == SettingsTab::Compression)
        );
        let toast_hits = filter_search_entries("toast");
        assert!(
            toast_hits
                .iter()
                .any(|e| e.tab == SettingsTab::Notifications)
        );
        let sig_hits_en = filter_search_entries("signature");
        assert!(sig_hits_en.iter().any(|e| e.tab == SettingsTab::Signatures));
        assert!(filter_search_entries("   ").is_empty());
    }
}
