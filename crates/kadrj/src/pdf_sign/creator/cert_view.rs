//! Wizard steps 1-2 (`Scenario`, `Details & Certificate`) and the `Data & Cert` editor tab.

use iced::alignment::Vertical;
use iced::widget::{Column, Space, button, column, container, row, text, text_input};
use iced::{Background, Border, Color, Element, Length, Padding};
use kadrj_ui::{
    ButtonTone, IconName, SegmentedOption, UiTheme, action_button, hairline_h, icon,
    segmented_control, text_field,
};
use rust_i18n::t;

use super::stamp_view::labeled_field;
use super::{
    CertPanelMode, CreatorScenario, CreatorTab, PdfSignCreatorMessage, PdfSignCreatorState,
    wrap_msg,
};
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

fn msg_name(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::NameChanged(val))
}
fn msg_owner(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::OwnerChanged(val))
}
fn msg_position(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::PositionChanged(val))
}
fn msg_org(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::OrganizationChanged(val))
}
fn msg_cert_ou(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::CertOrgUnitChanged(val))
}
fn msg_certificate(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::CertificateChanged(val))
}
fn msg_validity(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::ValidityChanged(val))
}
fn msg_issuer(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::IssuerChanged(val))
}
fn msg_note(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::NoteChanged(val))
}
fn msg_cert_pass(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::CertPasswordChanged(val))
}
fn msg_cert_pass_confirm(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::CertPasswordConfirmChanged(val))
}

#[derive(Clone, Copy)]
struct ScenarioCardSpec {
    scenario: CreatorScenario,
    icon_name: IconName,
    title_key: &'static str,
    desc_key: &'static str,
}

fn view_scenario_card<'a>(
    ui: &UiTheme,
    spec: ScenarioCardSpec,
    selected: bool,
) -> Element<'a, Message> {
    let accent_border = ui.palette.accent_border.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.14);
    let hover_bg = ui.palette.surface_hover.to_iced();
    let idle_border = ui.palette.border.to_iced();
    let icon_color = if selected {
        ui.palette.accent_fg.to_iced()
    } else {
        ui.palette.text_secondary.to_iced()
    };
    let radius = ui.tokens.radius.md;

    let content = row![
        icon(spec.icon_name, ui.tokens.scaled(20.0), icon_color),
        column![
            text(t!(spec.title_key).into_owned())
                .size(ui.tokens.text.body)
                .font(ui.tokens.fonts.semibold)
                .color(ui.palette.text_primary.to_iced()),
            text(t!(spec.desc_key).into_owned())
                .size(ui.tokens.text.micro)
                .color(ui.palette.text_muted.to_iced()),
        ]
        .spacing(3)
        .width(Length::Fill),
    ]
    .spacing(12)
    .align_y(Vertical::Center);

    button(content)
        .width(Length::Fill)
        .padding(Padding::from([12.0, 14.0]))
        .on_press(wrap_msg(PdfSignCreatorMessage::SelectScenario(
            spec.scenario,
        )))
        .style(move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: Some(Background::Color(if selected {
                    accent_soft
                } else if hovered {
                    hover_bg
                } else {
                    Color::TRANSPARENT
                })),
                border: Border {
                    color: if selected { accent_border } else { idle_border },
                    width: if selected { 1.5 } else { 1.0 },
                    radius: radius.into(),
                },
                ..button::Style::default()
            }
        })
        .into()
}

pub(super) fn view_scenario_step<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let cards = [
        ScenarioCardSpec {
            scenario: CreatorScenario::NewPfx,
            icon_name: IconName::Check,
            title_key: "sign.scenario_new_pfx_title",
            desc_key: "sign.scenario_new_pfx_desc",
        },
        ScenarioCardSpec {
            scenario: CreatorScenario::ImportCert,
            icon_name: IconName::FolderOpen,
            title_key: "sign.scenario_import_cert_title",
            desc_key: "sign.scenario_import_cert_desc",
        },
        ScenarioCardSpec {
            scenario: CreatorScenario::VisualOnly,
            icon_name: IconName::Image,
            title_key: "sign.scenario_visual_title",
            desc_key: "sign.scenario_visual_desc",
        },
    ];
    let mut body = column![
        text(t!("sign.scenario_prompt").into_owned())
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_secondary.to_iced()),
    ]
    .spacing(10);
    for card in cards {
        let selected = creator.scenario == card.scenario;
        body = body.push(view_scenario_card(ui, card, selected));
    }
    body.into()
}

fn view_owner_fields<'a>(creator: &'a PdfSignCreatorState, ui: &UiTheme) -> Element<'a, Message> {
    let name_ph = t!("sign.profile_name_ph").into_owned();
    let owner_ph = t!("sign.ph_owner").into_owned();
    let pos_ph = t!("sign.ph_position").into_owned();
    let org_ph = t!("sign.ph_organization").into_owned();

    column![
        labeled_field(
            ui,
            "sign.profile_name",
            &creator.profile_name,
            &name_ph,
            msg_name,
        ),
        row![
            container(labeled_field(
                ui,
                "sign.field_owner",
                &creator.owner,
                &owner_ph,
                msg_owner,
            ))
            .width(Length::FillPortion(1)),
            container(labeled_field(
                ui,
                "sign.field_position",
                &creator.position,
                &pos_ph,
                msg_position,
            ))
            .width(Length::FillPortion(1)),
        ]
        .spacing(8),
        labeled_field(
            ui,
            "sign.field_organization",
            &creator.organization,
            &org_ph,
            msg_org,
        ),
    ]
    .spacing(8)
    .into()
}

fn view_new_pfx_params<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
    on_submit: Message,
) -> Element<'a, Message> {
    let ou_placeholder = t!("sign.cert_ou_ph").into_owned();
    let pass_placeholder = t!("sign.cert_pass_ph").into_owned();
    let confirm_placeholder = t!("sign.cert_pass_confirm_ph").into_owned();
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
            &pass_placeholder,
            &creator.cert_pass,
            msg_cert_pass,
            on_submit.clone(),
        ))
        .width(Length::FillPortion(1)),
        container(password_input(
            ui,
            &confirm_placeholder,
            &creator.cert_pass_confirm,
            msg_cert_pass_confirm,
            on_submit,
        ))
        .width(Length::FillPortion(1)),
    ]
    .spacing(8);

    let bg = ui.palette.surface_raised.to_iced();
    let border_col = ui.palette.accent_border.to_iced();
    let radius = ui.tokens.radius.sm;
    let inner = column![
        row![
            icon(
                IconName::FilePdf,
                ui.tokens.scaled(13.0),
                ui.palette.accent_fg.to_iced(),
            ),
            text(t!("sign.cert_new_params_title").into_owned())
                .size(ui.tokens.text.micro)
                .font(ui.tokens.fonts.semibold)
                .color(ui.palette.text_primary.to_iced()),
        ]
        .spacing(6)
        .align_y(Vertical::Center),
        text_field(
            ui,
            &ou_placeholder,
            &creator.cert_org_unit,
            Length::Fill,
            ui.tokens.fonts.regular,
            msg_cert_ou,
        ),
        years_row,
        text(t!("sign.cert_validity_hint").into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.text_muted.to_iced()),
        pass_row,
        text(t!("sign.cert_auto_issue_hint").into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.text_muted.to_iced()),
    ]
    .spacing(6);

    container(inner)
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
            ButtonTone::Secondary,
            (!busy).then(|| wrap_msg(PdfSignCreatorMessage::CancelCertPanel)),
        ),
        action_button(
            ui,
            t!("pdf.password_open"),
            Some(IconName::Check),
            ButtonTone::Secondary,
            (!busy).then(|| wrap_msg(PdfSignCreatorMessage::UnlockPickedPfx)),
        ),
    ]
    .spacing(6)
    .align_y(Vertical::Center)
    .into()
}

fn view_cert_card_actions<'a>(
    ui: &UiTheme,
    busy: bool,
    allow_create_new: bool,
    attached: bool,
) -> Element<'a, Message> {
    let mut actions = row![].spacing(6).align_y(Vertical::Center);
    if allow_create_new {
        actions = actions.push(action_button(
            ui,
            t!("sign.cert_create_btn"),
            Some(IconName::Plus),
            ButtonTone::Secondary,
            (!busy).then(|| wrap_msg(PdfSignCreatorMessage::OpenCertWizard)),
        ));
    }
    actions = actions
        .push(action_button(
            ui,
            t!("sign.cert_import_pfx_btn"),
            Some(IconName::FolderOpen),
            ButtonTone::Secondary,
            (!busy).then(|| wrap_msg(PdfSignCreatorMessage::PickPfxStart)),
        ))
        .push(action_button(
            ui,
            t!("sign.cert_import_sig_btn"),
            None,
            ButtonTone::Secondary,
            (!busy).then(|| wrap_msg(PdfSignCreatorMessage::PickSigInfoStart)),
        ));
    if attached {
        actions = actions.push(action_button(
            ui,
            t!("sign.cert_detach_btn"),
            None,
            ButtonTone::Secondary,
            (!busy).then(|| wrap_msg(PdfSignCreatorMessage::DetachCert)),
        ));
    }
    actions.into()
}

fn view_cert_import_card<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
    busy: bool,
    allow_create_new: bool,
) -> Element<'a, Message> {
    let attached = creator.has_attached_pfx();
    let bg = ui.palette.surface_raised.to_iced();
    let border_col = if attached || creator.pending_create_pfx {
        ui.palette.accent_border.to_iced()
    } else {
        ui.palette.border.to_iced()
    };
    let radius = ui.tokens.radius.sm;
    let status_text = if creator.pending_create_pfx && !attached {
        t!("sign.cert_pending_status").into_owned()
    } else {
        creator
            .cert_summary
            .clone()
            .unwrap_or_else(|| t!("sign.cert_none_status").into_owned())
    };
    let status_color = if attached || creator.pending_create_pfx {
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

    let mut body = Column::new()
        .spacing(6)
        .push(header)
        .push(view_cert_card_actions(ui, busy, allow_create_new, attached));
    match creator.cert_mode {
        CertPanelMode::None => {}
        CertPanelMode::CreatePfx => {
            body = body
                .push(view_new_pfx_params(
                    creator,
                    ui,
                    wrap_msg(PdfSignCreatorMessage::Save),
                ))
                .push(action_button(
                    ui,
                    t!("sign.cert_cancel_new_btn"),
                    None,
                    ButtonTone::Secondary,
                    (!busy).then(|| wrap_msg(PdfSignCreatorMessage::CancelCertPanel)),
                ));
        }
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

fn view_extra_meta_fields<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let cert_ph = t!("sign.ph_certificate").into_owned();
    let validity_ph = t!("sign.ph_validity").into_owned();
    let issuer_ph = t!("sign.ph_issuer").into_owned();
    let note_ph = t!("sign.ph_note").into_owned();
    column![
        row![
            container(labeled_field(
                ui,
                "sign.field_certificate",
                &creator.certificate,
                &cert_ph,
                msg_certificate,
            ))
            .width(Length::FillPortion(1)),
            container(labeled_field(
                ui,
                "sign.field_validity",
                &creator.validity,
                &validity_ph,
                msg_validity,
            ))
            .width(Length::FillPortion(1)),
        ]
        .spacing(8),
        row![
            container(labeled_field(
                ui,
                "sign.field_issuer",
                &creator.issuer,
                &issuer_ph,
                msg_issuer,
            ))
            .width(Length::FillPortion(1)),
            container(labeled_field(
                ui,
                "sign.field_note",
                &creator.note,
                &note_ph,
                msg_note,
            ))
            .width(Length::FillPortion(1)),
        ]
        .spacing(8),
    ]
    .spacing(8)
    .into()
}

pub(super) fn view_details_step<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
    busy: bool,
) -> Element<'a, Message> {
    match creator.scenario {
        CreatorScenario::NewPfx => column![
            view_owner_fields(creator, ui),
            view_new_pfx_params(creator, ui, wrap_msg(PdfSignCreatorMessage::NextStep)),
        ]
        .spacing(10)
        .into(),
        CreatorScenario::ImportCert => column![
            view_cert_import_card(creator, ui, busy, false),
            view_owner_fields(creator, ui),
            hairline_h(ui),
            view_extra_meta_fields(creator, ui),
        ]
        .spacing(10)
        .into(),
        CreatorScenario::VisualOnly => {
            let note_ph = t!("sign.ph_note").into_owned();
            column![
                view_owner_fields(creator, ui),
                labeled_field(ui, "sign.field_note", &creator.note, &note_ph, msg_note),
            ]
            .spacing(10)
            .into()
        }
    }
}

pub(super) fn view_editor_data_tab<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
    busy: bool,
) -> Element<'a, Message> {
    let mut col = column![
        view_owner_fields(creator, ui),
        view_cert_import_card(creator, ui, busy, true),
    ]
    .spacing(10);
    if creator.tab == CreatorTab::Stamp {
        col = col
            .push(hairline_h(ui))
            .push(view_extra_meta_fields(creator, ui));
    }
    col.into()
}
