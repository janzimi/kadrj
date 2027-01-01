//! Stamp template configuration tab and live preview widgets for the signature creator.

use iced::alignment::{Horizontal, Vertical};
use iced::widget::image::Image as ImageWidget;
use iced::widget::{Row, Space, button, column, container, row, text};
use iced::{Background, Border, Color, ContentFit, Element, Length, Padding};
use kadrj_platform::StampTemplate;
use kadrj_ui::{
    ButtonTone, IconName, SegmentedOption, UiTheme, action_button, icon, segmented_control,
    text_field,
};
use rust_i18n::t;

use super::cert_view::view_cert_section;
use super::draw_view::view_color_swatches;
use super::{
    PdfSignCreatorMessage, PdfSignCreatorState, StampFieldToggle, StampFontPreset, StampPreset,
    wrap_msg,
};
use crate::app::Message;

pub(super) fn labeled_field<'a>(
    ui: &UiTheme,
    label_key: &'static str,
    value: &str,
    placeholder: &str,
    on_input: fn(String) -> Message,
) -> Element<'a, Message> {
    column![
        text(t!(label_key).into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.text_muted.to_iced()),
        text_field(
            ui,
            placeholder,
            value,
            Length::Fill,
            ui.tokens.fonts.regular,
            on_input,
        ),
    ]
    .spacing(3)
    .into()
}

fn msg_title_top(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::TitleTopChanged(val))
}
fn msg_title_sub(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::TitleSubChanged(val))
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

fn view_stamp_preview<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
    modal_height: f32,
) -> Element<'a, Message> {
    let preview_height = if modal_height < 520.0 {
        ui.tokens.scaled(96.0)
    } else {
        ui.tokens.scaled(120.0)
    };
    let border_col = ui.palette.border.to_iced();
    if let Some(handle) = &creator.preview_handle {
        container(
            ImageWidget::new(handle.clone())
                .width(Length::Fill)
                .height(Length::Fixed(preview_height))
                .content_fit(ContentFit::Contain),
        )
        .width(Length::Fill)
        .padding(8.0)
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .style(move |_| container::Style {
            background: Some(Background::Color(Color::WHITE)),
            border: Border {
                color: border_col,
                width: 1.0,
                radius: 6.0.into(),
            },
            ..container::Style::default()
        })
        .into()
    } else {
        Space::new().height(Length::Fixed(40.0)).into()
    }
}

fn view_stamp_presets<'a>(creator: &'a PdfSignCreatorState, ui: &UiTheme) -> Element<'a, Message> {
    let mut preset_row = Row::new().spacing(6).align_y(Vertical::Center);
    for &preset in StampPreset::ALL {
        let tone = if creator.active_preset == Some(preset) {
            ButtonTone::Primary
        } else {
            ButtonTone::Secondary
        };
        preset_row = preset_row.push(action_button(
            ui,
            t!(preset.label_key()),
            None,
            tone,
            Some(wrap_msg(PdfSignCreatorMessage::ApplyPreset(preset))),
        ));
    }
    column![
        text(t!("sign.presets_label").into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.text_muted.to_iced()),
        preset_row,
    ]
    .spacing(4)
    .into()
}

fn view_field_toggle_chip<'a>(
    ui: &UiTheme,
    label: String,
    active: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let accent_border = ui.palette.accent_border.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.16);
    let hover_bg = ui.palette.surface_hover.to_iced();
    let idle_border = ui.palette.border.to_iced();
    let fg = if active {
        ui.palette.accent_fg.to_iced()
    } else {
        ui.palette.text_secondary.to_iced()
    };
    let radius = ui.tokens.radius.sm;
    let mut content = Row::new().spacing(4).align_y(Vertical::Center);
    if active {
        content = content.push(icon(IconName::Check, ui.tokens.scaled(11.0), fg));
    }
    content = content.push(
        text(label)
            .size(ui.tokens.text.micro)
            .font(if active {
                ui.tokens.fonts.semibold
            } else {
                ui.tokens.fonts.regular
            })
            .color(fg),
    );
    button(
        container(content)
            .width(Length::Fill)
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([4.0, 6.0]))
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
                color: if active { accent_border } else { idle_border },
                width: 1.0,
                radius: radius.into(),
            },
            ..button::Style::default()
        }
    })
    .into()
}

fn view_visible_fields_chips<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let build_row = |fields: &[StampFieldToggle]| -> Element<'a, Message> {
        let mut line = Row::new().spacing(6).align_y(Vertical::Center);
        for &field in fields {
            line = line.push(view_field_toggle_chip(
                ui,
                t!(field.label_key()).into_owned(),
                creator.is_field_visible(field),
                wrap_msg(PdfSignCreatorMessage::ToggleField(field)),
            ));
        }
        line.into()
    };
    column![
        text(t!("sign.visible_fields_label").into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.text_muted.to_iced()),
        build_row(StampFieldToggle::ROW_MAIN),
        build_row(StampFieldToggle::ROW_META),
    ]
    .spacing(5)
    .into()
}

fn view_stamp_extra_fields<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let filled = creator.extra_fields_filled_count();
    let toggle_label = if !creator.show_extra_fields && filled > 0 {
        format!("{} ({filled})", t!("sign.extra_fields_toggle"))
    } else {
        t!("sign.extra_fields_toggle").into_owned()
    };
    let toggle_icon = if creator.show_extra_fields {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    };
    let toggle_btn = action_button(
        ui,
        toggle_label,
        Some(toggle_icon),
        ButtonTone::Ghost,
        Some(wrap_msg(PdfSignCreatorMessage::ToggleExtraFields)),
    );
    if !creator.show_extra_fields {
        return toggle_btn;
    }
    let cert_ph = t!("sign.ph_certificate").into_owned();
    let validity_ph = t!("sign.ph_validity").into_owned();
    let org_ph = t!("sign.ph_organization").into_owned();
    let issuer_ph = t!("sign.ph_issuer").into_owned();
    let note_ph = t!("sign.ph_note").into_owned();
    column![
        toggle_btn,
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
                "sign.field_organization",
                &creator.organization,
                &org_ph,
                msg_org,
            ))
            .width(Length::FillPortion(1)),
            container(labeled_field(
                ui,
                "sign.field_issuer",
                &creator.issuer,
                &issuer_ph,
                msg_issuer,
            ))
            .width(Length::FillPortion(1)),
        ]
        .spacing(8),
        labeled_field(ui, "sign.field_note", &creator.note, &note_ph, msg_note),
    ]
    .spacing(8)
    .into()
}

fn view_combined_facsimile_row<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
    busy: bool,
) -> Element<'a, Message> {
    let has_facsimile = creator.imported_facsimile.is_some() || !creator.strokes.is_empty();
    let status_key = if creator.imported_facsimile.is_some() {
        "sign.facsimile_loaded"
    } else if !creator.strokes.is_empty() {
        "sign.facsimile_drawn"
    } else {
        "sign.combined_draw_hint"
    };
    let mut actions = row![action_button(
        ui,
        t!("sign.load_facsimile_btn"),
        Some(IconName::FolderOpen),
        ButtonTone::Secondary,
        (!busy).then(|| wrap_msg(PdfSignCreatorMessage::PickFacsimileStart)),
    )]
    .spacing(6)
    .align_y(Vertical::Center);
    if has_facsimile {
        actions = actions.push(action_button(
            ui,
            t!("sign.clear_btn"),
            None,
            ButtonTone::Ghost,
            Some(wrap_msg(PdfSignCreatorMessage::ClearFacsimile)),
        ));
    }
    column![
        actions,
        text(t!(status_key).into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.text_muted.to_iced()),
    ]
    .spacing(4)
    .into()
}

fn view_font_scale_row<'a>(creator: &'a PdfSignCreatorState, ui: &UiTheme) -> Element<'a, Message> {
    let font_opts = [
        SegmentedOption::new(StampFontPreset::Small, t!("sign.font_small")),
        SegmentedOption::new(StampFontPreset::Normal, t!("sign.font_normal")),
        SegmentedOption::new(StampFontPreset::Large, t!("sign.font_large")),
    ];
    let active_font = StampFontPreset::from_scale_pct(creator.font_scale_pct);
    row![
        text(t!("sign.font_scale_label").into_owned())
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_secondary.to_iced()),
        Space::new().width(Length::Fill),
        segmented_control(ui, &font_opts, &active_font, |preset| {
            wrap_msg(PdfSignCreatorMessage::SetFontPreset(preset))
        }),
    ]
    .spacing(8)
    .align_y(Vertical::Center)
    .into()
}

pub(super) fn view_stamp_tab<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
    modal_height: f32,
    busy: bool,
) -> Element<'a, Message> {
    let tpl_opts = [
        SegmentedOption::new(StampTemplate::Classic, t!("sign.tpl_classic")),
        SegmentedOption::new(StampTemplate::Gost, t!("sign.tpl_gost")),
        SegmentedOption::new(StampTemplate::WithBadge, t!("sign.tpl_badge")),
        SegmentedOption::new(StampTemplate::Combined, t!("sign.tpl_combined")),
        SegmentedOption::new(StampTemplate::Compact, t!("sign.tpl_compact")),
    ];
    let owner_ph = t!("sign.ph_owner").into_owned();
    let pos_ph = t!("sign.ph_position").into_owned();

    let mut body = column![
        view_stamp_preview(creator, ui, modal_height),
        view_cert_section(creator, ui, busy),
        column![
            text(t!("sign.template_label").into_owned())
                .size(ui.tokens.text.micro)
                .color(ui.palette.text_muted.to_iced()),
            segmented_control(ui, &tpl_opts, &creator.template, |tpl| {
                wrap_msg(PdfSignCreatorMessage::SetTemplate(tpl))
            }),
        ]
        .spacing(4),
        view_stamp_presets(creator, ui),
        view_color_swatches(ui, &creator.color_hex, &creator.color_hex_input),
        view_font_scale_row(creator, ui),
        labeled_field(
            ui,
            "sign.field_title_top",
            &creator.title_top,
            "",
            msg_title_top,
        ),
        labeled_field(
            ui,
            "sign.field_title_sub",
            &creator.title_sub,
            "",
            msg_title_sub,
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
        view_visible_fields_chips(creator, ui),
        view_stamp_extra_fields(creator, ui),
    ]
    .spacing(8);

    if creator.template == StampTemplate::Combined {
        body = body.push(view_combined_facsimile_row(creator, ui, busy));
    }
    if !creator.has_attached_pfx() {
        body = body.push(
            text(t!("sign.visual_only_note").into_owned())
                .size(ui.tokens.text.micro)
                .color(ui.palette.text_muted.to_iced()),
        );
    }
    body.into()
}
