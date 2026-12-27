//! Settings page sections (`General`, `Appearance`, `Viewer`, `Sidebar`, `Actions`, `Input`, `About`)
//! styled with `kadrj-ui` widgets.

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Column, Row, Space, button, column, container, mouse_area, row, stack, text};
use iced::{Background, Border, Color, Element, Length, Padding, mouse};
use kadrj_platform::{
    ActionPlacement, BackdropMode, BottomBarStyle, DEFAULT_TITLE_TEMPLATE, DarkVariant,
    EdgeNavIconStyle, EdgeNavMode, EditPanelPosition, FallbackSortField, FileNavBoundaryMode,
    FilmstripThumbSize, FloatingBarOrientation, FullscreenClickNav, ImageDefaultZoom, KadrjConfig,
    KeymapPreset, LanguageMode, MAX_EDGE_NAV_SIZE_PX, MAX_SIDEBAR_WIDTH_PX, MIN_EDGE_NAV_SIZE_PX,
    MIN_SIDEBAR_WIDTH_PX, PdfDefaultZoom, PdfModeSwitcherStyle, PdfViewMode, ResizerFormat,
    ResizerResizeMode, SidebarDefaultTab, SidebarDocAutoOpen, ThemePreference, UiShadowLevel,
    WheelAction, WindowBehaviorMode, always_on_top_supported,
};
use kadrj_ui::{
    ACCENT_PRESETS, ButtonTone, DEFAULT_ACCENT, DropdownOption, IconName, SegmentedOption, Srgb,
    ThemePreviewMode, UiTheme, action_button, best_text_on_accent, card, custom_accent_swatch,
    dropdown, hue_strip, icon, numeric_stepper, segmented_control, setting_row_item,
    settings_group, text_field, theme_preview_card, toggle_switch, ui_slider,
};
use kadrj_viewer::{
    ActionId, Binding, BindingScope, InputMode, InputTrigger, MouseButton, MouseInput, PhysicalKey,
    QatActionId, TitleContext, TitleToken, ToolActionId, active_qat_actions,
    configured_action_placement, format_title, has_token, ordered_tool_actions,
};
use rust_i18n::t;

use crate::app::{KadrjApp, Message};
use crate::bottom_bar::tool_icon;
use crate::overlays::tool_label;
use crate::settings_view::{
    SettingsTab, changed_count_for_tab, total_changed_count, view_page_header,
};

const SCALE_PRESETS: &[u16] = &[80, 90, 95, 100, 105, 110, 115, 120, 125, 135, 150];
const URL_GITHUB: &str = "https://github.com/janzimi/kadrj";
const URL_GITVERSE: &str = "https://gitverse.ru/1oblivka/kadrj";
const URL_LICENSES: &str = "https://github.com/janzimi/kadrj/blob/main/THIRD_PARTY_NOTICES.md";

#[must_use]
pub fn parse_hex_accent(raw: &str) -> Option<String> {
    Srgb::from_hex(raw).map(Srgb::to_hex)
}

fn with_accent_bar<'a>(
    ui: &UiTheme,
    active: bool,
    inner: Element<'a, Message>,
) -> Element<'a, Message> {
    if !active {
        return inner;
    }
    let bar_color = ui.palette.accent.to_iced();
    let bar_w = ui.tokens.control.accent_bar_width;
    let bar_r = bar_w / 2.0;
    let bar = container(
        Space::new()
            .width(Length::Fixed(bar_w))
            .height(Length::Fill),
    )
    .style(move |_| container::Style {
        background: Some(Background::Color(bar_color)),
        border: Border {
            radius: iced::border::Radius {
                top_left: 0.0,
                top_right: bar_r,
                bottom_right: bar_r,
                bottom_left: 0.0,
            },
            ..Border::default()
        },
        ..container::Style::default()
    });
    let overlay = container(bar)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding::from([ui.tokens.spacing.xs, 0.0]))
        .align_x(Horizontal::Left);
    stack![inner, overlay].width(Length::Fill).into()
}

fn fixed_window_size_row<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let viewer = &app.config.viewer;
    let size_inputs = row![
        text_field(
            ui,
            "1024",
            &app.settings_fixed_width,
            Length::Fixed(ui.tokens.scaled(74.0)),
            ui.tokens.fonts.tabular,
            Message::SetFixedWindowWidth,
        ),
        text("×")
            .size(ui.tokens.text.body)
            .color(ui.palette.text_muted.to_iced()),
        text_field(
            ui,
            "680",
            &app.settings_fixed_height,
            Length::Fixed(ui.tokens.scaled(74.0)),
            ui.tokens.fonts.tabular,
            Message::SetFixedWindowHeight,
        ),
        text("px")
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_muted.to_iced()),
    ]
    .spacing(ui.tokens.spacing.xs)
    .align_y(Vertical::Center);
    let fixed_changed = viewer.fixed_window_width != def.viewer.fixed_window_width
        || viewer.fixed_window_height != def.viewer.fixed_window_height;
    setting_row_item(
        ui,
        None,
        t!("settings.fixed_window_size"),
        Some(t!("settings.fixed_window_size_desc").into_owned()),
        fixed_changed,
        size_inputs,
    )
}

fn view_general_window_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let viewer = &app.config.viewer;
    let behavior_opts = vec![
        DropdownOption::new(
            WindowBehaviorMode::RememberLast,
            t!("settings.win_behavior_remember"),
        ),
        DropdownOption::new(
            WindowBehaviorMode::AutoFitImage,
            t!("settings.win_behavior_autofit"),
        ),
        DropdownOption::new(
            WindowBehaviorMode::StartMaximized,
            t!("settings.win_behavior_maximized"),
        ),
        DropdownOption::new(
            WindowBehaviorMode::FixedSize,
            t!("settings.win_behavior_fixed"),
        ),
    ];
    let mut rows = vec![setting_row_item(
        ui,
        Some(IconName::FitScreen),
        t!("settings.window_behavior"),
        Some(t!("settings.window_behavior_desc").into_owned()),
        viewer.window_behavior != def.viewer.window_behavior,
        dropdown(
            ui,
            behavior_opts,
            Some(&viewer.window_behavior),
            Length::Fixed(ui.tokens.scaled(260.0)),
            Message::SetWindowBehavior,
        ),
    )];

    if viewer.window_behavior == WindowBehaviorMode::FixedSize {
        rows.push(fixed_window_size_row(app, def, ui));
    }

    rows.push(setting_row_item(
        ui,
        Some(IconName::ZoomOut),
        t!("settings.reset_zoom_on_shrink"),
        Some(t!("settings.reset_zoom_on_shrink_desc").into_owned()),
        viewer.reset_zoom_on_window_shrink != def.viewer.reset_zoom_on_window_shrink,
        toggle_switch(
            ui,
            viewer.reset_zoom_on_window_shrink,
            Some(Message::ToggleResetZoomOnWindowShrink),
        ),
    ));
    rows.push(setting_row_item(
        ui,
        Some(IconName::Monitor),
        t!("settings.single_instance"),
        Some(t!("settings.single_instance_desc").into_owned()),
        viewer.single_instance != def.viewer.single_instance,
        toggle_switch(
            ui,
            viewer.single_instance,
            Some(Message::ToggleSingleInstance),
        ),
    ));

    #[cfg(not(windows))]
    rows.push(setting_row_item(
        ui,
        Some(IconName::Maximize),
        t!("settings.linux_decorations"),
        Some(t!("settings.linux_decorations_desc").into_owned()),
        viewer.linux_system_decorations != def.viewer.linux_system_decorations,
        toggle_switch(
            ui,
            viewer.linux_system_decorations,
            Some(Message::ToggleLinuxDecorations),
        ),
    ));

    rows.push(setting_row_item(
        ui,
        Some(IconName::Sliders),
        t!("settings.taskbar_progress"),
        Some(t!("settings.taskbar_progress_desc").into_owned()),
        viewer.taskbar_progress != def.viewer.taskbar_progress,
        toggle_switch(
            ui,
            viewer.taskbar_progress,
            Some(Message::ToggleTaskbarProgress),
        ),
    ));

    settings_group(ui, Some(t!("settings.group_window").into_owned()), rows)
}

fn boundary_nav_options() -> Vec<DropdownOption<FileNavBoundaryMode>> {
    vec![
        DropdownOption::new(FileNavBoundaryMode::AllFiles, t!("settings.boundary_all")),
        DropdownOption::new(
            FileNavBoundaryMode::ImagesOnly,
            t!("settings.boundary_images"),
        ),
        DropdownOption::new(FileNavBoundaryMode::Off, t!("settings.boundary_off")),
        DropdownOption::new(FileNavBoundaryMode::Ask, t!("settings.boundary_ask")),
    ]
}

fn view_general_boundary_nav_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let viewer = &app.config.viewer;
    let width = Length::Fixed(ui.tokens.scaled(220.0));
    settings_group(
        ui,
        Some(t!("settings.group_boundary_nav").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::Image),
                t!("settings.boundary_nav_images"),
                Some(t!("settings.boundary_nav_images_desc").into_owned()),
                viewer.nav_boundary_images != def.viewer.nav_boundary_images,
                dropdown(
                    ui,
                    boundary_nav_options(),
                    Some(&viewer.nav_boundary_images),
                    width,
                    Message::SetNavBoundaryImages,
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::Image),
                t!("settings.boundary_nav_tiff"),
                Some(t!("settings.boundary_nav_tiff_desc").into_owned()),
                viewer.nav_boundary_tiff != def.viewer.nav_boundary_tiff,
                dropdown(
                    ui,
                    boundary_nav_options(),
                    Some(&viewer.nav_boundary_tiff),
                    width,
                    Message::SetNavBoundaryTiff,
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::FilePdf),
                t!("settings.boundary_nav_pdf"),
                Some(t!("settings.boundary_nav_pdf_desc").into_owned()),
                viewer.nav_boundary_pdf != def.viewer.nav_boundary_pdf,
                dropdown(
                    ui,
                    boundary_nav_options(),
                    Some(&viewer.nav_boundary_pdf),
                    width,
                    Message::SetNavBoundaryPdf,
                ),
            ),
        ],
    )
}

fn view_general_file_state_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let viewer = &app.config.viewer;
    let saved_count = app.file_states.len();
    settings_group(
        ui,
        Some(t!("settings.group_file_state").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::Check),
                t!("settings.remember_file_state"),
                Some(t!("settings.remember_file_state_desc").into_owned()),
                viewer.remember_file_state != def.viewer.remember_file_state,
                toggle_switch(
                    ui,
                    viewer.remember_file_state,
                    Some(Message::ToggleRememberFileState),
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::Trash),
                t!("settings.clear_file_state"),
                Some(format!(
                    "{}: {saved_count}",
                    t!("settings.file_state_saved_count")
                )),
                false,
                action_button(
                    ui,
                    t!("settings.clear_file_state_btn"),
                    None,
                    ButtonTone::Secondary,
                    (saved_count > 0).then_some(Message::ClearFileStates),
                ),
            ),
        ],
    )
}

fn view_general_editing_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let viewer = &app.config.viewer;
    settings_group(
        ui,
        Some(t!("settings.group_editing").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::Trash),
                t!("settings.backup_original"),
                Some(t!("settings.backup_original_desc").into_owned()),
                viewer.backup_original_to_trash != def.viewer.backup_original_to_trash,
                toggle_switch(
                    ui,
                    viewer.backup_original_to_trash,
                    Some(Message::ToggleBackupOriginalToTrash),
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::Info),
                t!("settings.show_hints"),
                Some(t!("settings.show_hints_desc").into_owned()),
                app.config.show_hints != def.show_hints,
                toggle_switch(ui, app.config.show_hints, Some(Message::ToggleShowHints)),
            ),
        ],
    )
}

fn view_general_folder_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let viewer = &app.config.viewer;
    let sort_options = vec![
        DropdownOption::new(FallbackSortField::NaturalName, t!("settings.sort_name")),
        DropdownOption::new(FallbackSortField::Modified, t!("settings.sort_modified")),
        DropdownOption::new(FallbackSortField::Size, t!("settings.sort_size")),
        DropdownOption::new(FallbackSortField::Extension, t!("settings.sort_extension")),
        DropdownOption::new(FallbackSortField::Created, t!("settings.sort_created")),
    ];
    #[cfg(windows)]
    let fm_sort_desc = t!("settings.follow_fm_sort_desc_win").into_owned();
    #[cfg(not(windows))]
    let fm_sort_desc = t!("settings.follow_fm_sort_desc_linux").into_owned();

    settings_group(
        ui,
        Some(t!("settings.group_folder").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::FolderOpen),
                t!("settings.follow_fm_sort"),
                Some(fm_sort_desc),
                viewer.follow_file_manager_sort != def.viewer.follow_file_manager_sort,
                toggle_switch(
                    ui,
                    viewer.follow_file_manager_sort,
                    Some(Message::ToggleFollowFmSort),
                ),
            ),
            setting_row_item(
                ui,
                None,
                t!("settings.sort_field"),
                Some(t!("settings.sort_field_desc").into_owned()),
                viewer.fallback_sort_field != def.viewer.fallback_sort_field,
                dropdown(
                    ui,
                    sort_options,
                    Some(&viewer.fallback_sort_field),
                    Length::Fixed(ui.tokens.scaled(190.0)),
                    Message::SetFallbackSortField,
                ),
            ),
            setting_row_item(
                ui,
                None,
                t!("settings.sort_desc"),
                Some(t!("settings.sort_desc_desc").into_owned()),
                viewer.fallback_sort_descending != def.viewer.fallback_sort_descending,
                toggle_switch(
                    ui,
                    viewer.fallback_sort_descending,
                    Some(Message::ToggleFallbackSortDesc),
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::Refresh),
                t!("settings.loop_folder"),
                Some(t!("settings.loop_folder_desc").into_owned()),
                viewer.loop_folder != def.viewer.loop_folder,
                toggle_switch(ui, viewer.loop_folder, Some(Message::ToggleLoopFolder)),
            ),
        ],
    )
}

#[must_use]
pub fn view_general_section<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let def = KadrjConfig::default();
    let viewer = &app.config.viewer;

    let lang_options = vec![
        DropdownOption::new(LanguageMode::Auto, t!("lang.auto")),
        DropdownOption::new(LanguageMode::Ru, t!("lang.ru")),
        DropdownOption::new(LanguageMode::En, t!("lang.en")),
    ];
    let lang_card = settings_group(
        ui,
        None,
        vec![setting_row_item(
            ui,
            Some(IconName::Info),
            t!("row.language"),
            Some(t!("row.language_desc").into_owned()),
            app.config.language != def.language,
            dropdown(
                ui,
                lang_options,
                Some(&app.config.language),
                Length::Fixed(ui.tokens.scaled(160.0)),
                Message::SetLanguage,
            ),
        )],
    );

    let secs = viewer.slideshow_interval_secs;
    let secs_str = secs.to_string();
    let unit = match app.config.resolved_language() {
        kadrj_platform::ResolvedLanguage::Ru => "с",
        kadrj_platform::ResolvedLanguage::En => "s",
    };
    let slideshow_group = settings_group(
        ui,
        Some(t!("settings.group_slideshow").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::Play),
                t!("settings.slideshow_interval"),
                Some(t!("settings.slideshow_interval_desc").into_owned()),
                secs != def.viewer.slideshow_interval_secs,
                numeric_stepper(
                    ui,
                    &secs_str,
                    Some(unit),
                    (secs > 1).then(|| Message::SetSlideshowInterval(secs - 1)),
                    (secs < 300).then(|| Message::SetSlideshowInterval(secs + 1)),
                    Message::SetSlideshowIntervalInput,
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::Refresh),
                t!("settings.slideshow_loop"),
                Some(t!("settings.slideshow_loop_desc").into_owned()),
                viewer.slideshow_loop != def.viewer.slideshow_loop,
                toggle_switch(
                    ui,
                    viewer.slideshow_loop,
                    Some(Message::ToggleSlideshowLoop),
                ),
            ),
        ],
    );

    let total_changed = total_changed_count(&app.config);
    let data_group = settings_group(
        ui,
        Some(t!("settings.group_data").into_owned()),
        vec![setting_row_item(
            ui,
            Some(IconName::Refresh),
            t!("settings.reset_all"),
            Some(format!(
                "{}: {total_changed}",
                t!("settings.reset_all_desc")
            )),
            false,
            action_button(
                ui,
                t!("settings.reset_all_btn"),
                None,
                ButtonTone::Secondary,
                Some(Message::OpenResetAllConfirm),
            ),
        )],
    );

    column![
        view_page_header(app, ui),
        lang_card,
        view_general_window_group(app, &def, ui),
        view_general_folder_group(app, &def, ui),
        view_general_boundary_nav_group(app, &def, ui),
        view_general_file_state_group(app, &def, ui),
        view_general_editing_group(app, &def, ui),
        slideshow_group,
        data_group,
    ]
    .spacing(ui.tokens.spacing.lg)
    .width(Length::Fill)
    .into()
}

fn accent_swatch_button<'a>(
    ui: &UiTheme,
    color: Srgb,
    selected: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let size = ui.tokens.scaled(24.0);
    let fill = color.to_iced();
    let ring_color = if selected {
        ui.palette.text_primary.to_iced()
    } else {
        ui.palette.border.to_iced()
    };
    let ring_w = if selected {
        ui.tokens.control.focus_ring_width
    } else {
        ui.tokens.control.border_width
    };
    let (check_color, _) = best_text_on_accent(color);
    let inner: Element<'a, Message> = if selected {
        icon(
            IconName::Check,
            ui.tokens.scaled(12.0),
            check_color.to_iced(),
        )
        .into()
    } else {
        Space::new().into()
    };

    button(
        container(inner)
            .width(Length::Fixed(size))
            .height(Length::Fixed(size))
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
    )
    .padding(0)
    .on_press(on_press)
    .style(move |_, _| button::Style {
        background: Some(Background::Color(fill)),
        border: Border {
            color: ring_color,
            width: ring_w,
            radius: (size / 2.0).into(),
        },
        ..button::Style::default()
    })
    .into()
}

fn view_theme_block<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let theme_cards = row![
        theme_preview_card(
            ui,
            ThemePreviewMode::Light,
            t!("theme.light"),
            app.config.theme == ThemePreference::Light,
            Message::SetThemePreference(ThemePreference::Light),
        ),
        theme_preview_card(
            ui,
            ThemePreviewMode::Dark,
            t!("theme.dark"),
            app.config.theme == ThemePreference::Dark,
            Message::SetThemePreference(ThemePreference::Dark),
        ),
        theme_preview_card(
            ui,
            ThemePreviewMode::System,
            t!("theme.system"),
            app.config.theme == ThemePreference::System,
            Message::SetThemePreference(ThemePreference::System),
        ),
    ]
    .spacing(ui.tokens.spacing.md);

    let dark_options = vec![
        DropdownOption::new(DarkVariant::Dark, t!("variant.dark")),
        DropdownOption::new(DarkVariant::Gray, t!("variant.gray")),
    ];
    let dark_row = row![
        column![
            text(t!("row.dark_variant").into_owned())
                .size(ui.tokens.text.body)
                .color(ui.palette.text_primary.to_iced()),
            text(t!("row.dark_variant_desc").into_owned())
                .size(ui.tokens.text.caption)
                .color(ui.palette.text_muted.to_iced()),
        ]
        .spacing(ui.tokens.spacing.xxs)
        .width(Length::Fill),
        dropdown(
            ui,
            dark_options,
            Some(&app.config.dark_variant),
            Length::Fixed(ui.tokens.scaled(150.0)),
            Message::SetDarkVariant,
        ),
    ]
    .spacing(ui.tokens.spacing.md)
    .align_y(Vertical::Center);

    let block = container(
        column![
            row![
                icon(
                    IconName::Sun,
                    ui.tokens.control.icon_md,
                    ui.palette.text_secondary.to_iced(),
                ),
                text(t!("row.theme").into_owned())
                    .size(ui.tokens.text.body)
                    .color(ui.palette.text_primary.to_iced()),
            ]
            .spacing(ui.tokens.spacing.sm)
            .align_y(Vertical::Center),
            theme_cards,
            dark_row,
        ]
        .spacing(ui.tokens.spacing.md),
    )
    .width(Length::Fill)
    .padding(ui.tokens.control.row_padding);

    let changed = app.config.theme != def.theme || app.config.dark_variant != def.dark_variant;
    with_accent_bar(ui, changed, block.into())
}

fn view_accent_block<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let active_hex = app
        .config
        .accent_color
        .as_deref()
        .unwrap_or(ACCENT_PRESETS[0].hex);
    let is_preset = ACCENT_PRESETS
        .iter()
        .any(|preset| preset.hex.eq_ignore_ascii_case(active_hex));

    let mut header = row![
        column![
            text(t!("row.accent").into_owned())
                .size(ui.tokens.text.body)
                .color(ui.palette.text_primary.to_iced()),
            text(t!("row.accent_desc").into_owned())
                .size(ui.tokens.text.caption)
                .color(ui.palette.text_muted.to_iced()),
        ]
        .spacing(ui.tokens.spacing.xxs)
        .width(Length::Fill),
        text(active_hex.to_uppercase())
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.mono)
            .color(ui.palette.text_muted.to_iced()),
    ]
    .spacing(ui.tokens.spacing.sm)
    .align_y(Vertical::Center);

    if app.config.accent_color.is_some() {
        header = header.push(action_button(
            ui,
            t!("settings.accent_reset"),
            Some(IconName::Refresh),
            ButtonTone::Ghost,
            Some(Message::SetAccentColor(None)),
        ));
    }

    let mut swatches = Row::new()
        .spacing(ui.tokens.spacing.sm)
        .align_y(Vertical::Center);
    for preset in ACCENT_PRESETS {
        let selected = preset.hex.eq_ignore_ascii_case(active_hex);
        let msg_val = if preset.hex.eq_ignore_ascii_case(&DEFAULT_ACCENT.to_hex()) {
            None
        } else {
            Some(preset.hex.to_string())
        };
        swatches = swatches.push(accent_swatch_button(
            ui,
            preset.color,
            selected,
            Message::SetAccentColor(msg_val),
        ));
    }
    swatches = swatches.push(custom_accent_swatch(
        ui,
        !is_preset || app.settings_accent_picker_open,
        Message::ToggleAccentPicker,
    ));

    let mut body = column![header, swatches].spacing(ui.tokens.spacing.md);
    if app.settings_accent_picker_open {
        let placeholder = t!("settings.accent_hex_placeholder").into_owned();
        let custom_row = row![
            hue_strip(ui, |color| Message::SetAccentColor(Some(color.to_hex()))),
            text_field(
                ui,
                &placeholder,
                &app.settings_accent_hex,
                Length::Fixed(ui.tokens.scaled(104.0)),
                ui.tokens.fonts.mono,
                Message::SettingsAccentHexChanged,
            ),
        ]
        .spacing(ui.tokens.spacing.md)
        .align_y(Vertical::Center);
        body = body.push(custom_row);
    }

    let block = container(body)
        .width(Length::Fill)
        .padding(ui.tokens.control.row_padding);
    with_accent_bar(
        ui,
        app.config.accent_color != def.accent_color,
        block.into(),
    )
}

fn view_panels_and_backdrop_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let layout = &app.config.ui_layout;
    let style_opts = [
        SegmentedOption::new(BottomBarStyle::Docked, t!("settings.style_docked")),
        SegmentedOption::new(BottomBarStyle::Capsule, t!("settings.style_capsule")),
    ];
    let shadow_opts = [
        SegmentedOption::new(UiShadowLevel::Off, t!("settings.shadow_off")),
        SegmentedOption::new(UiShadowLevel::Subtle, t!("settings.shadow_subtle")),
        SegmentedOption::new(UiShadowLevel::Medium, t!("settings.shadow_medium")),
        SegmentedOption::new(UiShadowLevel::Strong, t!("settings.shadow_strong")),
    ];
    let backdrop_opts = vec![
        DropdownOption::new(BackdropMode::Auto, t!("settings.backdrop_auto")),
        DropdownOption::new(BackdropMode::Checker, t!("settings.backdrop_checker")),
        DropdownOption::new(BackdropMode::DarkGray, t!("settings.backdrop_dark_gray")),
        DropdownOption::new(BackdropMode::LightGray, t!("settings.backdrop_light_gray")),
        DropdownOption::new(BackdropMode::Black, t!("settings.backdrop_black")),
        DropdownOption::new(BackdropMode::White, t!("settings.backdrop_white")),
        DropdownOption::new(BackdropMode::WindowBg, t!("settings.backdrop_window_bg")),
    ];

    settings_group(
        ui,
        Some(t!("settings.group_panels").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::Sliders),
                t!("settings.bottom_bar_style"),
                Some(t!("settings.bottom_bar_style_desc").into_owned()),
                layout.bottom_bar_style != def.ui_layout.bottom_bar_style,
                segmented_control(
                    ui,
                    &style_opts,
                    &layout.bottom_bar_style,
                    Message::SetBottomBarStyle,
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::Moon),
                t!("settings.panel_shadows"),
                Some(t!("settings.panel_shadows_desc").into_owned()),
                layout.panel_shadows != def.ui_layout.panel_shadows,
                segmented_control(
                    ui,
                    &shadow_opts,
                    &layout.panel_shadows,
                    Message::SetPanelShadows,
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::Checkerboard),
                t!("settings.backdrop"),
                Some(t!("settings.backdrop_desc").into_owned()),
                app.config.viewer.backdrop != def.viewer.backdrop,
                dropdown(
                    ui,
                    backdrop_opts,
                    Some(&app.config.viewer.backdrop),
                    Length::Fixed(ui.tokens.scaled(190.0)),
                    Message::SetBackdropMode,
                ),
            ),
        ],
    )
}

#[must_use]
pub fn view_appearance_section<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let def = KadrjConfig::default();
    let tint = app.config.background_tint;
    let tint_control = row![
        container(ui_slider(
            ui,
            0u8..=100u8,
            tint,
            5u8,
            Message::SetBackgroundTint
        ))
        .width(Length::Fixed(ui.tokens.scaled(160.0))),
        text(format!("{tint}%"))
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.tabular)
            .color(ui.palette.text_secondary.to_iced())
            .width(Length::Fixed(ui.tokens.scaled(40.0)))
            .align_x(Horizontal::Right),
    ]
    .spacing(ui.tokens.spacing.sm)
    .align_y(Vertical::Center);

    let mut scales: Vec<u16> = SCALE_PRESETS.to_vec();
    if !scales.contains(&app.config.ui_scale_percent) {
        scales.push(app.config.ui_scale_percent);
        scales.sort_unstable();
    }
    let scale_opts: Vec<DropdownOption<u16>> = scales
        .into_iter()
        .map(|pct| DropdownOption::new(pct, format!("{pct}%")))
        .collect();

    let theme_color_group = settings_group(
        ui,
        Some(t!("group.theme_color").into_owned()),
        vec![
            view_theme_block(app, &def, ui),
            view_accent_block(app, &def, ui),
            setting_row_item(
                ui,
                Some(IconName::Moon),
                t!("row.tint"),
                Some(t!("row.tint_desc").into_owned()),
                tint != def.background_tint,
                tint_control,
            ),
            setting_row_item(
                ui,
                Some(IconName::ZoomIn),
                t!("row.scale"),
                Some(t!("row.scale_desc").into_owned()),
                app.config.ui_scale_percent != def.ui_scale_percent,
                dropdown(
                    ui,
                    scale_opts,
                    Some(&app.config.ui_scale_percent),
                    Length::Fixed(ui.tokens.scaled(110.0)),
                    Message::SetUiScalePercent,
                ),
            ),
        ],
    );

    column![
        view_page_header(app, ui),
        theme_color_group,
        view_panels_and_backdrop_group(app, &def, ui),
    ]
    .spacing(ui.tokens.spacing.lg)
    .width(Length::Fill)
    .into()
}

fn toggle_chip<'a>(
    ui: &UiTheme,
    label: impl Into<String>,
    active: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let accent_border = ui.palette.accent_border.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.16);
    let hover_bg = ui.palette.surface_hover.to_iced();
    let border_idle = ui.palette.border_strong.to_iced();
    let fg = if active {
        ui.palette.accent_fg.to_iced()
    } else {
        ui.palette.text_secondary.to_iced()
    };
    let radius = ui.tokens.radius.sm;

    let mut content = Row::new().spacing(4).align_y(Vertical::Center);
    if active {
        content = content.push(icon(IconName::Check, ui.tokens.scaled(12.0), fg));
    }
    content = content.push(text(label.into()).size(ui.tokens.text.caption).color(fg));

    button(content)
        .padding(Padding::from([4.0, 9.0]))
        .on_press(on_press)
        .style(move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: Some(Background::Color(if active {
                    accent_soft
                } else if hovered {
                    hover_bg
                } else {
                    Color::TRANSPARENT
                })),
                text_color: fg,
                border: Border {
                    color: if active { accent_border } else { border_idle },
                    width: 1.0,
                    radius: radius.into(),
                },
                ..button::Style::default()
            }
        })
        .into()
}

fn qat_chip_label(qat: QatActionId) -> String {
    let key = match qat {
        QatActionId::Filmstrip => "qat.filmstrip",
        QatActionId::Print => "qat.print",
        QatActionId::OpenFile => "qat.open_file",
        QatActionId::CopyImage => "qat.copy_image",
        QatActionId::Fullscreen => "qat.fullscreen",
        QatActionId::Properties => "qat.props",
        QatActionId::Settings => "qat.settings",
    };
    t!(key).into_owned()
}

fn token_chip_label(token: TitleToken) -> String {
    let key = match token {
        TitleToken::Filename => "token.filename",
        TitleToken::Counter => "token.counter",
        TitleToken::Index => "token.index",
        TitleToken::Total => "token.total",
        TitleToken::Resolution => "token.resolution",
        TitleToken::Aspect => "token.aspect",
        TitleToken::Size => "token.size",
        TitleToken::Zoom => "token.zoom",
        TitleToken::Page => "token.page",
        TitleToken::Folder => "token.folder",
        TitleToken::Format => "token.format",
    };
    t!(key).into_owned()
}

fn view_qat_block<'a>(app: &'a KadrjApp, def: &KadrjConfig, ui: &UiTheme) -> Element<'a, Message> {
    let active = active_qat_actions(&app.config.ui_layout);
    let mut rows = Column::new().spacing(ui.tokens.spacing.xs);
    for chunk in QatActionId::ALL.chunks(4) {
        let mut line = Row::new().spacing(ui.tokens.spacing.xs);
        for &qat in chunk {
            line = line.push(toggle_chip(
                ui,
                qat_chip_label(qat),
                active.contains(&qat),
                Message::ToggleQat(qat),
            ));
        }
        rows = rows.push(line);
    }

    let block = container(
        column![
            text(t!("qat.title").into_owned())
                .size(ui.tokens.text.body)
                .color(ui.palette.text_primary.to_iced()),
            text(t!("settings.qat_desc").into_owned())
                .size(ui.tokens.text.caption)
                .color(ui.palette.text_muted.to_iced()),
            rows,
        ]
        .spacing(ui.tokens.spacing.sm),
    )
    .width(Length::Fill)
    .padding(ui.tokens.control.row_padding);

    with_accent_bar(
        ui,
        app.config.ui_layout.qat_actions != def.ui_layout.qat_actions,
        block.into(),
    )
}

fn view_title_builder_block<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let tpl = &app.config.viewer.title_template;
    let mut chips = Column::new().spacing(ui.tokens.spacing.xs);
    for chunk in TitleToken::ALL.chunks(4) {
        let mut line = Row::new().spacing(ui.tokens.spacing.xs);
        for &token in chunk {
            line = line.push(toggle_chip(
                ui,
                token_chip_label(token),
                has_token(tpl, token),
                Message::ToggleTitleToken(token),
            ));
        }
        chips = chips.push(line);
    }

    let sample_ctx = TitleContext {
        filename: "ozero_zakat.jpg".to_string(),
        index: Some(2),
        total: Some(15),
        dimensions: Some((3840, 2160)),
        size_bytes: Some(1_572_864),
        zoom_percent: Some(67),
        page: Some((1, 5)),
        folder_name: Some("Photos".to_string()),
        format_label: Some("JPG".to_string()),
    };
    let preview_str = format_title(tpl, &sample_ctx, app.size_units());
    let preview_bg = ui.palette.surface_sunken.to_iced();
    let preview_border = ui.palette.border.to_iced();
    let preview_radius = ui.tokens.radius.sm;

    let input_row = row![
        text_field(
            ui,
            DEFAULT_TITLE_TEMPLATE,
            tpl,
            Length::Fill,
            ui.tokens.fonts.mono,
            Message::SetTitleTemplate,
        ),
        action_button(
            ui,
            t!("settings.title_reset"),
            Some(IconName::Refresh),
            ButtonTone::Secondary,
            (tpl != DEFAULT_TITLE_TEMPLATE).then_some(Message::ResetTitleTemplate),
        ),
    ]
    .spacing(ui.tokens.spacing.sm)
    .align_y(Vertical::Center);

    let preview_box = container(
        row![
            text(format!("{}:", t!("settings.title_preview")))
                .size(ui.tokens.text.caption)
                .color(ui.palette.text_muted.to_iced()),
            text(preview_str)
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.tabular)
                .color(ui.palette.text_primary.to_iced()),
        ]
        .spacing(ui.tokens.spacing.sm)
        .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([6.0, 10.0]))
    .style(move |_| container::Style {
        background: Some(Background::Color(preview_bg)),
        border: Border {
            color: preview_border,
            width: 1.0,
            radius: preview_radius.into(),
        },
        ..container::Style::default()
    });

    let block = container(
        column![
            text(t!("settings.title_template").into_owned())
                .size(ui.tokens.text.body)
                .color(ui.palette.text_primary.to_iced()),
            text(t!("settings.title_template_desc").into_owned())
                .size(ui.tokens.text.caption)
                .color(ui.palette.text_muted.to_iced()),
            chips,
            input_row,
            preview_box,
        ]
        .spacing(ui.tokens.spacing.sm),
    )
    .width(Length::Fill)
    .padding(ui.tokens.control.row_padding);

    with_accent_bar(
        ui,
        app.config.viewer.title_template != def.viewer.title_template,
        block.into(),
    )
}

fn view_top_right_buttons_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let layout = &app.config.ui_layout;
    let mut rows = Vec::new();

    if always_on_top_supported(app.backend) {
        #[cfg(windows)]
        let pin_desc = t!("settings.top_pin_desc_win").into_owned();
        #[cfg(not(windows))]
        let pin_desc = t!("settings.top_pin_desc").into_owned();
        rows.push(setting_row_item(
            ui,
            Some(IconName::Pin),
            t!("settings.top_pin"),
            Some(pin_desc),
            layout.show_top_pin != def.ui_layout.show_top_pin,
            toggle_switch(ui, layout.show_top_pin, Some(Message::ToggleTopPin)),
        ));
    }

    rows.push(setting_row_item(
        ui,
        Some(IconName::Sun),
        t!("settings.top_theme"),
        Some(t!("settings.top_theme_desc").into_owned()),
        layout.show_top_theme_toggle != def.ui_layout.show_top_theme_toggle,
        toggle_switch(
            ui,
            layout.show_top_theme_toggle,
            Some(Message::ToggleTopThemeToggle),
        ),
    ));
    rows.push(setting_row_item(
        ui,
        Some(IconName::Sliders),
        t!("settings.top_accent"),
        Some(t!("settings.top_accent_desc").into_owned()),
        layout.show_top_accent_cycle != def.ui_layout.show_top_accent_cycle,
        toggle_switch(
            ui,
            layout.show_top_accent_cycle,
            Some(Message::ToggleTopAccentCycle),
        ),
    ));

    settings_group(ui, Some(t!("settings.group_top_right").into_owned()), rows)
}

fn view_edge_nav_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let viewer = &app.config.viewer;
    let mode_opts = vec![
        DropdownOption::new(EdgeNavMode::Off, t!("settings.edge_nav_off")),
        DropdownOption::new(EdgeNavMode::Hover, t!("settings.edge_nav_hover")),
        DropdownOption::new(EdgeNavMode::Always, t!("settings.edge_nav_always")),
        DropdownOption::new(
            EdgeNavMode::FullscreenOnly,
            t!("settings.edge_nav_fullscreen"),
        ),
    ];
    let style_opts = [
        SegmentedOption::new(EdgeNavIconStyle::Chevron, t!("settings.edge_style_chevron"))
            .with_icon(IconName::ChevronRight),
        SegmentedOption::new(EdgeNavIconStyle::Arrow, t!("settings.edge_style_arrow"))
            .with_icon(IconName::ArrowRight),
        SegmentedOption::new(
            EdgeNavIconStyle::Triangle,
            t!("settings.edge_style_triangle"),
        )
        .with_icon(IconName::TriangleRight),
        SegmentedOption::new(
            EdgeNavIconStyle::DoubleChevron,
            t!("settings.edge_style_double"),
        )
        .with_icon(IconName::ChevronsRight),
    ];
    let size_px = viewer.edge_nav_size_px;
    let size_control = row![
        container(ui_slider(
            ui,
            MIN_EDGE_NAV_SIZE_PX..=MAX_EDGE_NAV_SIZE_PX,
            size_px,
            4u16,
            Message::SetEdgeNavSize,
        ))
        .width(Length::Fixed(ui.tokens.scaled(160.0))),
        text(format!("{size_px} px"))
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.tabular)
            .color(ui.palette.text_secondary.to_iced())
            .width(Length::Fixed(ui.tokens.scaled(48.0)))
            .align_x(Horizontal::Right),
    ]
    .spacing(ui.tokens.spacing.sm)
    .align_y(Vertical::Center);

    settings_group(
        ui,
        Some(t!("settings.group_edge_nav").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::ChevronRight),
                t!("settings.edge_nav_mode"),
                Some(t!("settings.edge_nav_mode_desc").into_owned()),
                viewer.edge_nav_mode != def.viewer.edge_nav_mode,
                dropdown(
                    ui,
                    mode_opts,
                    Some(&viewer.edge_nav_mode),
                    Length::Fixed(ui.tokens.scaled(220.0)),
                    Message::SetEdgeNavMode,
                ),
            ),
            setting_row_item(
                ui,
                None,
                t!("settings.edge_nav_backdrop"),
                Some(t!("settings.edge_nav_backdrop_desc").into_owned()),
                viewer.edge_nav_backdrop != def.viewer.edge_nav_backdrop,
                toggle_switch(
                    ui,
                    viewer.edge_nav_backdrop,
                    Some(Message::ToggleEdgeNavBackdrop),
                ),
            ),
            setting_row_item(
                ui,
                None,
                t!("settings.edge_nav_shadow"),
                Some(t!("settings.edge_nav_shadow_desc").into_owned()),
                viewer.edge_nav_shadow != def.viewer.edge_nav_shadow,
                toggle_switch(
                    ui,
                    viewer.edge_nav_shadow,
                    Some(Message::ToggleEdgeNavShadow),
                ),
            ),
            setting_row_item(
                ui,
                None,
                t!("settings.edge_nav_style"),
                Some(t!("settings.edge_nav_style_desc").into_owned()),
                viewer.edge_nav_icon_style != def.viewer.edge_nav_icon_style,
                segmented_control(
                    ui,
                    &style_opts,
                    &viewer.edge_nav_icon_style,
                    Message::SetEdgeNavIconStyle,
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::ZoomIn),
                t!("settings.edge_nav_size"),
                Some(t!("settings.edge_nav_size_desc").into_owned()),
                size_px != def.viewer.edge_nav_size_px,
                size_control,
            ),
        ],
    )
}

fn view_default_zoom_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let viewer = &app.config.viewer;
    let img_opts = vec![
        DropdownOption::new(
            ImageDefaultZoom::FitDownscaleOnly,
            t!("settings.img_zoom_fit_downscale"),
        ),
        DropdownOption::new(
            ImageDefaultZoom::FitStretch,
            t!("settings.img_zoom_fit_stretch"),
        ),
        DropdownOption::new(
            ImageDefaultZoom::FitWidth,
            t!("settings.img_zoom_fit_width"),
        ),
        DropdownOption::new(ImageDefaultZoom::Actual100, t!("settings.img_zoom_actual")),
    ];
    let pdf_opts = vec![
        DropdownOption::new(PdfDefaultZoom::FitWindow, t!("settings.pdf_zoom_fit")),
        DropdownOption::new(PdfDefaultZoom::FitWidth, t!("settings.pdf_zoom_fit_width")),
        DropdownOption::new(PdfDefaultZoom::Actual100, t!("settings.pdf_zoom_actual")),
    ];
    let width = Length::Fixed(ui.tokens.scaled(260.0));
    settings_group(
        ui,
        Some(t!("settings.group_default_zoom").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::Image),
                t!("settings.default_image_zoom"),
                Some(t!("settings.default_image_zoom_desc").into_owned()),
                viewer.default_image_zoom != def.viewer.default_image_zoom,
                dropdown(
                    ui,
                    img_opts,
                    Some(&viewer.default_image_zoom),
                    width,
                    Message::SetDefaultImageZoom,
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::FilePdf),
                t!("settings.default_pdf_zoom"),
                Some(t!("settings.default_pdf_zoom_desc").into_owned()),
                viewer.default_pdf_zoom != def.viewer.default_pdf_zoom,
                dropdown(
                    ui,
                    pdf_opts,
                    Some(&viewer.default_pdf_zoom),
                    width,
                    Message::SetDefaultPdfZoom,
                ),
            ),
        ],
    )
}

#[must_use]
pub fn view_viewer_section<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let def = KadrjConfig::default();
    let pdf_opts = vec![
        DropdownOption::new(PdfViewMode::Single, t!("pdf.single")),
        DropdownOption::new(PdfViewMode::Continuous, t!("pdf.continuous")),
        DropdownOption::new(PdfViewMode::Spread, t!("pdf.spread")),
        DropdownOption::new(PdfViewMode::ContinuousSpread, t!("pdf.continuous_spread")),
    ];
    let switcher_opts = vec![
        DropdownOption::new(
            PdfModeSwitcherStyle::DropdownHover,
            t!("settings.pdf_switcher_hover"),
        ),
        DropdownOption::new(
            PdfModeSwitcherStyle::DropdownClick,
            t!("settings.pdf_switcher_click"),
        ),
        DropdownOption::new(
            PdfModeSwitcherStyle::Expanded,
            t!("settings.pdf_switcher_expanded"),
        ),
    ];

    let header_group = settings_group(
        ui,
        Some(t!("settings.group_header").into_owned()),
        vec![
            view_qat_block(app, &def, ui),
            view_title_builder_block(app, &def, ui),
        ],
    );

    let pdf_group = settings_group(
        ui,
        Some(t!("settings.group_pdf").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::FilePdf),
                t!("settings.pdf_mode"),
                Some(t!("settings.pdf_mode_desc").into_owned()),
                app.config.viewer.pdf_view_mode != def.viewer.pdf_view_mode,
                dropdown(
                    ui,
                    pdf_opts,
                    Some(&app.config.viewer.pdf_view_mode),
                    Length::Fixed(ui.tokens.scaled(220.0)),
                    Message::SetPdfViewMode,
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::LayoutOrientation),
                t!("settings.pdf_mode_switcher"),
                Some(t!("settings.pdf_mode_switcher_desc").into_owned()),
                app.config.viewer.pdf_mode_switcher_style != def.viewer.pdf_mode_switcher_style,
                dropdown(
                    ui,
                    switcher_opts,
                    Some(&app.config.viewer.pdf_mode_switcher_style),
                    Length::Fixed(ui.tokens.scaled(220.0)),
                    Message::SetPdfModeSwitcherStyle,
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::PdfSpread),
                t!("pdf.cover_separate"),
                Some(t!("settings.pdf_cover_desc").into_owned()),
                app.config.viewer.pdf_cover_separate != def.viewer.pdf_cover_separate,
                toggle_switch(
                    ui,
                    app.config.viewer.pdf_cover_separate,
                    Some(Message::TogglePdfCoverSeparate),
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::FilePdf),
                t!("settings.pdf_highlight_page"),
                Some(t!("settings.pdf_highlight_page_desc").into_owned()),
                app.config.viewer.pdf_highlight_current_page
                    != def.viewer.pdf_highlight_current_page,
                toggle_switch(
                    ui,
                    app.config.viewer.pdf_highlight_current_page,
                    Some(Message::TogglePdfHighlightCurrentPage),
                ),
            ),
        ],
    );

    column![
        view_page_header(app, ui),
        view_default_zoom_group(app, &def, ui),
        header_group,
        view_top_right_buttons_group(app, &def, ui),
        view_edge_nav_group(app, &def, ui),
        pdf_group,
    ]
    .spacing(ui.tokens.spacing.lg)
    .width(Length::Fill)
    .into()
}

fn view_sidebar_behavior_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let layout = &app.config.ui_layout;
    let tab_opts = [
        SegmentedOption::new(SidebarDefaultTab::Pages, t!("settings.sidebar_tab_pages")),
        SegmentedOption::new(SidebarDefaultTab::Files, t!("settings.sidebar_tab_files")),
    ];
    let mut rows = vec![setting_row_item(
        ui,
        Some(IconName::SidebarLeft),
        t!("settings.sidebar_single_open"),
        Some(t!("settings.sidebar_single_open_desc").into_owned()),
        layout.show_left_filmstrip != def.ui_layout.show_left_filmstrip,
        toggle_switch(
            ui,
            layout.show_left_filmstrip,
            Some(Message::ToggleShowLeftFilmstrip),
        ),
    )];

    if !layout.show_left_filmstrip {
        let doc_auto_opts = vec![
            DropdownOption::new(SidebarDocAutoOpen::Off, t!("settings.sidebar_doc_off")),
            DropdownOption::new(
                SidebarDocAutoOpen::MultipageOnly,
                t!("settings.sidebar_doc_multipage"),
            ),
            DropdownOption::new(
                SidebarDocAutoOpen::AllDocuments,
                t!("settings.sidebar_doc_all"),
            ),
        ];
        rows.push(setting_row_item(
            ui,
            Some(IconName::FilePdf),
            t!("settings.sidebar_doc_auto"),
            Some(t!("settings.sidebar_doc_auto_desc").into_owned()),
            layout.sidebar_doc_auto_open != def.ui_layout.sidebar_doc_auto_open,
            dropdown(
                ui,
                doc_auto_opts,
                Some(&layout.sidebar_doc_auto_open),
                Length::Fixed(ui.tokens.scaled(260.0)),
                Message::SetSidebarDocAutoOpen,
            ),
        ));
    }

    rows.extend([
        setting_row_item(
            ui,
            Some(IconName::Crop),
            t!("settings.sidebar_auto_open_on_edit"),
            Some(t!("settings.sidebar_auto_open_on_edit_desc").into_owned()),
            layout.sidebar_auto_open_on_edit != def.ui_layout.sidebar_auto_open_on_edit,
            toggle_switch(
                ui,
                layout.sidebar_auto_open_on_edit,
                Some(Message::ToggleSidebarAutoOpenOnEdit),
            ),
        ),
        setting_row_item(
            ui,
            None,
            t!("settings.sidebar_multipage_tab"),
            Some(t!("settings.sidebar_multipage_tab_desc").into_owned()),
            layout.sidebar_multipage_tab != def.ui_layout.sidebar_multipage_tab,
            segmented_control(
                ui,
                &tab_opts,
                &layout.sidebar_multipage_tab,
                Message::SetSidebarMultipageTab,
            ),
        ),
        setting_row_item(
            ui,
            Some(IconName::Refresh),
            t!("settings.sidebar_auto_scroll"),
            Some(t!("settings.sidebar_auto_scroll_desc").into_owned()),
            layout.sidebar_auto_scroll != def.ui_layout.sidebar_auto_scroll,
            toggle_switch(
                ui,
                layout.sidebar_auto_scroll,
                Some(Message::ToggleSidebarAutoScroll),
            ),
        ),
        setting_row_item(
            ui,
            Some(IconName::Info),
            t!("settings.sidebar_props_open"),
            Some(t!("settings.sidebar_props_open_desc").into_owned()),
            layout.show_properties_panel != def.ui_layout.show_properties_panel,
            toggle_switch(
                ui,
                layout.show_properties_panel,
                Some(Message::ToggleProperties),
            ),
        ),
    ]);

    settings_group(
        ui,
        Some(t!("settings.group_sidebar_behavior").into_owned()),
        rows,
    )
}

fn view_sidebar_appearance_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let layout = &app.config.ui_layout;
    let width_px = layout.sidebar_width_px;
    let width_control = row![
        container(ui_slider(
            ui,
            MIN_SIDEBAR_WIDTH_PX..=MAX_SIDEBAR_WIDTH_PX,
            width_px,
            4u16,
            Message::SetSidebarWidth,
        ))
        .width(Length::Fixed(ui.tokens.scaled(160.0))),
        text(format!("{width_px} px"))
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.tabular)
            .color(ui.palette.text_secondary.to_iced())
            .width(Length::Fixed(ui.tokens.scaled(48.0)))
            .align_x(Horizontal::Right),
    ]
    .spacing(ui.tokens.spacing.sm)
    .align_y(Vertical::Center);

    let size_opts = [
        SegmentedOption::new(FilmstripThumbSize::Compact, t!("settings.thumb_compact")),
        SegmentedOption::new(FilmstripThumbSize::Standard, t!("settings.thumb_standard")),
        SegmentedOption::new(FilmstripThumbSize::Large, t!("settings.thumb_large")),
    ];

    settings_group(
        ui,
        Some(t!("settings.group_sidebar_appearance").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::Sliders),
                t!("settings.sidebar_width"),
                Some(t!("settings.sidebar_width_desc").into_owned()),
                width_px != def.ui_layout.sidebar_width_px,
                width_control,
            ),
            setting_row_item(
                ui,
                Some(IconName::Image),
                t!("settings.sidebar_thumb_size"),
                Some(t!("settings.sidebar_thumb_size_desc").into_owned()),
                layout.sidebar_thumb_size != def.ui_layout.sidebar_thumb_size,
                segmented_control(
                    ui,
                    &size_opts,
                    &layout.sidebar_thumb_size,
                    Message::SetSidebarThumbSize,
                ),
            ),
            setting_row_item(
                ui,
                None,
                t!("settings.sidebar_show_labels"),
                Some(t!("settings.sidebar_show_labels_desc").into_owned()),
                layout.sidebar_show_labels != def.ui_layout.sidebar_show_labels,
                toggle_switch(
                    ui,
                    layout.sidebar_show_labels,
                    Some(Message::ToggleSidebarShowLabels),
                ),
            ),
        ],
    )
}

#[must_use]
pub fn view_sidebar_section<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let def = KadrjConfig::default();
    column![
        view_page_header(app, ui),
        view_sidebar_behavior_group(app, &def, ui),
        view_sidebar_appearance_group(app, &def, ui),
    ]
    .spacing(ui.tokens.spacing.lg)
    .width(Length::Fill)
    .into()
}

fn view_action_matrix_row<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    tool: ToolActionId,
) -> Element<'a, Message> {
    let current = configured_action_placement(&app.config.ui_layout, tool);
    let is_dragging = app.matrix_drag_action == Some(tool);
    let is_danger = tool == ToolActionId::DeleteToTrash;

    let grip_color = if is_dragging {
        ui.palette.accent.to_iced()
    } else {
        ui.palette.text_muted.to_iced()
    };
    let grip_cursor = if is_dragging {
        mouse::Interaction::Grabbing
    } else {
        mouse::Interaction::Grab
    };
    let grip_icon = icon(
        IconName::GripVertical,
        ui.tokens.control.icon_sm,
        grip_color,
    );
    let grip = mouse_area(
        container(grip_icon)
            .width(Length::Fixed(ui.tokens.scaled(24.0)))
            .height(Length::Fixed(ui.tokens.control.height_sm))
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
    )
    .on_press(Message::MatrixDragStart(tool))
    .interaction(grip_cursor);

    let icon_color = if is_danger {
        ui.palette.danger.to_iced()
    } else {
        ui.palette.text_secondary.to_iced()
    };
    let icon_slot = container(icon(tool_icon(tool), ui.tokens.control.icon_md, icon_color))
        .width(Length::Fixed(ui.tokens.scaled(22.0)))
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center);

    let choices = [
        SegmentedOption::new(ActionPlacement::Right, t!("matrix.col_right")),
        SegmentedOption::new(ActionPlacement::More, t!("matrix.col_more")),
        SegmentedOption::new(ActionPlacement::Floating, t!("matrix.col_floating")),
        SegmentedOption::new(ActionPlacement::Hidden, t!("matrix.col_hidden")),
    ];
    let row_bg = if is_dragging {
        ui.palette.accent.to_iced_alpha(0.14)
    } else {
        Color::TRANSPARENT
    };

    let row_box = container(
        row![
            grip,
            icon_slot,
            text(tool_label(tool))
                .size(ui.tokens.text.body)
                .color(ui.palette.text_primary.to_iced())
                .width(Length::Fill),
            segmented_control(ui, &choices, &current, move |placement| {
                Message::SetActionPlacement(tool, placement)
            }),
        ]
        .spacing(ui.tokens.spacing.sm)
        .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([ui.tokens.spacing.sm, ui.tokens.spacing.md]))
    .style(move |_| container::Style {
        background: Some(Background::Color(row_bg)),
        ..container::Style::default()
    });

    let changed = current != tool.default_placement();
    mouse_area(with_accent_bar(ui, changed, row_box.into()))
        .on_enter(Message::MatrixDragOver(tool))
        .into()
}

fn floating_autohide_options(app: &KadrjApp) -> Vec<DropdownOption<u16>> {
    let current = app.config.ui_layout.floating_toolbar_autohide_secs;
    let mut opts = vec![
        DropdownOption::new(0u16, t!("settings.autohide_off")),
        DropdownOption::new(2u16, t!("settings.autohide_2s")),
        DropdownOption::new(3u16, t!("settings.autohide_3s")),
        DropdownOption::new(5u16, t!("settings.autohide_5s")),
        DropdownOption::new(10u16, t!("settings.autohide_10s")),
        DropdownOption::new(15u16, t!("settings.autohide_15s")),
    ];
    if !opts.iter().any(|opt| opt.value == current) {
        let label = match app.config.resolved_language() {
            kadrj_platform::ResolvedLanguage::Ru => format!("Через {current} с"),
            kadrj_platform::ResolvedLanguage::En => format!("After {current} s"),
        };
        opts.push(DropdownOption::new(current, label));
        opts.sort_by_key(|opt| opt.value);
    }
    opts
}

fn view_floating_toolbar_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let layout = &app.config.ui_layout;
    let mut rows = vec![setting_row_item(
        ui,
        Some(IconName::GripVertical),
        t!("matrix.floating_toggle"),
        Some(t!("matrix.floating_note").into_owned()),
        layout.floating_toolbar_enabled != def.ui_layout.floating_toolbar_enabled,
        toggle_switch(
            ui,
            layout.floating_toolbar_enabled,
            Some(Message::ToggleFloatingToolbar),
        ),
    )];

    if layout.floating_toolbar_enabled {
        let orient_opts = [
            SegmentedOption::new(
                FloatingBarOrientation::Horizontal,
                t!("settings.orient_horizontal"),
            ),
            SegmentedOption::new(
                FloatingBarOrientation::Vertical,
                t!("settings.orient_vertical"),
            ),
        ];
        let pos_desc = match layout.floating_toolbar_rel {
            Some((rx, ry)) => {
                format!(
                    "{}: {}% × {}%",
                    t!("settings.floating_pos_custom"),
                    rx / 10,
                    ry / 10,
                )
            }
            None => t!("settings.floating_pos_default").into_owned(),
        };
        rows.extend([
            setting_row_item(
                ui,
                Some(IconName::LayoutOrientation),
                t!("settings.floating_orient"),
                None,
                layout.floating_toolbar_orientation != def.ui_layout.floating_toolbar_orientation,
                segmented_control(
                    ui,
                    &orient_opts,
                    &layout.floating_toolbar_orientation,
                    Message::SetFloatingOrientation,
                ),
            ),
            setting_row_item(
                ui,
                None,
                t!("settings.floating_show_orient"),
                Some(t!("settings.floating_show_orient_desc").into_owned()),
                layout.floating_toolbar_show_orient != def.ui_layout.floating_toolbar_show_orient,
                toggle_switch(
                    ui,
                    layout.floating_toolbar_show_orient,
                    Some(Message::ToggleFloatingShowOrient),
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::Settings),
                t!("settings.floating_show_settings"),
                Some(t!("settings.floating_show_settings_desc").into_owned()),
                layout.floating_toolbar_show_settings
                    != def.ui_layout.floating_toolbar_show_settings,
                toggle_switch(
                    ui,
                    layout.floating_toolbar_show_settings,
                    Some(Message::ToggleFloatingShowSettings),
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::Moon),
                t!("settings.floating_autohide"),
                Some(t!("settings.floating_autohide_desc").into_owned()),
                layout.floating_toolbar_autohide_secs
                    != def.ui_layout.floating_toolbar_autohide_secs,
                dropdown(
                    ui,
                    floating_autohide_options(app),
                    Some(&layout.floating_toolbar_autohide_secs),
                    Length::Fixed(ui.tokens.scaled(190.0)),
                    Message::SetFloatingAutohideSecs,
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::Refresh),
                t!("settings.floating_pos"),
                Some(pos_desc),
                layout.floating_toolbar_rel.is_some(),
                action_button(
                    ui,
                    t!("settings.floating_pos_reset"),
                    Some(IconName::Refresh),
                    ButtonTone::Secondary,
                    layout
                        .floating_toolbar_rel
                        .map(|_| Message::ResetFloatingToolbarPosition),
                ),
            ),
        ]);
    }

    settings_group(ui, Some(t!("settings.group_floating").into_owned()), rows)
}

#[must_use]
pub fn view_actions_section<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let def = KadrjConfig::default();
    let layout = &app.config.ui_layout;

    let edit_pos_opts = [
        SegmentedOption::new(EditPanelPosition::Right, t!("settings.edit_panel_right")),
        SegmentedOption::new(EditPanelPosition::Bottom, t!("settings.edit_panel_bottom")),
        SegmentedOption::new(EditPanelPosition::Top, t!("settings.edit_panel_top")),
    ];
    let edit_panel_group = settings_group(
        ui,
        Some(t!("settings.group_edit_panel").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::Crop),
                t!("settings.edit_panel_position"),
                Some(t!("settings.edit_panel_position_desc").into_owned()),
                layout.edit_panel_position != def.ui_layout.edit_panel_position,
                segmented_control(
                    ui,
                    &edit_pos_opts,
                    &layout.edit_panel_position,
                    Message::SetEditPanelPosition,
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::Refresh),
                t!("settings.keep_edit_mode_on_switch"),
                Some(t!("settings.keep_edit_mode_on_switch_desc").into_owned()),
                layout.keep_edit_mode_on_file_switch != def.ui_layout.keep_edit_mode_on_file_switch,
                toggle_switch(
                    ui,
                    layout.keep_edit_mode_on_file_switch,
                    Some(Message::ToggleKeepEditModeOnFileSwitch),
                ),
            ),
        ],
    );

    let file_actions_group = settings_group(
        ui,
        Some(t!("settings.group_file_actions").into_owned()),
        vec![setting_row_item(
            ui,
            Some(IconName::Trash),
            t!("settings.confirm_delete"),
            Some(t!("settings.confirm_delete_desc").into_owned()),
            app.config.viewer.confirm_delete_to_trash != def.viewer.confirm_delete_to_trash,
            toggle_switch(
                ui,
                app.config.viewer.confirm_delete_to_trash,
                Some(Message::ToggleConfirmDeleteToTrash),
            ),
        )],
    );

    let rows: Vec<Element<'a, Message>> = ordered_tool_actions(layout)
        .into_iter()
        .map(|tool| view_action_matrix_row(app, ui, tool))
        .collect();

    let matrix_group = settings_group(
        ui,
        Some(t!("settings.group_actions_matrix").into_owned()),
        rows,
    );

    column![
        view_page_header(app, ui),
        edit_panel_group,
        file_actions_group,
        view_floating_toolbar_group(app, &def, ui),
        text(t!("matrix.drag_hint").into_owned())
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_muted.to_iced()),
        matrix_group,
    ]
    .spacing(ui.tokens.spacing.lg)
    .width(Length::Fill)
    .into()
}

fn view_percent_slider<'a>(
    ui: &UiTheme,
    value: u8,
    on_change: fn(u8) -> Message,
) -> Element<'a, Message> {
    row![
        container(ui_slider(ui, 1u8..=100u8, value, 1u8, on_change))
            .width(Length::Fixed(ui.tokens.scaled(160.0))),
        text(format!("{value}%"))
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.tabular)
            .color(ui.palette.text_secondary.to_iced())
            .width(Length::Fixed(ui.tokens.scaled(42.0)))
            .align_x(Horizontal::Right),
    ]
    .spacing(ui.tokens.spacing.sm)
    .align_y(Vertical::Center)
    .into()
}

fn view_compression_doc_to_images_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let resizer = &app.config.resizer;
    let export_dpi_input = row![
        text_field(
            ui,
            "200",
            &app.settings_pdf_export_dpi,
            Length::Fixed(ui.tokens.scaled(74.0)),
            ui.tokens.fonts.tabular,
            Message::SetResizerPdfExportDpi,
        ),
        text("DPI")
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_muted.to_iced()),
    ]
    .spacing(ui.tokens.spacing.xs)
    .align_y(Vertical::Center);
    settings_group(
        ui,
        Some(t!("settings.group_doc_to_images").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::Sliders),
                t!("settings.export_pdf_dpi"),
                Some(t!("settings.export_pdf_dpi_desc").into_owned()),
                resizer.pdf_export_dpi != def.resizer.pdf_export_dpi,
                export_dpi_input,
            ),
            setting_row_item(
                ui,
                Some(IconName::FolderOpen),
                t!("settings.pdf_multipage_folder"),
                Some(t!("settings.pdf_multipage_folder_desc").into_owned()),
                resizer.pdf_multipage_folder != def.resizer.pdf_multipage_folder,
                toggle_switch(
                    ui,
                    resizer.pdf_multipage_folder,
                    Some(Message::ToggleResizerPdfMultipageFolder),
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::Trash),
                t!("settings.delete_pdf_originals"),
                Some(t!("settings.delete_pdf_originals_desc").into_owned()),
                resizer.delete_pdf_originals != def.resizer.delete_pdf_originals,
                toggle_switch(
                    ui,
                    resizer.delete_pdf_originals,
                    Some(Message::ToggleResizerDeletePdfOriginals),
                ),
            ),
        ],
    )
}

fn view_compression_images_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let resizer = &app.config.resizer;
    let fmt_opts = [
        SegmentedOption::new(ResizerFormat::Jpg, "JPG"),
        SegmentedOption::new(ResizerFormat::Png, "PNG"),
        SegmentedOption::new(ResizerFormat::Webp, "WebP"),
        SegmentedOption::new(ResizerFormat::Avif, "AVIF"),
    ];
    let mode_opts = [
        SegmentedOption::new(ResizerResizeMode::Width, t!("edit.resize_by_width"))
            .with_icon(IconName::ArrowsHorizontal),
        SegmentedOption::new(ResizerResizeMode::Height, t!("edit.resize_by_height"))
            .with_icon(IconName::ArrowsVertical),
    ];
    let size_control = row![
        text_field(
            ui,
            "1024",
            &app.settings_resizer_width,
            Length::Fixed(ui.tokens.scaled(88.0)),
            ui.tokens.fonts.tabular,
            Message::SetResizerTargetWidth,
        ),
        text(t!("edit.unit_px").into_owned())
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_muted.to_iced()),
    ]
    .spacing(ui.tokens.spacing.xs)
    .align_y(Vertical::Center);

    let quality_control = view_percent_slider(ui, resizer.quality, Message::SetResizerQuality);

    let rows = vec![
        setting_row_item(
            ui,
            Some(IconName::Image),
            t!("settings.compress_format"),
            Some(t!("settings.compress_format_desc").into_owned()),
            resizer.format != def.resizer.format,
            segmented_control(ui, &fmt_opts, &resizer.format, Message::SetResizerFormat),
        ),
        setting_row_item(
            ui,
            Some(IconName::Resize),
            t!("settings.compress_resize_mode"),
            Some(t!("settings.compress_resize_mode_desc").into_owned()),
            resizer.resize_mode != def.resizer.resize_mode,
            segmented_control(
                ui,
                &mode_opts,
                &resizer.resize_mode,
                Message::SetResizerResizeMode,
            ),
        ),
        setting_row_item(
            ui,
            None,
            t!("settings.compress_target_size"),
            Some(t!("settings.compress_target_size_desc").into_owned()),
            resizer.target_width != def.resizer.target_width,
            size_control,
        ),
        setting_row_item(
            ui,
            Some(IconName::Sliders),
            t!("settings.compress_quality"),
            Some(t!("settings.compress_quality_desc").into_owned()),
            resizer.quality != def.resizer.quality,
            quality_control,
        ),
        setting_row_item(
            ui,
            None,
            t!("edit.resize_no_upscale"),
            Some(t!("settings.compress_no_upscale_desc").into_owned()),
            resizer.no_upscale != def.resizer.no_upscale,
            toggle_switch(
                ui,
                resizer.no_upscale,
                Some(Message::ToggleResizerNoUpscale),
            ),
        ),
        setting_row_item(
            ui,
            Some(IconName::Save),
            t!("compress.replace_original"),
            Some(t!("settings.compress_replace_desc").into_owned()),
            resizer.delete_originals != def.resizer.delete_originals,
            toggle_switch(
                ui,
                resizer.delete_originals,
                Some(Message::ToggleResizerDeleteOriginals),
            ),
        ),
    ];
    settings_group(
        ui,
        Some(t!("settings.group_compress_images").into_owned()),
        rows,
    )
}

fn view_compression_pdf_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let resizer = &app.config.resizer;
    let dpi_input = row![
        text_field(
            ui,
            "144",
            &app.settings_pdf_dpi,
            Length::Fixed(ui.tokens.scaled(74.0)),
            ui.tokens.fonts.tabular,
            Message::SetResizerPdfDpi,
        ),
        text("DPI")
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_muted.to_iced()),
    ]
    .spacing(ui.tokens.spacing.xs)
    .align_y(Vertical::Center);

    let quality_slider = view_percent_slider(
        ui,
        resizer.pdf_compress_quality,
        Message::SetResizerPdfQuality,
    );

    settings_group(
        ui,
        Some(t!("settings.group_compress_pdf").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::FilePdf),
                t!("settings.compress_pdf_dpi"),
                Some(t!("settings.compress_pdf_dpi_desc").into_owned()),
                resizer.pdf_compress_dpi != def.resizer.pdf_compress_dpi,
                dpi_input,
            ),
            setting_row_item(
                ui,
                Some(IconName::Sliders),
                t!("settings.compress_pdf_quality"),
                Some(t!("settings.compress_pdf_quality_desc").into_owned()),
                resizer.pdf_compress_quality != def.resizer.pdf_compress_quality,
                quality_slider,
            ),
            setting_row_item(
                ui,
                Some(IconName::Save),
                t!("settings.compress_pdf_replace"),
                Some(t!("settings.compress_pdf_replace_desc").into_owned()),
                resizer.pdf_compress_replace != def.resizer.pdf_compress_replace,
                toggle_switch(
                    ui,
                    resizer.pdf_compress_replace,
                    Some(Message::ToggleResizerPdfReplace),
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::FilePdf),
                t!("settings.enable_tiff_to_pdf"),
                Some(t!("settings.enable_tiff_to_pdf_desc").into_owned()),
                resizer.enable_tiff_to_pdf != def.resizer.enable_tiff_to_pdf,
                toggle_switch(
                    ui,
                    resizer.enable_tiff_to_pdf,
                    Some(Message::ToggleResizerEnableTiffToPdf),
                ),
            ),
        ],
    )
}

fn view_compression_images_to_pdf_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let resizer = &app.config.resizer;
    settings_group(
        ui,
        Some(t!("settings.group_images_to_pdf").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::FilePdf),
                t!("settings.images_to_pdf_enable"),
                Some(t!("settings.images_to_pdf_enable_desc").into_owned()),
                resizer.enable_images_to_pdf != def.resizer.enable_images_to_pdf,
                toggle_switch(
                    ui,
                    resizer.enable_images_to_pdf,
                    Some(Message::ToggleResizerEnableImagesToPdf),
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::Image),
                t!("settings.images_to_pdf_use_originals"),
                Some(t!("settings.images_to_pdf_use_originals_desc").into_owned()),
                resizer.images_to_pdf_use_originals != def.resizer.images_to_pdf_use_originals,
                toggle_switch(
                    ui,
                    resizer.images_to_pdf_use_originals,
                    Some(Message::ToggleResizerImagesToPdfUseOriginals),
                ),
            ),
        ],
    )
}

fn view_compression_docs_to_pdf_stub_group<'a>(ui: &UiTheme) -> Element<'a, Message> {
    let badge_bg = ui.palette.surface_sunken.to_iced();
    let badge_border = ui.palette.border.to_iced();
    let badge_radius = ui.tokens.radius.sm;
    let badge = container(
        text(t!("settings.planned_badge_v091").into_owned())
            .size(ui.tokens.text.micro)
            .font(ui.tokens.fonts.mono)
            .color(ui.palette.text_muted.to_iced()),
    )
    .padding(Padding::from([2.0, 7.0]))
    .style(move |_| container::Style {
        background: Some(Background::Color(badge_bg)),
        border: Border {
            color: badge_border,
            width: 1.0,
            radius: badge_radius.into(),
        },
        ..container::Style::default()
    });
    let control = row![badge, toggle_switch(ui, false, None)]
        .spacing(ui.tokens.spacing.sm)
        .align_y(Vertical::Center);
    settings_group(
        ui,
        Some(t!("settings.group_docs_to_pdf").into_owned()),
        vec![setting_row_item(
            ui,
            Some(IconName::FilePdf),
            t!("settings.docs_to_pdf_planned"),
            Some(t!("settings.docs_to_pdf_planned_desc").into_owned()),
            false,
            control,
        )],
    )
}

#[must_use]
pub fn view_compression_section<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let def = KadrjConfig::default();
    let changed = changed_count_for_tab(&app.config, SettingsTab::Compression);
    let reset_group = settings_group(
        ui,
        None,
        vec![setting_row_item(
            ui,
            Some(IconName::Refresh),
            t!("settings.compress_reset"),
            Some(t!("settings.compress_reset_desc").into_owned()),
            false,
            action_button(
                ui,
                t!("settings.compress_reset_btn"),
                Some(IconName::Refresh),
                ButtonTone::Secondary,
                (changed > 0).then_some(Message::ResetSettingsTab(SettingsTab::Compression)),
            ),
        )],
    );
    column![
        view_page_header(app, ui),
        view_compression_images_group(app, &def, ui),
        view_compression_images_to_pdf_group(app, &def, ui),
        view_compression_pdf_group(app, &def, ui),
        view_compression_doc_to_images_group(app, &def, ui),
        view_compression_docs_to_pdf_stub_group(ui),
        reset_group,
    ]
    .spacing(ui.tokens.spacing.lg)
    .width(Length::Fill)
    .into()
}

fn wheel_options() -> Vec<DropdownOption<WheelAction>> {
    vec![
        DropdownOption::new(WheelAction::Zoom, t!("settings.wheel_zoom")),
        DropdownOption::new(WheelAction::Navigate, t!("settings.wheel_navigate")),
        DropdownOption::new(WheelAction::Scroll, t!("settings.wheel_scroll")),
    ]
}

fn view_wheel_image_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let viewer = &app.config.viewer;
    let width = Length::Fixed(ui.tokens.scaled(220.0));
    settings_group(
        ui,
        Some(t!("settings.group_wheel_image").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::Image),
                t!("settings.wheel_plain"),
                None,
                viewer.wheel_image != def.viewer.wheel_image,
                dropdown(
                    ui,
                    wheel_options(),
                    Some(&viewer.wheel_image),
                    width,
                    Message::SetWheelImage,
                ),
            ),
            setting_row_item(
                ui,
                None,
                t!("settings.wheel_ctrl"),
                None,
                viewer.ctrl_wheel_image != def.viewer.ctrl_wheel_image,
                dropdown(
                    ui,
                    wheel_options(),
                    Some(&viewer.ctrl_wheel_image),
                    width,
                    Message::SetCtrlWheelImage,
                ),
            ),
        ],
    )
}

fn view_wheel_pdf_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let viewer = &app.config.viewer;
    let width = Length::Fixed(ui.tokens.scaled(220.0));
    settings_group(
        ui,
        Some(t!("settings.group_wheel_pdf").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::FilePdf),
                t!("settings.wheel_plain"),
                None,
                viewer.wheel_pdf != def.viewer.wheel_pdf,
                dropdown(
                    ui,
                    wheel_options(),
                    Some(&viewer.wheel_pdf),
                    width,
                    Message::SetWheelPdf,
                ),
            ),
            setting_row_item(
                ui,
                None,
                t!("settings.wheel_ctrl"),
                None,
                viewer.ctrl_wheel_pdf != def.viewer.ctrl_wheel_pdf,
                dropdown(
                    ui,
                    wheel_options(),
                    Some(&viewer.ctrl_wheel_pdf),
                    width,
                    Message::SetCtrlWheelPdf,
                ),
            ),
        ],
    )
}

fn view_fullscreen_mouse_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let viewer = &app.config.viewer;
    let opts = vec![
        DropdownOption::new(FullscreenClickNav::Off, t!("settings.fs_click_off")),
        DropdownOption::new(
            FullscreenClickNav::ScreenHalves,
            t!("settings.fs_click_halves"),
        ),
        DropdownOption::new(
            FullscreenClickNav::LeftNextRightPrev,
            t!("settings.fs_click_lr"),
        ),
        DropdownOption::new(
            FullscreenClickNav::LeftNextOnly,
            t!("settings.fs_click_left_next"),
        ),
    ];
    settings_group(
        ui,
        Some(t!("settings.group_fs_mouse").into_owned()),
        vec![setting_row_item(
            ui,
            Some(IconName::Fullscreen),
            t!("settings.fs_click_nav"),
            Some(t!("settings.fs_click_nav_desc").into_owned()),
            viewer.fullscreen_click_nav != def.viewer.fullscreen_click_nav,
            dropdown(
                ui,
                opts,
                Some(&viewer.fullscreen_click_nav),
                Length::Fixed(ui.tokens.scaled(260.0)),
                Message::SetFullscreenClickNav,
            ),
        )],
    )
}

const fn action_label_key(action: ActionId) -> &'static str {
    match action {
        ActionId::NextItem => "keyact.next_item",
        ActionId::PrevItem => "keyact.prev_item",
        ActionId::NextFile => "keyact.next_file",
        ActionId::PrevFile => "keyact.prev_file",
        ActionId::FirstItem => "keyact.first_item",
        ActionId::LastItem => "keyact.last_item",
        ActionId::ZoomIn => "keyact.zoom_in",
        ActionId::ZoomOut => "keyact.zoom_out",
        ActionId::ZoomResetFit => "keyact.zoom_reset_fit",
        ActionId::ZoomActual100 => "keyact.zoom_actual_100",
        ActionId::ZoomFitWidth => "keyact.zoom_fit_width",
        ActionId::PanDrag => "keyact.pan_drag",
        ActionId::ScrollUp => "keyact.scroll_up",
        ActionId::ScrollDown => "keyact.scroll_down",
        ActionId::ScrollLeft => "keyact.scroll_left",
        ActionId::ScrollRight => "keyact.scroll_right",
        ActionId::ContextMenu => "keyact.context_menu",
        ActionId::CycleBackdrop => "keyact.cycle_backdrop",
        ActionId::ToggleFilmstrip => "keyact.toggle_filmstrip",
        ActionId::ToggleProperties => "keyact.toggle_properties",
        ActionId::ToggleFullscreen => "keyact.toggle_fullscreen",
        ActionId::ToggleAlwaysOnTop => "keyact.toggle_always_on_top",
        ActionId::ToggleSlideshow => "keyact.toggle_slideshow",
        ActionId::ToggleAnimationPause => "keyact.toggle_animation_pause",
        ActionId::OpenFile => "keyact.open_file",
        ActionId::CopyImage => "keyact.copy_image",
        ActionId::PasteImage => "keyact.paste_image",
        ActionId::Undo => "keyact.undo",
        ActionId::Redo => "keyact.redo",
        ActionId::Save => "keyact.save",
        ActionId::SaveAs => "keyact.save_as",
        ActionId::DeleteToTrash => "keyact.delete_to_trash",
        ActionId::OpenSettings => "keyact.open_settings",
        ActionId::EscapeOrExit => "keyact.escape_or_exit",
    }
}

const fn format_mouse_button(btn: MouseButton) -> &'static str {
    match btn {
        MouseButton::Left => "LMB",
        MouseButton::Right => "RMB",
        MouseButton::Middle => "MMB",
        MouseButton::Back => "Back",
        MouseButton::Forward => "Forward",
    }
}

fn format_mouse_input(input: MouseInput) -> String {
    match input {
        MouseInput::Click(btn) => format_mouse_button(btn).to_string(),
        MouseInput::DoubleClick(btn) => format!("2× {}", format_mouse_button(btn)),
        MouseInput::Drag(btn) => format!("Drag {}", format_mouse_button(btn)),
        MouseInput::WheelUp => "Wheel ↑".to_string(),
        MouseInput::WheelDown => "Wheel ↓".to_string(),
        MouseInput::WheelLeft => "Wheel ←".to_string(),
        MouseInput::WheelRight => "Wheel →".to_string(),
        MouseInput::ChordWheelUp(btn) => format!("{} + Wheel ↑", format_mouse_button(btn)),
        MouseInput::ChordWheelDown(btn) => format!("{} + Wheel ↓", format_mouse_button(btn)),
        MouseInput::SpaceLeftDrag => "Space + Drag LMB".to_string(),
    }
}

fn format_physical_key(key: PhysicalKey) -> &'static str {
    match key {
        PhysicalKey::ArrowLeft => "←",
        PhysicalKey::ArrowRight => "→",
        PhysicalKey::ArrowUp => "↑",
        PhysicalKey::ArrowDown => "↓",
        PhysicalKey::Minus => "−",
        PhysicalKey::Equal => "+",
        PhysicalKey::Comma => ",",
        PhysicalKey::Period => ".",
        PhysicalKey::NumpadAdd => "Num +",
        PhysicalKey::NumpadSubtract => "Num −",
        PhysicalKey::Numpad0 => "Num 0",
        other => {
            let raw = other.as_str();
            raw.strip_prefix("Key")
                .or_else(|| raw.strip_prefix("Digit"))
                .unwrap_or(raw)
        }
    }
}

#[must_use]
pub(crate) fn format_binding_display(binding: Binding) -> String {
    let mut out = String::new();
    if binding.modifiers.ctrl {
        out.push_str("Ctrl+");
    }
    if binding.modifiers.shift {
        out.push_str("Shift+");
    }
    if binding.modifiers.alt {
        out.push_str("Alt+");
    }
    match binding.trigger {
        InputTrigger::Key(key) => out.push_str(format_physical_key(key)),
        InputTrigger::Mouse(mouse) => out.push_str(&format_mouse_input(mouse)),
    }
    out
}

fn binding_badge<'a>(ui: &UiTheme, label: String) -> Element<'a, Message> {
    let bg = ui.palette.surface_sunken.to_iced();
    let border_col = ui.palette.border_strong.to_iced();
    let radius = ui.tokens.radius.xs;
    container(
        text(label)
            .size(ui.tokens.text.micro)
            .font(ui.tokens.fonts.mono)
            .color(ui.palette.text_primary.to_iced()),
    )
    .padding(Padding::from([3.0, 7.0]))
    .style(move |_| container::Style {
        background: Some(Background::Color(bg)),
        border: Border {
            color: border_col,
            width: 1.0,
            radius: radius.into(),
        },
        ..container::Style::default()
    })
    .into()
}

fn effective_action_bindings(app: &KadrjApp, action: ActionId) -> &[Binding] {
    let ordinary = app.keymap.bindings(BindingScope::Ordinary, action);
    if !ordinary.is_empty() {
        return ordinary;
    }
    if action == ActionId::ToggleSlideshow {
        return app
            .keymap
            .bindings(BindingScope::Contextual(InputMode::Fullscreen), action);
    }
    ordinary
}

fn view_keymap_row<'a>(app: &'a KadrjApp, ui: &UiTheme, action: ActionId) -> Element<'a, Message> {
    let bindings = effective_action_bindings(app, action);
    let badges: Element<'a, Message> = if bindings.is_empty() {
        text(t!("settings.keymap_unbound").into_owned())
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_muted.to_iced())
            .into()
    } else {
        let mut list = Row::new().spacing(ui.tokens.spacing.xs);
        for &binding in bindings {
            list = list.push(binding_badge(ui, format_binding_display(binding)));
        }
        list.into()
    };

    container(
        row![
            text(t!(action_label_key(action)).into_owned())
                .size(ui.tokens.text.body)
                .color(ui.palette.text_primary.to_iced())
                .width(Length::Fill),
            badges,
        ]
        .spacing(ui.tokens.spacing.md)
        .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([ui.tokens.spacing.sm, ui.tokens.spacing.lg]))
    .into()
}

#[must_use]
pub fn view_input_section<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let def = KadrjConfig::default();
    let preset_opts = vec![
        DropdownOption::new(KeymapPreset::Kadrj, t!("settings.preset_kadrj")),
        DropdownOption::new(KeymapPreset::PicView, t!("settings.preset_picview")),
    ];
    let preset_controls = row![
        dropdown(
            ui,
            preset_opts,
            Some(&app.config.keymap.preset),
            Length::Fixed(ui.tokens.scaled(190.0)),
            Message::SetKeymapPreset,
        ),
        action_button(
            ui,
            t!("settings.keymap_reset"),
            Some(IconName::Refresh),
            ButtonTone::Secondary,
            (app.config.keymap != def.keymap).then_some(Message::ResetKeymapDefaults),
        ),
    ]
    .spacing(ui.tokens.spacing.sm)
    .align_y(Vertical::Center);

    let table_header = container(
        row![
            text(t!("settings.keymap_action").into_owned())
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.semibold)
                .color(ui.palette.text_muted.to_iced())
                .width(Length::Fill),
            text(t!("settings.keymap_bindings").into_owned())
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.semibold)
                .color(ui.palette.text_muted.to_iced()),
        ]
        .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([ui.tokens.spacing.sm, ui.tokens.spacing.lg]));

    let mut keymap_rows = vec![
        setting_row_item(
            ui,
            Some(IconName::Monitor),
            t!("settings.keymap_preset"),
            Some(t!("settings.keymap_preset_desc").into_owned()),
            app.config.keymap != def.keymap,
            preset_controls,
        ),
        table_header.into(),
    ];
    for action in ActionId::all() {
        keymap_rows.push(view_keymap_row(app, ui, action));
    }

    column![
        view_page_header(app, ui),
        view_wheel_image_group(app, &def, ui),
        view_wheel_pdf_group(app, &def, ui),
        view_fullscreen_mouse_group(app, &def, ui),
        settings_group(
            ui,
            Some(t!("settings.group_keymap").into_owned()),
            keymap_rows,
        ),
    ]
    .spacing(ui.tokens.spacing.lg)
    .width(Length::Fill)
    .into()
}

fn view_about_hero<'a>(ui: &UiTheme) -> Element<'a, Message> {
    let accent = ui.palette.accent.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.16);
    let badge_side = ui.tokens.scaled(52.0);
    let badge_radius = ui.tokens.radius.lg;
    let app_badge = container(icon(IconName::Image, ui.tokens.scaled(26.0), accent))
        .width(Length::Fixed(badge_side))
        .height(Length::Fixed(badge_side))
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .style(move |_| container::Style {
            background: Some(Background::Color(accent_soft)),
            border: Border {
                color: accent,
                width: 1.0,
                radius: badge_radius.into(),
            },
            ..container::Style::default()
        });

    let version_line = format!(
        "{} {} · AGPL-3.0-only",
        t!("settings.about_version"),
        env!("CARGO_PKG_VERSION"),
    );
    let stack_line = format!(
        "{}: {}",
        t!("settings.about_stack"),
        t!("settings.about_stack_val"),
    );
    let links_row = row![
        action_button(
            ui,
            t!("settings.about_source"),
            None,
            ButtonTone::Secondary,
            Some(Message::OpenExternalUrl(URL_GITHUB)),
        ),
        action_button(
            ui,
            t!("settings.about_gitverse"),
            None,
            ButtonTone::Secondary,
            Some(Message::OpenExternalUrl(URL_GITVERSE)),
        ),
        action_button(
            ui,
            t!("settings.about_licenses"),
            None,
            ButtonTone::Secondary,
            Some(Message::OpenExternalUrl(URL_LICENSES)),
        ),
    ]
    .spacing(ui.tokens.spacing.sm);

    card(
        ui,
        row![
            app_badge,
            column![
                text(t!("app.name").into_owned())
                    .size(ui.tokens.text.title)
                    .font(ui.tokens.fonts.semibold)
                    .color(ui.palette.text_primary.to_iced()),
                text(t!("about.desc").into_owned())
                    .size(ui.tokens.text.body)
                    .color(ui.palette.text_secondary.to_iced()),
                text(version_line)
                    .size(ui.tokens.text.caption)
                    .font(ui.tokens.fonts.mono)
                    .color(ui.palette.text_muted.to_iced()),
                text(t!("about.license").into_owned())
                    .size(ui.tokens.text.caption)
                    .color(ui.palette.text_muted.to_iced()),
                text(stack_line)
                    .size(ui.tokens.text.micro)
                    .font(ui.tokens.fonts.mono)
                    .color(ui.palette.text_muted.to_iced()),
                Space::new().height(Length::Fixed(ui.tokens.spacing.xs)),
                links_row,
            ]
            .spacing(ui.tokens.spacing.xs)
            .width(Length::Fill),
        ]
        .spacing(ui.tokens.spacing.lg)
        .align_y(Vertical::Top),
    )
}

#[must_use]
pub fn view_about_section<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let cfg_path_str = KadrjConfig::config_path().display().to_string();
    let total_changed = total_changed_count(&app.config);
    let files_group = settings_group(
        ui,
        Some(t!("settings.about_group_files").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::FolderOpen),
                t!("settings.about_config_file"),
                Some(cfg_path_str),
                false,
                action_button(
                    ui,
                    t!("settings.about_open_config_dir"),
                    None,
                    ButtonTone::Secondary,
                    Some(Message::OpenConfigFolder),
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::Refresh),
                t!("settings.reset_all"),
                Some(format!(
                    "{}: {total_changed}",
                    t!("settings.reset_all_desc")
                )),
                false,
                action_button(
                    ui,
                    t!("settings.reset_all_btn"),
                    None,
                    ButtonTone::Danger,
                    Some(Message::OpenResetAllConfirm),
                ),
            ),
        ],
    );

    column![view_page_header(app, ui), view_about_hero(ui), files_group]
        .spacing(ui.tokens.spacing.lg)
        .width(Length::Fill)
        .into()
}

#[cfg(test)]
mod tests {
    use kadrj_viewer::{Binding, Modifiers, MouseButton, MouseInput, PhysicalKey};

    use super::{format_binding_display, parse_hex_accent};

    #[test]
    fn parse_hex_accent_normalizes_valid_hex_and_rejects_partial_input() {
        assert_eq!(parse_hex_accent("#edb814"), Some("#EDB814".to_string()));
        assert_eq!(parse_hex_accent("2d72e8"), Some("#2D72E8".to_string()));
        assert_eq!(parse_hex_accent("#EDB8"), None);
        assert_eq!(parse_hex_accent("#ZZZZZZ"), None);
    }

    #[test]
    fn format_binding_display_renders_keys_modifiers_and_mouse_chords() {
        assert_eq!(
            format_binding_display(Binding::key_with(Modifiers::CTRL, PhysicalKey::KeyO)),
            "Ctrl+O"
        );
        assert_eq!(
            format_binding_display(Binding::key(PhysicalKey::ArrowRight)),
            "→"
        );
        assert_eq!(
            format_binding_display(Binding::mouse(MouseInput::ChordWheelUp(MouseButton::Right))),
            "RMB + Wheel ↑"
        );
    }
}
