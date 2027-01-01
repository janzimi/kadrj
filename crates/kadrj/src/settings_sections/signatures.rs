//! `Signatures` settings section (`SignatureConfig`, local profile library, and planned OS
//! context menu batch signing overview).

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{column, container, row, text};
use iced::{Element, Length};
use kadrj_platform::{KadrjConfig, default_signed_copy_suffix};
use kadrj_ui::{
    ButtonTone, IconName, UiTheme, action_button, setting_row_item, settings_group, text_field,
    toggle_switch, ui_slider,
};
use rust_i18n::t;

use crate::app::{KadrjApp, Message};
use crate::settings_view::view_page_header;

fn view_sig_behavior_group<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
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

    let default_suffix = default_signed_copy_suffix(app.config.resolved_language());
    let suffix_val = sigs.signed_copy_suffix.as_deref().unwrap_or("");
    let suffix_input = text_field(
        ui,
        default_suffix,
        suffix_val,
        Length::Fixed(ui.tokens.scaled(160.0)),
        ui.tokens.fonts.regular,
        Message::SetSigCopySuffix,
    );

    settings_group(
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
            setting_row_item(
                ui,
                Some(IconName::Copy),
                t!("settings.sig_copy_suffix"),
                Some(t!("settings.sig_copy_suffix_desc").into_owned()),
                sigs.signed_copy_suffix != def_sigs.signed_copy_suffix,
                suffix_input,
            ),
            setting_row_item(
                ui,
                Some(IconName::FilePdf),
                t!("settings.sig_flatten_crypto"),
                Some(t!("settings.sig_flatten_crypto_desc").into_owned()),
                sigs.flatten_crypto_stamp != def_sigs.flatten_crypto_stamp,
                toggle_switch(
                    ui,
                    sigs.flatten_crypto_stamp,
                    Some(Message::ToggleSigFlattenCryptoStamp),
                ),
            ),
        ],
    )
}

#[must_use]
pub fn view_signatures_section<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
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
        view_sig_behavior_group(app, ui),
        library_group,
        future_group,
    ]
    .spacing(ui.tokens.spacing.lg)
    .width(Length::Fill)
    .into()
}
