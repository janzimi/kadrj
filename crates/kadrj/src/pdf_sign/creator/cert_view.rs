//! Certificate management section inside the signature creator modal (create `.pfx`,
//! import `.pfx`/`.p12`, import stamp fields from `.sig`/`.p7s`, or detach certificate).

use iced::alignment::Vertical;
use iced::widget::{Column, Space, container, row, text, text_input};
use iced::{Background, Border, Color, Element, Length, Padding};
use kadrj_ui::{
    ButtonTone, IconName, SegmentedOption, UiTheme, action_button, icon, segmented_control,
    text_field,
};
use rust_i18n::t;

use super::{CertPanelMode, CreatorTab, PdfSignCreatorMessage, PdfSignCreatorState, wrap_msg};
use crate::app::Message;

fn password_input<'a>(
    ui: &UiTheme,
    placeholder: &str,
    value: &str,
    on_input: fn(String) -> Message,
    on_submit: Message,
) -> Element<'a, Message> {
    let text_primary = ui.palette.text_primary.to_iced();
    let text_muted = ui.palette.text_muted.to_iced();
    let accent_sel = ui.palette.accent.to_iced_alpha(0.35);
    let input_bg = ui.palette.surface_sunken.to_iced();
    let input_border = ui.palette.border.to_iced();
    let radius = ui.tokens.radius.sm;

    let input = text_input(placeholder, value)
        .secure(true)
        .on_input(on_input)
        .on_submit(on_submit)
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
    container(input)
        .width(Length::Fill)
        .padding(Padding::from([2.0, 8.0]))
        .style(move |_| container::Style {
            background: Some(Background::Color(input_bg)),
            border: Border {
                color: input_border,
                width: 1.0,
                radius: radius.into(),
            },
            ..container::Style::default()
        })
        .into()
}

fn msg_cert_owner(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::OwnerChanged(val))
}
fn msg_cert_ou(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::CertOrgUnitChanged(val))
}
fn msg_cert_pass(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::CertPasswordChanged(val))
}
fn msg_cert_pass_confirm(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::CertPasswordConfirmChanged(val))
}

fn view_create_pfx_wizard<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
    busy: bool,
) -> Element<'a, Message> {
    let ou_ph = t!("sign.cert_ou_ph").into_owned();
    let pass_ph = t!("sign.cert_pass_ph").into_owned();
    let confirm_ph = t!("sign.cert_pass_confirm_ph").into_owned();
    let year_opts = [
        SegmentedOption::new(1u32, t!("sign.cert_years_1")),
        SegmentedOption::new(3u32, t!("sign.cert_years_3")),
        SegmentedOption::new(5u32, t!("sign.cert_years_5")),
        SegmentedOption::new(10u32, t!("sign.cert_years_10")),
    ];
    let years_row = row![
        text(t!("sign.cert_validity_label").into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.text_secondary.to_iced()),
        Space::new().width(Length::Fill),
        segmented_control(ui, &year_opts, &creator.cert_validity_years, |yrs| {
            wrap_msg(PdfSignCreatorMessage::CertValidityYearsChanged(yrs))
        }),
    ]
    .spacing(8)
    .align_y(Vertical::Center);

    let pass_row = row![
        container(password_input(
            ui,
            &pass_ph,
            &creator.cert_pass,
            msg_cert_pass,
            wrap_msg(PdfSignCreatorMessage::GeneratePfxConfirm),
        ))
        .width(Length::FillPortion(1)),
        container(password_input(
            ui,
            &confirm_ph,
            &creator.cert_pass_confirm,
            msg_cert_pass_confirm,
            wrap_msg(PdfSignCreatorMessage::GeneratePfxConfirm),
        ))
        .width(Length::FillPortion(1)),
    ]
    .spacing(8);

    let actions = row![
        Space::new().width(Length::Fill),
        action_button(
            ui,
            t!("edit.cancel"),
            None,
            ButtonTone::Ghost,
            (!busy).then(|| wrap_msg(PdfSignCreatorMessage::CancelCertPanel)),
        ),
        action_button(
            ui,
            t!("sign.cert_generate_btn"),
            Some(IconName::Check),
            ButtonTone::Primary,
            (!busy).then(|| wrap_msg(PdfSignCreatorMessage::GeneratePfxConfirm)),
        ),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    let mut form = Column::new().spacing(6);
    if creator.tab == CreatorTab::Stamp {
        form = form.push(
            text(t!("sign.cert_wizard_hint").into_owned())
                .size(ui.tokens.text.micro)
                .color(ui.palette.text_muted.to_iced()),
        );
    } else {
        let owner_ph = t!("sign.ph_owner").into_owned();
        form = form.push(text_field(
            ui,
            &owner_ph,
            &creator.owner,
            Length::Fill,
            ui.tokens.fonts.regular,
            msg_cert_owner,
        ));
    }
    form.push(text_field(
        ui,
        &ou_ph,
        &creator.cert_org_unit,
        Length::Fill,
        ui.tokens.fonts.regular,
        msg_cert_ou,
    ))
    .push(years_row)
    .push(pass_row)
    .push(actions)
    .into()
}

fn view_import_pfx_password<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
    busy: bool,
) -> Element<'a, Message> {
    let pass_ph = t!("sign.cert_pass_ph").into_owned();
    row![
        password_input(
            ui,
            &pass_ph,
            &creator.cert_pass,
            msg_cert_pass,
            wrap_msg(PdfSignCreatorMessage::UnlockPickedPfx),
        ),
        action_button(
            ui,
            t!("edit.cancel"),
            None,
            ButtonTone::Ghost,
            (!busy).then(|| wrap_msg(PdfSignCreatorMessage::CancelCertPanel)),
        ),
        action_button(
            ui,
            t!("pdf.password_open"),
            Some(IconName::Check),
            ButtonTone::Primary,
            (!busy).then(|| wrap_msg(PdfSignCreatorMessage::UnlockPickedPfx)),
        ),
    ]
    .spacing(6)
    .align_y(Vertical::Center)
    .into()
}

pub(super) fn view_cert_section<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
    busy: bool,
) -> Element<'a, Message> {
    let bg = ui.palette.surface_raised.to_iced();
    let border_col = if creator.has_attached_pfx() {
        ui.palette.accent_border.to_iced()
    } else {
        ui.palette.border.to_iced()
    };
    let radius = ui.tokens.radius.sm;
    let status_text = creator
        .cert_summary
        .clone()
        .unwrap_or_else(|| t!("sign.cert_none_status").into_owned());
    let status_color = if creator.has_attached_pfx() {
        ui.palette.accent_fg.to_iced()
    } else {
        ui.palette.text_muted.to_iced()
    };

    let header = row![
        icon(IconName::FilePdf, ui.tokens.scaled(13.0), status_color),
        text(t!("sign.cert_section_title").into_owned())
            .size(ui.tokens.text.micro)
            .font(ui.tokens.fonts.semibold)
            .color(ui.palette.text_primary.to_iced()),
        Space::new().width(Length::Fill),
        text(status_text)
            .size(ui.tokens.text.micro)
            .color(status_color),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    let mut actions = row![
        action_button(
            ui,
            t!("sign.cert_create_btn"),
            Some(IconName::Plus),
            ButtonTone::Secondary,
            (!busy).then(|| wrap_msg(PdfSignCreatorMessage::OpenCertWizard)),
        ),
        action_button(
            ui,
            t!("sign.cert_import_pfx_btn"),
            Some(IconName::FolderOpen),
            ButtonTone::Secondary,
            (!busy).then(|| wrap_msg(PdfSignCreatorMessage::PickPfxStart)),
        ),
        action_button(
            ui,
            t!("sign.cert_import_sig_btn"),
            None,
            ButtonTone::Ghost,
            (!busy).then(|| wrap_msg(PdfSignCreatorMessage::PickSigInfoStart)),
        ),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    if creator.has_attached_pfx() {
        actions = actions.push(action_button(
            ui,
            t!("sign.cert_detach_btn"),
            None,
            ButtonTone::Ghost,
            (!busy).then(|| wrap_msg(PdfSignCreatorMessage::DetachCert)),
        ));
    }

    let mut body = Column::new().spacing(6).push(header).push(actions);
    match creator.cert_mode {
        CertPanelMode::None => {}
        CertPanelMode::CreatePfx => body = body.push(view_create_pfx_wizard(creator, ui, busy)),
        CertPanelMode::ImportPfxPassword => {
            body = body.push(view_import_pfx_password(creator, ui, busy));
        }
    }
    if let Some(err) = &creator.cert_error {
        body = body.push(
            text(err)
                .size(ui.tokens.text.micro)
                .color(ui.palette.danger.to_iced()),
        );
    }

    container(body)
        .width(Length::Fill)
        .padding(Padding::from([8.0, 10.0]))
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
