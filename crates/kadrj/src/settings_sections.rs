//! Settings page sections (`General`, `Appearance`, `Viewer`, `Sidebar`, `Actions`, `Compression`,
//! `Signatures`, `Notifications`, `Input`, `About`) styled with `kadrj-ui` widgets.

mod actions_compression;
mod input_about;
mod notifications;
mod signatures;
mod viewer_sidebar;

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Row, Space, button, column, container, row, stack, text};
use iced::{Background, Border, Element, Length, Padding};
use kadrj_platform::{
    AnnotateUnsavedBehavior, BackdropMode, BottomBarStyle, DarkVariant, FallbackSortField,
    FileNavBoundaryMode, KadrjConfig, LanguageMode, ThemePreference, UiShadowLevel,
    WindowBehaviorMode,
};
use kadrj_ui::{
    ACCENT_PRESETS, ButtonTone, DEFAULT_ACCENT, DropdownOption, IconName, SegmentedOption, Srgb,
    ThemePreviewMode, UiTheme, action_button, best_text_on_accent, custom_accent_swatch, dropdown,
    hue_strip, icon, numeric_stepper, segmented_control, setting_row_item, settings_group,
    text_field, theme_preview_card, toggle_switch, ui_slider,
};
use rust_i18n::t;

use crate::app::{KadrjApp, Message};
use crate::settings_view::{total_changed_count, view_page_header};

pub use self::actions_compression::{view_actions_section, view_compression_section};
pub use self::input_about::{view_about_section, view_input_section};
pub use self::notifications::view_notifications_section;
pub use self::signatures::view_signatures_section;
pub use self::viewer_sidebar::{view_sidebar_section, view_viewer_section};

const SCALE_PRESETS: &[u16] = &[80, 90, 95, 100, 105, 110, 115, 120, 125, 135, 150];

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
    let unsaved_opts = vec![
        DropdownOption::new(
            AnnotateUnsavedBehavior::Ask,
            t!("settings.annotate_unsaved_ask"),
        ),
        DropdownOption::new(
            AnnotateUnsavedBehavior::Save,
            t!("settings.annotate_unsaved_save"),
        ),
        DropdownOption::new(
            AnnotateUnsavedBehavior::SaveAs,
            t!("settings.annotate_unsaved_save_as"),
        ),
        DropdownOption::new(
            AnnotateUnsavedBehavior::Discard,
            t!("settings.annotate_unsaved_discard"),
        ),
    ];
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
                Some(IconName::Pen),
                t!("settings.annotate_unsaved"),
                Some(t!("settings.annotate_unsaved_desc").into_owned()),
                viewer.annotate_unsaved_behavior != def.viewer.annotate_unsaved_behavior,
                dropdown(
                    ui,
                    unsaved_opts,
                    Some(&viewer.annotate_unsaved_behavior),
                    Length::Fixed(ui.tokens.scaled(220.0)),
                    Message::SetAnnotateUnsavedBehavior,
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

#[cfg(test)]
mod tests {
    use super::parse_hex_accent;

    #[test]
    fn parse_hex_accent_normalizes_valid_hex_and_rejects_partial_input() {
        assert_eq!(parse_hex_accent("#edb814"), Some("#EDB814".to_string()));
        assert_eq!(parse_hex_accent("2d72e8"), Some("#2D72E8".to_string()));
        assert_eq!(parse_hex_accent("#EDB8"), None);
        assert_eq!(parse_hex_accent("#ZZZZZZ"), None);
    }
}
