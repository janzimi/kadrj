//! Settings page section for `Notifications` (`v0.3.7`).

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Space, column, container, row, text};
use iced::{Element, Length, Padding};
use kadrj_platform::{
    AppNotificationMode, KadrjConfig, MAX_TOAST_DURATION_SECS, MIN_TOAST_DURATION_SECS,
    NotificationCategory, ResolvedLanguage, ToastCardPreset, ToastPosition, ToastSize,
    ToastTextSize, ToastTextStyle, ToastTextWrap, native_toast_position_supported,
};
use kadrj_ui::{
    ButtonTone, DropdownOption, IconName, SegmentedOption, UiTheme, action_button, dropdown, icon,
    numeric_stepper, segmented_control, setting_row_item, settings_group, toggle_switch,
};
use rust_i18n::t;

use crate::app::{KadrjApp, Message};
use crate::notifications::{category_desc_key, category_icon, category_title_key};
use crate::settings_view::view_page_header;

fn position_options() -> Vec<DropdownOption<ToastPosition>> {
    vec![
        DropdownOption::new(ToastPosition::TopLeft, t!("notif.pos_top_left")),
        DropdownOption::new(ToastPosition::TopCenter, t!("notif.pos_top_center")),
        DropdownOption::new(ToastPosition::TopRight, t!("notif.pos_top_right")),
        DropdownOption::new(ToastPosition::BottomLeft, t!("notif.pos_bottom_left")),
        DropdownOption::new(ToastPosition::BottomCenter, t!("notif.pos_bottom_center")),
        DropdownOption::new(ToastPosition::BottomRight, t!("notif.pos_bottom_right")),
    ]
}

fn preview_category_options() -> Vec<DropdownOption<NotificationCategory>> {
    NotificationCategory::ALL
        .iter()
        .map(|&cat| DropdownOption::new(cat, t!(category_title_key(cat))))
        .collect()
}

fn view_preview_row<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let notif = &app.config.notifications;
    let in_app_test_msg =
        (notif.app_mode == AppNotificationMode::InApp).then_some(Message::TestInAppToast);
    let icon_slot = container(icon(
        IconName::Play,
        ui.tokens.control.icon_md,
        ui.palette.text_secondary.to_iced(),
    ))
    .width(Length::Fixed(ui.tokens.scaled(22.0)))
    .align_x(Horizontal::Center)
    .align_y(Vertical::Center);
    let labels = column![
        text(t!("settings.notif_test_row").into_owned())
            .size(ui.tokens.text.body)
            .color(ui.palette.text_primary.to_iced()),
        text(t!("settings.notif_test_row_desc").into_owned())
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_muted.to_iced()),
    ]
    .spacing(ui.tokens.spacing.xxs);
    let header = row![icon_slot, labels]
        .spacing(ui.tokens.spacing.md)
        .align_y(Vertical::Center)
        .width(Length::Fill);
    let buttons = row![
        action_button(
            ui,
            t!("settings.notif_test_in_app"),
            Some(IconName::Bell),
            ButtonTone::Secondary,
            in_app_test_msg,
        ),
        action_button(
            ui,
            t!("settings.notif_test_native"),
            Some(IconName::Monitor),
            ButtonTone::Secondary,
            Some(Message::TestNativeToast),
        ),
    ]
    .spacing(ui.tokens.spacing.xs)
    .align_y(Vertical::Center);
    let controls_row = row![
        dropdown(
            ui,
            preview_category_options(),
            Some(&app.settings_notif_preview_category),
            Length::Fixed(ui.tokens.scaled(265.0)),
            Message::SetNotifPreviewCategory,
        ),
        Space::new().width(Length::Fill),
        buttons,
    ]
    .spacing(ui.tokens.spacing.sm)
    .align_y(Vertical::Center)
    .width(Length::Fill);
    let controls_indented = container(controls_row)
        .width(Length::Fill)
        .padding(Padding {
            left: ui.tokens.scaled(22.0) + ui.tokens.spacing.md,
            ..Padding::ZERO
        });
    container(
        column![header, controls_indented]
            .spacing(ui.tokens.spacing.sm)
            .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding(ui.tokens.control.row_padding)
    .into()
}

fn view_modes_and_preview_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let notif = &app.config.notifications;
    let mode_opts = [
        SegmentedOption::new(AppNotificationMode::Off, t!("notif.mode_off")),
        SegmentedOption::new(AppNotificationMode::InApp, t!("notif.mode_in_app")),
        SegmentedOption::new(AppNotificationMode::Os, t!("notif.mode_os")),
    ];
    let bg_locked = notif.native_bg_locked();
    let bg_desc = if bg_locked {
        t!("settings.notif_native_bg_locked_desc").into_owned()
    } else {
        t!("settings.notif_native_bg_desc").into_owned()
    };
    settings_group(
        ui,
        Some(t!("settings.group_notif_modes").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::Bell),
                t!("settings.notif_in_app"),
                Some(t!("settings.notif_in_app_desc").into_owned()),
                notif.app_mode != def.notifications.app_mode,
                segmented_control(ui, &mode_opts, &notif.app_mode, Message::SetNotifAppMode),
            ),
            setting_row_item(
                ui,
                Some(IconName::Monitor),
                t!("settings.notif_native_bg"),
                Some(bg_desc),
                !bg_locked
                    && notif.native_background_enabled
                        != def.notifications.native_background_enabled,
                toggle_switch(
                    ui,
                    notif.native_background_enabled,
                    (!bg_locked).then_some(Message::ToggleNotifNativeBackground),
                ),
            ),
            view_preview_row(app, ui),
        ],
    )
}

fn view_typography_rows<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Vec<Element<'a, Message>> {
    let notif = &app.config.notifications;
    let wrap_opts = [
        SegmentedOption::new(ToastTextWrap::Wrap, t!("notif.wrap_wrap")),
        SegmentedOption::new(ToastTextWrap::Truncate, t!("notif.wrap_truncate")),
    ];
    let text_size_opts = [
        SegmentedOption::new(ToastTextSize::Small, t!("notif.text_small")),
        SegmentedOption::new(ToastTextSize::Normal, t!("notif.text_normal")),
        SegmentedOption::new(ToastTextSize::Large, t!("notif.text_large")),
    ];
    let text_style_opts = [
        SegmentedOption::new(ToastTextStyle::Standard, t!("notif.style_standard")),
        SegmentedOption::new(ToastTextStyle::Bold, t!("notif.style_bold")),
        SegmentedOption::new(ToastTextStyle::Calm, t!("notif.style_calm")),
    ];
    vec![
        setting_row_item(
            ui,
            Some(IconName::Type),
            t!("settings.notif_text_wrap"),
            Some(t!("settings.notif_text_wrap_desc").into_owned()),
            notif.text_wrap != def.notifications.text_wrap,
            segmented_control(ui, &wrap_opts, &notif.text_wrap, Message::SetNotifTextWrap),
        ),
        setting_row_item(
            ui,
            Some(IconName::Type),
            t!("settings.notif_text_size"),
            Some(t!("settings.notif_text_size_desc").into_owned()),
            notif.text_size != def.notifications.text_size,
            segmented_control(
                ui,
                &text_size_opts,
                &notif.text_size,
                Message::SetNotifTextSize,
            ),
        ),
        setting_row_item(
            ui,
            Some(IconName::Type),
            t!("settings.notif_text_style"),
            Some(t!("settings.notif_text_style_desc").into_owned()),
            notif.text_style != def.notifications.text_style,
            segmented_control(
                ui,
                &text_style_opts,
                &notif.text_style,
                Message::SetNotifTextStyle,
            ),
        ),
    ]
}

fn view_position_rows<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Vec<Element<'a, Message>> {
    let notif = &app.config.notifications;
    let in_app_active = notif.app_mode == AppNotificationMode::InApp;
    let in_app_pos_row = if in_app_active {
        setting_row_item(
            ui,
            Some(IconName::FitScreen),
            t!("settings.notif_position"),
            Some(t!("settings.notif_position_desc").into_owned()),
            notif.position != def.notifications.position,
            dropdown(
                ui,
                position_options(),
                Some(&notif.position),
                Length::Fixed(ui.tokens.scaled(190.0)),
                Message::SetNotifPosition,
            ),
        )
    } else {
        setting_row_item(
            ui,
            Some(IconName::FitScreen),
            t!("settings.notif_position"),
            Some(t!("settings.notif_position_desc").into_owned()),
            false,
            action_button(
                ui,
                t!("notif.pos_in_app_disabled"),
                None,
                ButtonTone::Secondary,
                None,
            ),
        )
    };
    let native_pos_row = if native_toast_position_supported() {
        setting_row_item(
            ui,
            Some(IconName::Monitor),
            t!("settings.notif_native_position"),
            Some(t!("settings.notif_native_position_desc_win").into_owned()),
            notif.native_position != def.notifications.native_position,
            dropdown(
                ui,
                position_options(),
                Some(&notif.native_position),
                Length::Fixed(ui.tokens.scaled(190.0)),
                Message::SetNotifNativePosition,
            ),
        )
    } else {
        setting_row_item(
            ui,
            Some(IconName::Monitor),
            t!("settings.notif_native_position"),
            Some(t!("settings.notif_native_position_desc_linux").into_owned()),
            false,
            action_button(
                ui,
                t!("notif.pos_os_managed"),
                None,
                ButtonTone::Secondary,
                None,
            ),
        )
    };
    vec![in_app_pos_row, native_pos_row]
}

fn view_appearance_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let notif = &app.config.notifications;
    let size_opts = [
        SegmentedOption::new(ToastSize::Compact, t!("notif.size_compact")),
        SegmentedOption::new(ToastSize::Standard, t!("notif.size_standard")),
        SegmentedOption::new(ToastSize::Large, t!("notif.size_large")),
    ];
    let preset_opts = [
        SegmentedOption::new(ToastCardPreset::Full, t!("notif.preset_full")),
        SegmentedOption::new(ToastCardPreset::Compact, t!("notif.preset_compact")),
        SegmentedOption::new(ToastCardPreset::Minimal, t!("notif.preset_minimal")),
    ];
    let mut rows = view_position_rows(app, def, ui);
    rows.extend([
        setting_row_item(
            ui,
            Some(IconName::Resize),
            t!("settings.notif_size"),
            Some(t!("settings.notif_size_desc").into_owned()),
            notif.size != def.notifications.size,
            segmented_control(ui, &size_opts, &notif.size, Message::SetNotifSize),
        ),
        setting_row_item(
            ui,
            Some(IconName::LayoutOrientation),
            t!("settings.notif_card_preset"),
            Some(t!("settings.notif_card_preset_desc").into_owned()),
            notif.card_preset != def.notifications.card_preset,
            segmented_control(
                ui,
                &preset_opts,
                &notif.card_preset,
                Message::SetNotifCardPreset,
            ),
        ),
    ]);
    rows.extend(view_typography_rows(app, def, ui));
    rows.push(setting_row_item(
        ui,
        Some(IconName::Compress),
        t!("settings.notif_os_delta"),
        Some(t!("settings.notif_os_delta_desc").into_owned()),
        notif.os_context_menu_show_delta != def.notifications.os_context_menu_show_delta,
        toggle_switch(
            ui,
            notif.os_context_menu_show_delta,
            Some(Message::ToggleNotifOsShowDelta),
        ),
    ));
    settings_group(
        ui,
        Some(t!("settings.group_notif_appearance").into_owned()),
        rows,
    )
}

fn view_timing_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let notif = &app.config.notifications;
    let secs = notif.duration_secs;
    let unit = match app.config.resolved_language() {
        ResolvedLanguage::Ru => "с",
        ResolvedLanguage::En => "s",
    };
    settings_group(
        ui,
        Some(t!("settings.group_notif_timing").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::Sliders),
                t!("settings.notif_duration"),
                Some(t!("settings.notif_duration_desc").into_owned()),
                secs != def.notifications.duration_secs,
                numeric_stepper(
                    ui,
                    &app.settings_notif_duration,
                    Some(unit),
                    (secs > MIN_TOAST_DURATION_SECS)
                        .then(|| Message::SetNotifDurationSecs(secs - 1)),
                    (secs < MAX_TOAST_DURATION_SECS)
                        .then(|| Message::SetNotifDurationSecs(secs + 1)),
                    Message::SetNotifDurationInput,
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::Pause),
                t!("settings.notif_pause_hover"),
                Some(t!("settings.notif_pause_hover_desc").into_owned()),
                notif.pause_on_hover != def.notifications.pause_on_hover,
                toggle_switch(
                    ui,
                    notif.pause_on_hover,
                    Some(Message::ToggleNotifPauseOnHover),
                ),
            ),
        ],
    )
}

fn view_categories_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let notif = &app.config.notifications;
    let rows = NotificationCategory::ALL
        .iter()
        .map(|&cat| {
            let enabled = notif.is_category_enabled(cat);
            let changed = enabled != def.notifications.is_category_enabled(cat);
            setting_row_item(
                ui,
                Some(category_icon(cat)),
                t!(category_title_key(cat)),
                Some(t!(category_desc_key(cat)).into_owned()),
                changed,
                toggle_switch(ui, enabled, Some(Message::ToggleNotifCategory(cat))),
            )
        })
        .collect();
    settings_group(
        ui,
        Some(t!("settings.group_notif_categories").into_owned()),
        rows,
    )
}

fn view_os_menu_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let notif = &app.config.notifications;
    settings_group(
        ui,
        Some(t!("settings.group_notif_os_menu").into_owned()),
        vec![setting_row_item(
            ui,
            Some(IconName::FolderOpen),
            t!("settings.notif_os_menu"),
            Some(t!("settings.notif_os_menu_desc").into_owned()),
            notif.os_context_menu_enabled != def.notifications.os_context_menu_enabled,
            toggle_switch(
                ui,
                notif.os_context_menu_enabled,
                Some(Message::ToggleNotifOsContextMenu),
            ),
        )],
    )
}

#[must_use]
pub fn view_notifications_section<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let def = KadrjConfig::default();
    column![
        view_page_header(app, ui),
        view_modes_and_preview_group(app, &def, ui),
        view_appearance_group(app, &def, ui),
        view_timing_group(app, &def, ui),
        view_categories_group(app, &def, ui),
        view_os_menu_group(app, &def, ui),
    ]
    .spacing(ui.tokens.spacing.lg)
    .width(Length::Fill)
    .into()
}
