//! `Signatures` settings section (`SignatureConfig`, local profile library, and planned `PFX`
//! / OS batch signing overview).

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{column, container, row, text};
use iced::{Element, Length};
use kadrj_platform::KadrjConfig;
use kadrj_ui::{
    ButtonTone, IconName, UiTheme, action_button, setting_row_item, settings_group, toggle_switch,
    ui_slider,
};
use rust_i18n::t;

use crate::app::{KadrjApp, Message};
use crate::settings_view::view_page_header;

#[must_use]
pub fn view_signatures_section<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let def = KadrjConfig::default();
    let sigs = &app.config.signatures;
    let def_sigs = &def.signatures;

    let width_pct = ((sigs.default_width_ratio * 100.0).round() as u8).clamp(10, 60);
    let def_width_pct = ((def_sigs.default_width_ratio * 100.0).round() as u8).clamp(10, 60);
    let width_control = row![
        container(ui_slider(
            ui,
            10u8..=60u8,
            width_pct,
            2u8,
            Message::SetSigDefaultWidthPercent,
        ))
        .width(Length::Fixed(ui.tokens.scaled(160.0))),
        text(format!("{width_pct}%"))
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.tabular)
            .color(ui.palette.text_secondary.to_iced())
            .width(Length::Fixed(ui.tokens.scaled(40.0)))
            .align_x(Horizontal::Right),
    ]
    .spacing(ui.tokens.spacing.sm)
    .align_y(Vertical::Center);

    let behavior_group = settings_group(
        ui,
        Some(t!("settings.group_sig_behavior").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::Save),
                t!("settings.sig_auto_save"),
                Some(t!("settings.sig_auto_save_desc").into_owned()),
                sigs.auto_save_on_place != def_sigs.auto_save_on_place,
                toggle_switch(
                    ui,
                    sigs.auto_save_on_place,
                    Some(Message::ToggleSigAutoSave),
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::Pin),
                t!("settings.sig_remember_pos"),
                Some(t!("settings.sig_remember_pos_desc").into_owned()),
                sigs.remember_last_position != def_sigs.remember_last_position,
                toggle_switch(
                    ui,
                    sigs.remember_last_position,
                    Some(Message::ToggleSigRememberPosition),
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::Resize),
                t!("settings.sig_default_width"),
                Some(t!("settings.sig_default_width_desc").into_owned()),
                width_pct != def_width_pct,
                width_control,
            ),
        ],
    );

    let library_group = settings_group(
        ui,
        Some(t!("settings.group_sig_library").into_owned()),
        vec![setting_row_item(
            ui,
            Some(IconName::FolderOpen),
            t!("settings.sig_library_folder"),
            Some(t!("settings.sig_library_folder_desc").into_owned()),
            false,
            action_button(
                ui,
                t!("settings.sig_open_folder_btn"),
                Some(IconName::FolderOpen),
                ButtonTone::Secondary,
                Some(Message::OpenSignaturesFolder),
            ),
        )],
    );

    let future_group = settings_group(
        ui,
        Some(t!("settings.group_sig_future").into_owned()),
        vec![setting_row_item(
            ui,
            Some(IconName::FilePdf),
            t!("settings.sig_pfx_batch_planned"),
            Some(t!("settings.sig_pfx_batch_planned_desc").into_owned()),
            false,
            text(t!("settings.planned_badge").into_owned())
                .size(ui.tokens.text.caption)
                .color(ui.palette.text_muted.to_iced()),
        )],
    );

    column![
        view_page_header(app, ui),
        behavior_group,
        library_group,
        future_group,
    ]
    .spacing(ui.tokens.spacing.lg)
    .width(Length::Fill)
    .into()
}
