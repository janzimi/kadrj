//! Adaptive PDF signing panel (`Right` sidebar and `Top`/`Bottom` bar) with 1-click profile
//! switching, quick image import, size/position controls, and instant in-place or copy save.

use iced::alignment::{Horizontal, Vertical};
use iced::widget::image::Image as ImageWidget;
use iced::widget::{
    Column, Id, Row, Space, button, column, container, opaque, row, scrollable, text, text_input,
};
use iced::{Background, Border, Color, ContentFit, Element, Length, Padding, Shadow};
use kadrj_platform::{EditPanelPosition, SignatureProfile};
use kadrj_ui::{
    ButtonTone, IconName, TooltipPosition, UiTheme, action_button, hairline_h, hairline_v, icon,
    icon_button, modal_dialog, text_field, toggle_switch, toolbar_separator, ui_slider, ui_tooltip,
};
use kadrj_viewer::ActionId;
use rust_i18n::t;

use super::PdfSignMessage;
use super::batch::BatchSignMessage;
use super::flow::PfxPasswordPrompt;
use crate::app::{KadrjApp, Message};
use crate::overlays::{PanelShadowKind, ui_panel_shadow};
use crate::pdf_compress_panel::{
    PDF_BAR_NARROW_WIDTH, PDF_SIDEBAR_WIDTH, bar_group_card, header_icon_btn, pdf_bar_shell,
    primary_footer_button, section_card, section_label,
};
use crate::settings_view::SettingsTab;

fn view_sign_sidebar_header<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    container(
        row![
            icon(
                IconName::Check,
                ui.tokens.scaled(15.0),
                ui.palette.accent_fg.to_iced(),
            ),
            text(t!("sign.title").into_owned())
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.semibold)
                .color(ui.palette.text_primary.to_iced()),
            Space::new().width(Length::Fill),
            ui_tooltip(
                ui,
                header_icon_btn(
                    ui,
                    IconName::Undo,
                    app.can_undo_active()
                        .then_some(Message::TriggerAction(ActionId::Undo)),
                ),
                t!("keyact.undo"),
                TooltipPosition::Bottom,
            ),
            ui_tooltip(
                ui,
                header_icon_btn(
                    ui,
                    IconName::Settings,
                    Some(Message::OpenSettingsTab(SettingsTab::Signatures)),
                ),
                t!("sign.settings_tip"),
                TooltipPosition::Bottom,
            ),
            ui_tooltip(
                ui,
                header_icon_btn(
                    ui,
                    IconName::Close,
                    Some(Message::PdfSign(PdfSignMessage::Close)),
                ),
                t!("btn.close"),
                TooltipPosition::Bottom,
            ),
        ]
        .spacing(4)
        .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .height(Length::Fixed(ui.tokens.scaled(40.0)))
    .padding(Padding {
        top: 0.0,
        right: 6.0,
        bottom: 0.0,
        left: 10.0,
    })
    .align_y(Vertical::Center)
    .into()
}

fn view_delete_confirm_bar<'a>(ui: &UiTheme, profile_id: String) -> Element<'a, Message> {
    column![
        hairline_h(ui),
        text(t!("sign.delete_confirm_prompt").into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.danger.to_iced()),
        row![
            Space::new().width(Length::Fill),
            action_button(
                ui,
                t!("edit.cancel"),
                None,
                ButtonTone::Ghost,
                Some(Message::PdfSign(PdfSignMessage::CancelDeleteProfile)),
            ),
            action_button(
                ui,
                t!("sign.delete_confirm_btn"),
                None,
                ButtonTone::Danger,
                Some(Message::PdfSign(PdfSignMessage::ConfirmDeleteProfile(
                    profile_id,
                ))),
            ),
        ]
        .spacing(6)
        .align_y(Vertical::Center),
    ]
    .spacing(6)
    .into()
}

fn view_profile_thumb<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    profile_id: &str,
    selected: bool,
) -> Element<'a, Message> {
    let Some(handle) = app.pdf_sign.handles.get(profile_id) else {
        return Space::new().height(Length::Fixed(24.0)).into();
    };
    let accent_border = ui.palette.accent_border.to_iced();
    let idle_border = ui.palette.border.to_iced();
    let preview_bg = Color::WHITE;
    button(
        container(
            ImageWidget::new(handle.clone())
                .width(Length::Fill)
                .height(Length::Fixed(ui.tokens.scaled(36.0)))
                .content_fit(ContentFit::Contain),
        )
        .width(Length::Fill)
        .padding(3.0)
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .padding(0)
    .on_press(Message::PdfSign(PdfSignMessage::SelectProfile(
        profile_id.to_string(),
    )))
    .style(move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(preview_bg)),
            border: Border {
                color: if hovered || selected {
                    accent_border
                } else {
                    idle_border
                },
                width: 1.0,
                radius: 4.0.into(),
            },
            ..button::Style::default()
        }
    })
    .into()
}

fn view_pfx_badge<'a>(ui: &UiTheme) -> Element<'a, Message> {
    let bg = ui.palette.accent.to_iced_alpha(0.16);
    let border_col = ui.palette.accent_border.to_iced();
    let fg = ui.palette.accent_fg.to_iced();
    container(
        text("PFX")
            .size(ui.tokens.text.micro)
            .font(ui.tokens.fonts.semibold)
            .color(fg),
    )
    .padding(Padding::from([1.0, 5.0]))
    .style(move |_| container::Style {
        background: Some(Background::Color(bg)),
        border: Border {
            color: border_col,
            width: 1.0,
            radius: 4.0.into(),
        },
        ..container::Style::default()
    })
    .into()
}

fn view_profile_header<'a>(
    ui: &UiTheme,
    profile: &'a SignatureProfile,
    selected: bool,
    busy: bool,
) -> Element<'a, Message> {
    let hover_bg = ui.palette.surface_hover.to_iced();
    let name_btn = button(
        text(&profile.name)
            .size(ui.tokens.text.caption)
            .font(if selected {
                ui.tokens.fonts.semibold
            } else {
                ui.tokens.fonts.regular
            })
            .color(if selected {
                ui.palette.accent_fg.to_iced()
            } else {
                ui.palette.text_primary.to_iced()
            })
            .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding(Padding::from([2.0, 4.0]))
    .on_press(Message::PdfSign(PdfSignMessage::SelectProfile(
        profile.id.clone(),
    )))
    .style(move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if hovered {
                hover_bg
            } else {
                Color::TRANSPARENT
            })),
            border: Border {
                radius: 4.0.into(),
                ..Border::default()
            },
            ..button::Style::default()
        }
    });

    let mut header_row = row![name_btn].spacing(2).align_y(Vertical::Center);
    if profile.pfx_path.is_some() {
        header_row = header_row.push(view_pfx_badge(ui));
    }
    header_row = header_row.push(ui_tooltip(
        ui,
        icon_button(
            ui,
            IconName::Sliders,
            ButtonTone::Ghost,
            (!busy).then(|| Message::PdfSign(PdfSignMessage::EditProfile(profile.id.clone()))),
        ),
        t!("sign.edit_profile_tip"),
        TooltipPosition::Left,
    ));
    header_row
        .push(ui_tooltip(
            ui,
            icon_button(
                ui,
                IconName::Save,
                ButtonTone::Ghost,
                (!busy).then(|| {
                    Message::PdfSign(PdfSignMessage::ExportProfileStart(profile.id.clone()))
                }),
            ),
            t!("sign.export_profile_tip"),
            TooltipPosition::Left,
        ))
        .push(ui_tooltip(
            ui,
            icon_button(
                ui,
                IconName::Trash,
                ButtonTone::Ghost,
                (!busy).then(|| {
                    Message::PdfSign(PdfSignMessage::RequestDeleteProfile(profile.id.clone()))
                }),
            ),
            t!("sign.delete_profile_tip"),
            TooltipPosition::Left,
        ))
        .into()
}

fn view_profile_card<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    profile: &'a SignatureProfile,
    selected: bool,
) -> Element<'a, Message> {
    let accent_border = ui.palette.accent_border.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.14);
    let idle_border = ui.palette.border.to_iced();
    let danger_border = ui.palette.danger.to_iced();
    let radius = ui.tokens.radius.sm;
    let confirming_delete = app.pdf_sign.pending_delete_id.as_deref() == Some(profile.id.as_str());
    let header_row = view_profile_header(ui, profile, selected, app.pdf_sign.is_busy());
    let thumb = view_profile_thumb(app, ui, &profile.id, selected);
    let mut card_col = column![header_row, thumb].spacing(5);
    if confirming_delete {
        card_col = card_col.push(view_delete_confirm_bar(ui, profile.id.clone()));
    }

    container(card_col)
        .width(Length::Fill)
        .padding(Padding::from([6.0, 8.0]))
        .style(move |_| container::Style {
            background: Some(Background::Color(if selected {
                accent_soft
            } else {
                Color::TRANSPARENT
            })),
            border: Border {
                color: if confirming_delete {
                    danger_border
                } else if selected {
                    accent_border
                } else {
                    idle_border
                },
                width: 1.0,
                radius: radius.into(),
            },
            ..container::Style::default()
        })
        .into()
}

fn view_profiles_card<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let profiles = app.pdf_sign.store.profiles();
    let mut list = Column::new().spacing(6);
    if profiles.is_empty() {
        list = list.push(
            text(t!("sign.empty_library").into_owned())
                .size(ui.tokens.text.micro)
                .color(ui.palette.text_muted.to_iced()),
        );
    } else {
        for profile in profiles {
            let selected = app.pdf_sign.active_profile_id.as_deref() == Some(profile.id.as_str());
            list = list.push(view_profile_card(app, ui, profile, selected));
        }
    }
    let import_row = row![
        action_button(
            ui,
            t!("sign.create_btn"),
            Some(IconName::Plus),
            ButtonTone::Primary,
            (!app.pdf_sign.is_busy()).then_some(Message::PdfSign(PdfSignMessage::OpenCreator)),
        ),
        action_button(
            ui,
            t!("sign.import_btn"),
            Some(IconName::FolderOpen),
            ButtonTone::Secondary,
            (!app.pdf_sign.is_busy()).then_some(Message::PdfSign(PdfSignMessage::ImportImageStart)),
        ),
    ]
    .spacing(6);
    let white_bg_row = row![
        text(t!("sign.remove_white_bg").into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.text_secondary.to_iced()),
        Space::new().width(Length::Fill),
        toggle_switch(
            ui,
            app.pdf_sign.import_remove_white_bg,
            Some(Message::PdfSign(PdfSignMessage::ToggleImportRemoveWhiteBg)),
        ),
    ]
    .align_y(Vertical::Center);
    let import_profile_btn = action_button(
        ui,
        t!("sign.import_profile_btn"),
        Some(IconName::FolderOpen),
        ButtonTone::Secondary,
        (!app.pdf_sign.is_busy()).then_some(Message::PdfSign(PdfSignMessage::ImportProfileStart)),
    );

    section_card(
        ui,
        IconName::Image,
        t!("sign.profiles_title"),
        None,
        column![
            list,
            hairline_h(ui),
            import_row,
            white_bg_row,
            import_profile_btn
        ]
        .spacing(8)
        .into(),
    )
}

fn view_signing_date_section<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    if app.active_profile_has_pfx() {
        let bg = ui.palette.surface_sunken.to_iced();
        let border_col = ui.palette.border.to_iced();
        let radius = ui.tokens.radius.sm;
        let date_box = container(
            text(&app.pdf_sign.signing_date_input)
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.tabular)
                .color(ui.palette.text_secondary.to_iced()),
        )
        .width(Length::Fill)
        .padding(Padding::from([6.0, 8.0]))
        .style(move |_| container::Style {
            background: Some(Background::Color(bg)),
            border: Border {
                color: border_col,
                width: 1.0,
                radius: radius.into(),
            },
            ..container::Style::default()
        });
        return column![
            section_label(ui, t!("sign.signing_date_label")),
            date_box,
            text(t!("sign.crypto_auto_date_note").into_owned())
                .size(ui.tokens.text.micro)
                .color(ui.palette.text_muted.to_iced()),
        ]
        .spacing(4)
        .into();
    }
    let date_ph = t!("sign.ph_date").into_owned();
    let date_row = row![
        text_field(
            ui,
            &date_ph,
            &app.pdf_sign.signing_date_input,
            Length::Fill,
            ui.tokens.fonts.tabular,
            |val| Message::PdfSign(PdfSignMessage::SigningDateChanged(val)),
        ),
        ui_tooltip(
            ui,
            icon_button(
                ui,
                IconName::Refresh,
                ButtonTone::Ghost,
                (!app.pdf_sign.is_busy())
                    .then_some(Message::PdfSign(PdfSignMessage::RefreshSigningDate)),
            ),
            t!("sign.refresh_date_tip"),
            TooltipPosition::Left,
        ),
    ]
    .spacing(4)
    .align_y(Vertical::Center);
    column![section_label(ui, t!("sign.signing_date_label")), date_row]
        .spacing(4)
        .into()
}

fn view_placement_card<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let has_profile = app.pdf_sign.active_profile_id.is_some();
    let width_pct = app.pdf_sign.placed.as_ref().map_or_else(
        || ((app.config.signatures.default_width_ratio * 100.0).round() as u8).clamp(6, 85),
        |p| ((p.rect.width * 100.0).round() as u8).clamp(6, 85),
    );
    let place_actions = row![
        action_button(
            ui,
            t!("sign.place_btn"),
            Some(IconName::Plus),
            ButtonTone::Secondary,
            has_profile.then_some(Message::PdfSign(PdfSignMessage::PlaceOnCurrentPage)),
        ),
        action_button(
            ui,
            t!("sign.clear_btn"),
            None,
            ButtonTone::Ghost,
            app.pdf_sign
                .placed
                .is_some()
                .then_some(Message::PdfSign(PdfSignMessage::ClearPlacement)),
        ),
    ]
    .spacing(6);

    let mut body = column![place_actions].spacing(8);
    if app.active_profile_uses_signing_date() {
        body = body.push(view_signing_date_section(app, ui));
    }
    if app.active_profile_has_pfx() {
        body = body.push(
            row![
                text(t!("sign.flatten_toggle").into_owned())
                    .size(ui.tokens.text.micro)
                    .color(ui.palette.text_secondary.to_iced()),
                Space::new().width(Length::Fill),
                toggle_switch(
                    ui,
                    app.config.signatures.flatten_crypto_stamp,
                    Some(Message::ToggleSigFlattenCryptoStamp),
                ),
            ]
            .align_y(Vertical::Center),
        );
    }
    if app.pdf_sign.placed.is_some() {
        body = body
            .push(
                row![
                    section_label(ui, t!("sign.width_label")),
                    Space::new().width(Length::Fill),
                    text(format!("{width_pct}%"))
                        .size(ui.tokens.text.caption)
                        .font(ui.tokens.fonts.tabular)
                        .color(ui.palette.text_primary.to_iced()),
                ]
                .align_y(Vertical::Center),
            )
            .push(ui_slider(ui, 6u8..=85u8, width_pct, 1u8, |val| {
                Message::PdfSign(PdfSignMessage::SetWidthPercent(val))
            }));
    }
    let queued = app.pdf_sign.batch.files.len();
    let batch_label = if queued > 0 {
        format!("{} ({queued})", t!("sign.batch_open_btn"))
    } else {
        t!("sign.batch_open_btn").into_owned()
    };
    body = body.push(hairline_h(ui)).push(action_button(
        ui,
        batch_label,
        Some(IconName::Copy),
        if queued > 0 {
            ButtonTone::Primary
        } else {
            ButtonTone::Secondary
        },
        (!app.pdf_sign.is_busy()).then_some(Message::PdfSign(PdfSignMessage::Batch(
            BatchSignMessage::Open,
        ))),
    ));
    section_card(
        ui,
        IconName::Pin,
        t!("sign.placement_title"),
        None,
        body.into(),
    )
}

fn view_sign_footer<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    tip_pos: TooltipPosition,
) -> Element<'a, Message> {
    let busy = app.pdf_sign.is_busy();
    let can_commit = app.pdf_sign.placed.is_some() && !busy;
    let auto_in_place = app.config.signatures.auto_save_on_place;
    let queued = app.pdf_sign.batch.files.len();
    if queued > 0 {
        let (single_icon, single_tip, single_msg) = if auto_in_place {
            (
                IconName::Save,
                t!("sign.apply_single_tip").into_owned(),
                PdfSignMessage::CommitInPlace,
            )
        } else {
            (
                IconName::Copy,
                t!("sign.save_copy_tip").into_owned(),
                PdfSignMessage::CommitSaveCopy,
            )
        };
        return row![
            ui_tooltip(
                ui,
                icon_button(
                    ui,
                    single_icon,
                    ButtonTone::Secondary,
                    can_commit.then_some(Message::PdfSign(single_msg)),
                ),
                single_tip,
                tip_pos,
            ),
            primary_footer_button(
                ui,
                IconName::Copy,
                format!("{} ({queued})…", t!("sign.batch_sign_all_btn")),
                (!busy).then_some(Message::PdfSign(PdfSignMessage::Batch(
                    BatchSignMessage::Open,
                ))),
            ),
        ]
        .spacing(6)
        .align_y(Vertical::Center)
        .into();
    }
    let (primary_label, primary_msg, alt_icon, alt_tip, alt_msg) = if auto_in_place {
        (
            t!("sign.apply_btn").into_owned(),
            PdfSignMessage::CommitInPlace,
            IconName::Copy,
            t!("sign.save_copy_tip").into_owned(),
            PdfSignMessage::CommitSaveCopy,
        )
    } else {
        (
            t!("sign.save_copy_btn").into_owned(),
            PdfSignMessage::CommitSaveCopy,
            IconName::Save,
            t!("sign.replace_tip").into_owned(),
            PdfSignMessage::CommitInPlace,
        )
    };
    row![
        ui_tooltip(
            ui,
            icon_button(
                ui,
                alt_icon,
                ButtonTone::Secondary,
                can_commit.then_some(Message::PdfSign(alt_msg)),
            ),
            alt_tip,
            tip_pos,
        ),
        primary_footer_button(
            ui,
            IconName::Check,
            primary_label,
            can_commit.then_some(Message::PdfSign(primary_msg)),
        ),
    ]
    .spacing(6)
    .align_y(Vertical::Center)
    .into()
}

fn view_sign_sidebar<'a>(app: &'a KadrjApp, ui: &UiTheme, overlay: bool) -> Element<'a, Message> {
    let panel_bg = ui.palette.surface.to_iced();
    let drawer_shadow = if overlay {
        ui_panel_shadow(
            ui,
            app.config.ui_layout.panel_shadows,
            PanelShadowKind::SideDrawer,
        )
    } else {
        Shadow::default()
    };
    let body = column![view_profiles_card(app, ui), view_placement_card(app, ui)].spacing(10);
    let footer = container(view_sign_footer(app, ui, TooltipPosition::Top))
        .width(Length::Fill)
        .padding(Padding::from([8.0, 10.0]));

    let panel_box = container(
        column![
            view_sign_sidebar_header(app, ui),
            hairline_h(ui),
            scrollable(container(body).padding(10.0)).height(Length::Fill),
            hairline_h(ui),
            footer,
        ]
        .width(Length::Fill)
        .height(Length::Fill),
    )
    .width(Length::Fixed(ui.tokens.scaled(PDF_SIDEBAR_WIDTH)))
    .height(Length::Fill)
    .style(move |_| container::Style {
        background: Some(Background::Color(panel_bg)),
        shadow: drawer_shadow,
        ..container::Style::default()
    });

    let wrapped = row![hairline_v(ui), panel_box].height(Length::Fill);
    if overlay {
        opaque(wrapped)
    } else {
        wrapped.into()
    }
}

fn view_sign_bar_tools<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    tip_pos: TooltipPosition,
) -> Row<'a, Message> {
    let busy = app.pdf_sign.is_busy();
    let active_id = app.pdf_sign.active_profile_id.as_deref();
    let queued_bar = app.pdf_sign.batch.files.len();
    let batch_bar_label = if queued_bar > 0 {
        format!("{} ({queued_bar})", t!("sign.batch_bar_btn"))
    } else {
        t!("sign.batch_bar_btn").into_owned()
    };
    row![
        action_button(
            ui,
            t!("sign.create_btn"),
            Some(IconName::Plus),
            ButtonTone::Secondary,
            (!busy).then_some(Message::PdfSign(PdfSignMessage::OpenCreator)),
        ),
        ui_tooltip(
            ui,
            icon_button(
                ui,
                IconName::Sliders,
                ButtonTone::Ghost,
                active_id
                    .filter(|_| !busy)
                    .map(|id| Message::PdfSign(PdfSignMessage::EditProfile(id.to_string()))),
            ),
            t!("sign.edit_profile_tip"),
            tip_pos,
        ),
        ui_tooltip(
            ui,
            icon_button(
                ui,
                IconName::Save,
                ButtonTone::Ghost,
                active_id
                    .filter(|_| !busy)
                    .map(|id| Message::PdfSign(PdfSignMessage::ExportProfileStart(id.to_string()))),
            ),
            t!("sign.export_profile_tip"),
            tip_pos,
        ),
        ui_tooltip(
            ui,
            icon_button(
                ui,
                IconName::FolderOpen,
                ButtonTone::Ghost,
                (!busy).then_some(Message::PdfSign(PdfSignMessage::ImportProfileStart)),
            ),
            t!("sign.import_profile_tip"),
            tip_pos,
        ),
        ui_tooltip(
            ui,
            icon_button(
                ui,
                IconName::Image,
                ButtonTone::Ghost,
                (!busy).then_some(Message::PdfSign(PdfSignMessage::ImportImageStart)),
            ),
            t!("sign.import_btn"),
            tip_pos,
        ),
        action_button(
            ui,
            batch_bar_label,
            Some(IconName::Copy),
            ButtonTone::Secondary,
            (!busy).then_some(Message::PdfSign(PdfSignMessage::Batch(
                BatchSignMessage::Open,
            ))),
        ),
    ]
    .spacing(4)
    .align_y(Vertical::Center)
}

fn view_sign_bar<'a>(app: &'a KadrjApp, ui: &UiTheme, at_top: bool) -> Element<'a, Message> {
    let tip_pos = if at_top {
        TooltipPosition::Bottom
    } else {
        TooltipPosition::Top
    };
    let narrow = app.window_size.width < ui.tokens.scaled(PDF_BAR_NARROW_WIDTH);
    let max_prof_w = if narrow {
        (app.window_size.width - ui.tokens.scaled(240.0)).max(ui.tokens.scaled(140.0))
    } else {
        (app.window_size.width - ui.tokens.scaled(500.0)).max(ui.tokens.scaled(160.0))
    };
    let mut prof_row = Row::new().spacing(5).align_y(Vertical::Center);
    for profile in app.pdf_sign.store.profiles() {
        let selected = app.pdf_sign.active_profile_id.as_deref() == Some(profile.id.as_str());
        let label = if profile.pfx_path.is_some() {
            format!("{} [PFX]", profile.name)
        } else {
            profile.name.clone()
        };
        prof_row = prof_row.push(action_button(
            ui,
            label,
            None,
            if selected {
                ButtonTone::Primary
            } else {
                ButtonTone::Secondary
            },
            Some(Message::PdfSign(PdfSignMessage::SelectProfile(
                profile.id.clone(),
            ))),
        ));
    }
    let mut bar_left = Row::new().spacing(5).align_y(Vertical::Center);
    if !app.pdf_sign.store.profiles().is_empty() {
        let prof_scroll = container(
            scrollable(prof_row)
                .direction(scrollable::Direction::Horizontal(
                    scrollable::Scrollbar::new().width(4.0).scroller_width(4.0),
                ))
                .width(Length::Shrink),
        )
        .max_width(max_prof_w);
        bar_left = bar_left.push(prof_scroll);
    }
    bar_left = bar_left.push(view_sign_bar_tools(app, ui, tip_pos));

    let footer_w = if app.pdf_sign.batch.files.is_empty() {
        190.0
    } else {
        220.0
    };
    let actions = row![
        container(view_sign_footer(app, ui, tip_pos))
            .width(Length::Fixed(ui.tokens.scaled(footer_w))),
        ui_tooltip(
            ui,
            icon_button(
                ui,
                IconName::Settings,
                ButtonTone::Ghost,
                Some(Message::OpenSettingsTab(SettingsTab::Signatures)),
            ),
            t!("sign.settings_tip"),
            tip_pos,
        ),
        ui_tooltip(
            ui,
            icon_button(
                ui,
                IconName::Close,
                ButtonTone::Ghost,
                Some(Message::PdfSign(PdfSignMessage::Close)),
            ),
            t!("btn.close"),
            tip_pos,
        ),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    let profiles_card = bar_group_card(ui, bar_left.into());
    let content: Element<'a, Message> = if narrow {
        column![profiles_card, actions]
            .spacing(6)
            .align_x(Horizontal::Center)
            .into()
    } else {
        row![
            profiles_card,
            toolbar_separator(ui, ui.tokens.scaled(18.0)),
            actions,
        ]
        .spacing(8)
        .align_y(Vertical::Center)
        .into()
    };
    pdf_bar_shell(ui, content, at_top)
}

#[must_use]
pub fn view_pdf_sign_panel<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    overlay: bool,
) -> Option<Element<'a, Message>> {
    if !app.is_pdf_sign_open() {
        return None;
    }
    let pos = app.config.ui_layout.edit_panel_position;
    if pos == EditPanelPosition::Right {
        return Some(view_sign_sidebar(app, ui, overlay));
    }
    Some(view_sign_bar(app, ui, pos == EditPanelPosition::Top))
}

#[must_use]
pub(crate) fn pfx_password_input_id() -> Id {
    Id::new("kadrj_pfx_password_input")
}

#[must_use]
pub(crate) fn view_pfx_password_dialog<'a>(
    prompt: &PfxPasswordPrompt,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let text_primary = ui.palette.text_primary.to_iced();
    let text_muted = ui.palette.text_muted.to_iced();
    let accent_sel = ui.palette.accent.to_iced_alpha(0.35);
    let input_bg = ui.palette.surface_sunken.to_iced();
    let input_border = if prompt.wrong_password {
        ui.palette.danger.to_iced()
    } else {
        ui.palette.border_strong.to_iced()
    };
    let input_radius = ui.tokens.radius.sm;
    let placeholder = t!("sign.pfx_password_placeholder").into_owned();

    let pw_field = text_input(&placeholder, &prompt.input)
        .id(pfx_password_input_id())
        .secure(true)
        .on_input(|val| Message::PdfSign(PdfSignMessage::PfxPasswordChanged(val)))
        .on_submit(Message::PdfSign(PdfSignMessage::PfxPasswordSubmit))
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
    let pw_box = container(pw_field)
        .width(Length::Fill)
        .padding(Padding::from([4.0, 8.0]))
        .style(move |_| container::Style {
            background: Some(Background::Color(input_bg)),
            border: Border {
                color: input_border,
                width: 1.0,
                radius: input_radius.into(),
            },
            ..container::Style::default()
        });

    let body_text = format!(
        "{}: «{}»",
        t!("sign.pfx_password_body"),
        prompt.profile_name
    );
    let mut body = Column::new()
        .spacing(ui.tokens.spacing.sm)
        .push(
            text(body_text)
                .size(ui.tokens.text.body)
                .color(ui.palette.text_secondary.to_iced()),
        )
        .push(pw_box);
    if prompt.wrong_password {
        body = body.push(
            text(t!("sign.cert_err_wrong_pass").into_owned())
                .size(ui.tokens.text.caption)
                .color(ui.palette.danger.to_iced()),
        );
    }

    let can_submit = !prompt.input.is_empty();
    let footer = row![
        action_button(
            ui,
            t!("edit.cancel"),
            None,
            ButtonTone::Secondary,
            Some(Message::PdfSign(PdfSignMessage::PfxPasswordCancel)),
        ),
        action_button(
            ui,
            t!("sign.pfx_password_unlock"),
            Some(IconName::Check),
            ButtonTone::Primary,
            can_submit.then_some(Message::PdfSign(PdfSignMessage::PfxPasswordSubmit)),
        ),
    ]
    .spacing(ui.tokens.spacing.sm);

    modal_dialog(
        ui,
        t!("sign.pfx_password_title"),
        body,
        footer,
        Some((
            Message::PdfSign(PdfSignMessage::PfxPasswordCancel),
            t!("btn.close").into_owned(),
        )),
    )
}
