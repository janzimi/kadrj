//! Adaptive PDF signing panel (`Right` sidebar and `Top`/`Bottom` bar) with compact profile
//! switching, shared live preview, placement controls, and split-dropdown commit actions.

use iced::alignment::{Horizontal, Vertical};
use iced::widget::image::Image as ImageWidget;
use iced::widget::{
    Column, Id, Row, Space, button, column, container, opaque, row, scrollable, text, text_input,
};
use iced::{Background, Border, Color, ContentFit, Element, Length, Padding, Shadow};
use kadrj_platform::{EditPanelPosition, SignatureKind, SignatureProfile, StampTemplate};
use kadrj_ui::{
    ButtonTone, IconName, SplitMenuItem, TooltipPosition, UiTheme, action_button, hairline_h,
    hairline_v, icon, icon_button, modal_dialog, split_dropdown_button, text_field, toggle_switch,
    toolbar_separator, ui_slider, ui_tooltip,
};
use kadrj_viewer::ActionId;
use rust_i18n::t;

use super::PdfSignMessage;
use super::batch::BatchSignMessage;
use super::flow::{PfxPasswordAction, PfxPasswordPrompt};
use crate::app::{KadrjApp, Message};
use crate::overlays::{PanelShadowKind, ui_panel_shadow};
use crate::pdf_compress_panel::{
    PDF_BAR_NARROW_WIDTH, PDF_SIDEBAR_WIDTH, bar_group_card, header_icon_btn, pdf_bar_shell,
    section_card, section_label,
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
                ButtonTone::Secondary,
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

fn profile_matches_filter(profile: &SignatureProfile, query_lower: &str) -> bool {
    if query_lower.is_empty() {
        return true;
    }
    if profile.name.to_lowercase().contains(query_lower) {
        return true;
    }
    profile.stamp.as_ref().is_some_and(|stamp| {
        stamp.owner.to_lowercase().contains(query_lower)
            || stamp.organization.to_lowercase().contains(query_lower)
            || stamp.position.to_lowercase().contains(query_lower)
    })
}

fn profile_kind_badge_key(profile: &SignatureProfile) -> &'static str {
    match profile.kind {
        SignatureKind::Stamp => {
            if profile
                .stamp
                .as_ref()
                .is_some_and(|stamp| stamp.template == StampTemplate::Gost)
            {
                "sign.badge_gost"
            } else {
                "sign.badge_stamp"
            }
        }
        SignatureKind::Drawn => "sign.badge_drawn",
        SignatureKind::Image => "sign.badge_image",
    }
}

fn view_quiet_badge<'a>(ui: &UiTheme, label: String, accent: bool) -> Element<'a, Message> {
    let bg = if accent {
        ui.palette.accent.to_iced_alpha(0.16)
    } else {
        ui.palette.surface_sunken.to_iced()
    };
    let border_col = if accent {
        ui.palette.accent_border.to_iced()
    } else {
        ui.palette.border.to_iced()
    };
    let fg = if accent {
        ui.palette.accent_fg.to_iced()
    } else {
        ui.palette.text_muted.to_iced()
    };
    container(
        text(label)
            .size(ui.tokens.text.micro)
            .font(if accent {
                ui.tokens.fonts.semibold
            } else {
                ui.tokens.fonts.regular
            })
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

fn view_empty_card_button<'a>(
    ui: &UiTheme,
    label: String,
    icon_name: IconName,
    primary: bool,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let enabled = on_press.is_some();
    let pal = ui.palette;
    let (base_bg, hover_bg, pressed_bg, active_fg, active_border) = if primary {
        (
            pal.accent.to_iced(),
            pal.accent_hover.to_iced(),
            pal.accent_pressed.to_iced(),
            pal.accent_text.to_iced(),
            pal.accent_border.to_iced(),
        )
    } else {
        (
            pal.surface_raised.to_iced(),
            pal.surface_hover.to_iced(),
            pal.surface_pressed.to_iced(),
            pal.text_primary.to_iced(),
            pal.border_strong.to_iced(),
        )
    };
    let disabled_surface = pal.surface_sunken.to_iced();
    let disabled_text = pal.text_muted.to_iced();
    let disabled_border = pal.border.to_iced();
    let fg = if enabled { active_fg } else { disabled_text };
    let radius = ui.tokens.radius.md;
    let border_w = ui.tokens.control.border_width;
    let inner = row![
        icon(icon_name, ui.tokens.control.icon_sm, fg),
        text(label)
            .size(ui.tokens.text.body)
            .font(ui.tokens.fonts.medium)
            .color(fg),
    ]
    .spacing(ui.tokens.spacing.xs)
    .align_y(Vertical::Center);

    button(
        container(inner)
            .width(Length::Fill)
            .height(Length::Fixed(ui.tokens.control.height_md))
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([0.0, ui.tokens.spacing.md]))
    .on_press_maybe(on_press)
    .style(move |_, status| {
        let (bg, txt_col, border_col) = match status {
            button::Status::Active => (base_bg, active_fg, active_border),
            button::Status::Hovered => (hover_bg, active_fg, active_border),
            button::Status::Pressed => (pressed_bg, active_fg, active_border),
            button::Status::Disabled => (disabled_surface, disabled_text, disabled_border),
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: txt_col,
            border: Border {
                color: border_col,
                width: border_w,
                radius: radius.into(),
            },
            ..button::Style::default()
        }
    })
    .into()
}

fn view_empty_library_card<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let busy = app.pdf_sign.is_busy();
    let bg = ui.palette.canvas.to_iced();
    let border_col = ui.palette.border.to_iced();
    let radius = ui.tokens.radius.md;
    container(
        column![
            icon(
                IconName::Check,
                ui.tokens.scaled(26.0),
                ui.palette.accent_fg.to_iced(),
            ),
            text(t!("sign.empty_title").into_owned())
                .size(ui.tokens.text.body)
                .font(ui.tokens.fonts.semibold)
                .color(ui.palette.text_primary.to_iced())
                .width(Length::Fill)
                .align_x(Horizontal::Center),
            text(t!("sign.empty_library").into_owned())
                .size(ui.tokens.text.micro)
                .color(ui.palette.text_muted.to_iced())
                .width(Length::Fill)
                .align_x(Horizontal::Center),
            Space::new().height(Length::Fixed(4.0)),
            view_empty_card_button(
                ui,
                t!("sign.create_first_btn").into_owned(),
                IconName::UserRoundPlus,
                true,
                (!busy).then_some(Message::PdfSign(PdfSignMessage::OpenCreator)),
            ),
            view_empty_card_button(
                ui,
                t!("sign.import_kadrj_btn").into_owned(),
                IconName::FolderOpen,
                false,
                (!busy).then_some(Message::PdfSign(PdfSignMessage::ImportProfileStart)),
            ),
        ]
        .width(Length::Fill)
        .spacing(8)
        .align_x(Horizontal::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([16.0, 12.0]))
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

fn view_profile_row<'a>(
    ui: &UiTheme,
    profile: &'a SignatureProfile,
    selected: bool,
) -> Element<'a, Message> {
    let accent_border = ui.palette.accent_border.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.14);
    let hover_bg = ui.palette.surface_hover.to_iced();
    let idle_border = ui.palette.border.to_iced();
    let radius = ui.tokens.radius.sm;

    let name_el = container(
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
            .wrapping(text::Wrapping::None),
    )
    .width(Length::Fill)
    .clip(true);

    let mut content = row![name_el].spacing(4).align_y(Vertical::Center);
    if profile.pfx_path.is_some() {
        content = content.push(view_quiet_badge(ui, t!("sign.badge_ep").into_owned(), true));
    }
    content = content.push(view_quiet_badge(
        ui,
        t!(profile_kind_badge_key(profile)).into_owned(),
        false,
    ));

    button(content)
        .width(Length::Fill)
        .padding(Padding::from([5.0, 7.0]))
        .on_press(Message::PdfSign(PdfSignMessage::SelectProfile(
            profile.id.clone(),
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
                    width: 1.0,
                    radius: radius.into(),
                },
                ..button::Style::default()
            }
        })
        .into()
}

fn view_profile_preview_box<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    profile_id: &str,
    confirming_delete: bool,
) -> Element<'a, Message> {
    let handle = app
        .pdf_sign
        .active_stamp_handle
        .as_ref()
        .or_else(|| app.pdf_sign.handles.get(profile_id));
    let border_col = if confirming_delete {
        ui.palette.danger.to_iced()
    } else {
        ui.palette.border.to_iced()
    };
    if let Some(img_handle) = handle {
        container(
            ImageWidget::new(img_handle.clone())
                .width(Length::Fill)
                .height(Length::Fixed(ui.tokens.scaled(64.0)))
                .content_fit(ContentFit::Contain),
        )
        .width(Length::Fill)
        .padding(5.0)
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .style(move |_| container::Style {
            background: Some(Background::Color(Color::WHITE)),
            border: Border {
                color: border_col,
                width: 1.0,
                radius: 4.0.into(),
            },
            ..container::Style::default()
        })
        .into()
    } else {
        Space::new().height(Length::Fixed(24.0)).into()
    }
}

fn view_active_profile_preview<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    profile: &'a SignatureProfile,
) -> Element<'a, Message> {
    let busy = app.pdf_sign.is_busy();
    let confirming_delete = app.pdf_sign.pending_delete_id.as_deref() == Some(profile.id.as_str());
    let preview_shown = app.pdf_sign.show_active_preview;

    let actions = row![
        action_button(
            ui,
            t!("sign.edit_btn"),
            Some(IconName::Sliders),
            ButtonTone::Secondary,
            (!busy).then(|| Message::PdfSign(PdfSignMessage::EditProfile(profile.id.clone()))),
        ),
        Space::new().width(Length::Fill),
        ui_tooltip(
            ui,
            icon_button(
                ui,
                IconName::Image,
                if preview_shown {
                    ButtonTone::Secondary
                } else {
                    ButtonTone::Ghost
                },
                Some(Message::PdfSign(PdfSignMessage::ToggleActivePreview)),
            ),
            t!("sign.toggle_preview_tip"),
            TooltipPosition::Top,
        ),
        ui_tooltip(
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
            TooltipPosition::Top,
        ),
        ui_tooltip(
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
            TooltipPosition::Top,
        ),
    ]
    .spacing(4)
    .align_y(Vertical::Center);

    let mut block = Column::new().spacing(6).push(hairline_h(ui));
    if preview_shown {
        block = block.push(view_profile_preview_box(
            app,
            ui,
            &profile.id,
            confirming_delete,
        ));
    }
    block = block.push(actions);
    if confirming_delete {
        block = block.push(view_delete_confirm_bar(ui, profile.id.clone()));
    }
    block.into()
}

fn header_toggle_icon_btn<'a>(
    ui: &UiTheme,
    icon_name: IconName,
    active: bool,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let enabled = on_press.is_some();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.18);
    let accent_border = ui.palette.accent_border.to_iced();
    let hover_bg = ui.palette.surface_hover.to_iced();
    let fg = if enabled {
        if active {
            ui.palette.accent_fg.to_iced()
        } else {
            ui.palette.text_secondary.to_iced()
        }
    } else {
        ui.palette.text_muted.to_iced_alpha(0.45)
    };
    let fg_hover = if active {
        ui.palette.accent_fg.to_iced()
    } else {
        ui.palette.text_primary.to_iced()
    };
    let radius = ui.tokens.radius.sm;
    let side = ui.tokens.scaled(24.0);
    let icon_sz = ui.tokens.scaled(14.0);

    button(
        container(icon(icon_name, icon_sz, fg))
            .width(Length::Fixed(side))
            .height(Length::Fixed(side))
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
    )
    .padding(0)
    .on_press_maybe(on_press)
    .style(move |_, status| {
        let hovered =
            enabled && matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if active {
                accent_soft
            } else if hovered {
                hover_bg
            } else {
                Color::TRANSPARENT
            })),
            text_color: if hovered { fg_hover } else { fg },
            border: Border {
                color: if active {
                    accent_border
                } else {
                    Color::TRANSPARENT
                },
                width: if active { 1.0 } else { 0.0 },
                radius: radius.into(),
            },
            ..button::Style::default()
        }
    })
    .into()
}

fn view_profiles_header_actions<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    total_profiles: usize,
    busy: bool,
) -> Element<'a, Message> {
    let mut actions = Row::new().spacing(2).align_y(Vertical::Center);
    if total_profiles >= 7 || app.pdf_sign.show_profile_search {
        actions = actions.push(ui_tooltip(
            ui,
            header_toggle_icon_btn(
                ui,
                IconName::Search,
                app.pdf_sign.show_profile_search,
                Some(Message::PdfSign(PdfSignMessage::ToggleProfileSearch)),
            ),
            t!("sign.toggle_search_tip"),
            TooltipPosition::Bottom,
        ));
    }
    actions
        .push(ui_tooltip(
            ui,
            header_icon_btn(
                ui,
                IconName::UserRoundPlus,
                (!busy).then_some(Message::PdfSign(PdfSignMessage::OpenCreator)),
            ),
            t!("sign.create_btn"),
            TooltipPosition::Bottom,
        ))
        .push(ui_tooltip(
            ui,
            header_icon_btn(
                ui,
                IconName::FolderOpen,
                (!busy).then_some(Message::PdfSign(PdfSignMessage::ImportProfileStart)),
            ),
            t!("sign.import_profile_tip"),
            TooltipPosition::Bottom,
        ))
        .into()
}

fn view_profiles_card<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let busy = app.pdf_sign.is_busy();
    let profiles = app.pdf_sign.store.profiles();
    let query_lower = app.pdf_sign.profile_filter.trim().to_lowercase();
    let filtered: Vec<&SignatureProfile> = profiles
        .iter()
        .filter(|profile| profile_matches_filter(profile, &query_lower))
        .collect();

    let header_actions = view_profiles_header_actions(app, ui, profiles.len(), busy);

    let mut body = Column::new().spacing(6);
    if app.pdf_sign.show_profile_search {
        let ph = t!("sign.filter_placeholder").into_owned();
        let mut filter_row = row![text_field(
            ui,
            &ph,
            &app.pdf_sign.profile_filter,
            Length::Fill,
            ui.tokens.fonts.regular,
            |val| Message::PdfSign(PdfSignMessage::ProfileFilterChanged(val)),
        )]
        .spacing(4)
        .align_y(Vertical::Center);
        if !app.pdf_sign.profile_filter.is_empty() {
            filter_row = filter_row.push(icon_button(
                ui,
                IconName::Close,
                ButtonTone::Ghost,
                Some(Message::PdfSign(PdfSignMessage::ProfileFilterChanged(
                    String::new(),
                ))),
            ));
        }
        body = body.push(filter_row);
    }

    if filtered.is_empty() {
        body = body.push(
            text(t!("sign.filter_empty").into_owned())
                .size(ui.tokens.text.micro)
                .color(ui.palette.text_muted.to_iced()),
        );
    } else {
        let mut list = Column::new().spacing(4);
        for profile in &filtered {
            let selected = app.pdf_sign.active_profile_id.as_deref() == Some(profile.id.as_str());
            list = list.push(view_profile_row(ui, profile, selected));
        }
        let (scroll_threshold, list_height) = if app.pdf_sign.show_active_preview {
            (5usize, 168.0)
        } else {
            (7usize, 248.0)
        };
        let list_el: Element<'a, Message> = if filtered.len() > scroll_threshold {
            scrollable(container(list).padding(Padding {
                top: 0.0,
                right: 10.0,
                bottom: 0.0,
                left: 0.0,
            }))
            .height(Length::Fixed(ui.tokens.scaled(list_height)))
            .into()
        } else {
            list.into()
        };
        body = body.push(list_el);
    }

    if let Some(active) = app
        .pdf_sign
        .active_profile_id
        .as_deref()
        .and_then(|id| app.pdf_sign.store.get(id))
    {
        body = body.push(view_active_profile_preview(app, ui, active));
    }

    section_card(
        ui,
        IconName::Image,
        format!("{} ({})", t!("sign.profiles_title"), profiles.len()),
        Some(header_actions),
        body.into(),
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

fn view_compact_secondary_button<'a>(
    ui: &UiTheme,
    label: String,
    leading_icon: Option<IconName>,
    fill_width: bool,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let enabled = on_press.is_some();
    let pal = ui.palette;
    let base_bg = pal.surface_raised.to_iced();
    let hover_bg = pal.surface_hover.to_iced();
    let pressed_bg = pal.surface_pressed.to_iced();
    let active_fg = pal.text_primary.to_iced();
    let active_border = pal.border_strong.to_iced();
    let disabled_surface = pal.surface_sunken.to_iced();
    let disabled_text = pal.text_muted.to_iced();
    let disabled_border = pal.border.to_iced();
    let fg = if enabled { active_fg } else { disabled_text };
    let radius = ui.tokens.radius.md;
    let border_w = ui.tokens.control.border_width;
    let width = if fill_width {
        Length::Fill
    } else {
        Length::Shrink
    };
    let mut inner = Row::new()
        .spacing(ui.tokens.spacing.xs)
        .align_y(Vertical::Center);
    if let Some(icon_name) = leading_icon {
        inner = inner.push(icon(icon_name, ui.tokens.scaled(13.0), fg));
    }
    inner = inner.push(
        text(label)
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.medium)
            .color(fg)
            .wrapping(text::Wrapping::None),
    );
    button(
        container(inner)
            .width(width)
            .height(Length::Fixed(ui.tokens.control.height_md))
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
    )
    .width(width)
    .padding(Padding::from([0.0, 8.0]))
    .on_press_maybe(on_press)
    .style(move |_, status| {
        let (bg, txt_col, border_col) = match status {
            button::Status::Active => (base_bg, active_fg, active_border),
            button::Status::Hovered => (hover_bg, active_fg, active_border),
            button::Status::Pressed => (pressed_bg, active_fg, active_border),
            button::Status::Disabled => (disabled_surface, disabled_text, disabled_border),
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: txt_col,
            border: Border {
                color: border_col,
                width: border_w,
                radius: radius.into(),
            },
            ..button::Style::default()
        }
    })
    .into()
}

fn view_placement_card<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let has_profile = app.pdf_sign.active_profile_id.is_some();
    let width_pct = app.pdf_sign.placed.as_ref().map_or_else(
        || ((app.config.signatures.default_width_ratio * 100.0).round() as u8).clamp(6, 85),
        |p| ((p.rect.width * 100.0).round() as u8).clamp(6, 85),
    );
    let place_actions = row![
        view_compact_secondary_button(
            ui,
            t!("sign.place_btn").into_owned(),
            Some(IconName::Plus),
            true,
            has_profile.then_some(Message::PdfSign(PdfSignMessage::PlaceOnCurrentPage)),
        ),
        view_compact_secondary_button(
            ui,
            t!("sign.clear_btn").into_owned(),
            None,
            false,
            app.pdf_sign
                .placed
                .is_some()
                .then_some(Message::PdfSign(PdfSignMessage::ClearPlacement)),
        ),
    ]
    .width(Length::Fill)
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
    section_card(
        ui,
        IconName::Pin,
        t!("sign.placement_title"),
        None,
        body.into(),
    )
}

fn view_sign_footer<'a>(app: &'a KadrjApp, ui: &UiTheme, width: Length) -> Element<'a, Message> {
    let busy = app.pdf_sign.is_busy();
    let can_commit = app.pdf_sign.placed.is_some() && !busy;
    let auto_in_place = app.config.signatures.auto_save_on_place;
    let queued = app.pdf_sign.batch.files.len();
    let (primary_label, primary_icon, on_primary) = if queued > 0 {
        (
            format!("{} ({queued})…", t!("sign.batch_sign_all_btn")),
            Some(IconName::Copy),
            (!busy).then_some(Message::PdfSign(PdfSignMessage::Batch(
                BatchSignMessage::Open,
            ))),
        )
    } else if auto_in_place {
        (
            t!("sign.apply_btn").into_owned(),
            Some(IconName::Check),
            can_commit.then_some(Message::PdfSign(PdfSignMessage::CommitInPlace)),
        )
    } else {
        (
            t!("sign.save_copy_btn").into_owned(),
            Some(IconName::Save),
            can_commit.then_some(Message::PdfSign(PdfSignMessage::CommitSaveCopy)),
        )
    };
    let batch_label = if queued > 0 {
        format!("{} ({queued})", t!("sign.footer_mode_batch"))
    } else {
        t!("sign.footer_mode_batch").into_owned()
    };
    let mut items = Vec::new();
    if !busy {
        if can_commit {
            items.push(SplitMenuItem::new(
                t!("sign.footer_mode_in_place"),
                queued == 0 && auto_in_place,
                Message::PdfSign(PdfSignMessage::CommitInPlace),
            ));
            items.push(SplitMenuItem::new(
                t!("sign.footer_mode_copy"),
                queued == 0 && !auto_in_place,
                Message::PdfSign(PdfSignMessage::CommitSaveCopy),
            ));
        }
        items.push(SplitMenuItem::new(
            batch_label,
            queued > 0,
            Message::PdfSign(PdfSignMessage::Batch(BatchSignMessage::Open)),
        ));
    }
    split_dropdown_button(
        ui,
        primary_label,
        primary_icon,
        ButtonTone::Primary,
        width,
        on_primary,
        items,
    )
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
    let mut panel_col = column![view_sign_sidebar_header(app, ui), hairline_h(ui)]
        .width(Length::Fill)
        .height(Length::Fill);
    if app.pdf_sign.store.profiles().is_empty() {
        panel_col = panel_col.push(
            scrollable(container(view_empty_library_card(app, ui)).padding(10.0))
                .height(Length::Fill),
        );
    } else {
        let body = column![view_profiles_card(app, ui), view_placement_card(app, ui)].spacing(10);
        let footer = container(view_sign_footer(app, ui, Length::Fill))
            .width(Length::Fill)
            .padding(Padding::from([8.0, 10.0]));
        panel_col = panel_col
            .push(scrollable(container(body).padding(10.0)).height(Length::Fill))
            .push(hairline_h(ui))
            .push(footer);
    }

    let panel_box = container(panel_col)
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
    row![
        action_button(
            ui,
            t!("sign.create_btn"),
            Some(IconName::UserRoundPlus),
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
    ]
    .spacing(4)
    .align_y(Vertical::Center)
}

fn view_sign_bar_empty<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    tip_pos: TooltipPosition,
) -> Element<'a, Message> {
    let busy = app.pdf_sign.is_busy();
    row![
        action_button(
            ui,
            t!("sign.create_first_btn"),
            Some(IconName::UserRoundPlus),
            ButtonTone::Primary,
            (!busy).then_some(Message::PdfSign(PdfSignMessage::OpenCreator)),
        ),
        action_button(
            ui,
            t!("sign.import_kadrj_btn"),
            Some(IconName::FolderOpen),
            ButtonTone::Secondary,
            (!busy).then_some(Message::PdfSign(PdfSignMessage::ImportProfileStart)),
        ),
        toolbar_separator(ui, ui.tokens.scaled(18.0)),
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
    .align_y(Vertical::Center)
    .into()
}

fn view_sign_bar<'a>(app: &'a KadrjApp, ui: &UiTheme, at_top: bool) -> Element<'a, Message> {
    let tip_pos = if at_top {
        TooltipPosition::Bottom
    } else {
        TooltipPosition::Top
    };
    if app.pdf_sign.store.profiles().is_empty() {
        return pdf_bar_shell(ui, view_sign_bar_empty(app, ui, tip_pos), at_top);
    }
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
            format!("{} [{}]", profile.name, t!("sign.badge_ep"))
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
    let prof_scroll = container(
        scrollable(prof_row)
            .direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new().width(4.0).scroller_width(4.0),
            ))
            .width(Length::Shrink),
    )
    .max_width(max_prof_w);
    let bar_left = row![prof_scroll, view_sign_bar_tools(app, ui, tip_pos)]
        .spacing(5)
        .align_y(Vertical::Center);
    let actions = row![
        view_sign_footer(app, ui, Length::Shrink),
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
    let submit_label = if matches!(prompt.action, PfxPasswordAction::ExportCer(_)) {
        t!("file.save")
    } else {
        t!("sign.pfx_password_unlock")
    };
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
            submit_label,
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

#[cfg(test)]
mod tests {
    use kadrj_platform::{SignatureKind, SignatureProfile, StampFields, StampTemplate};

    use super::{profile_kind_badge_key, profile_matches_filter};

    #[test]
    fn profile_filter_matches_name_owner_and_organization() {
        let profile = SignatureProfile {
            id: "p1".to_string(),
            name: "Директор (Школа 7)".to_string(),
            kind: SignatureKind::Stamp,
            stamp: Some(StampFields {
                owner: "Иванов Иван Иванович".to_string(),
                organization: "МБОУ Школа № 7".to_string(),
                position: "Директор".to_string(),
                template: StampTemplate::Gost,
                ..StampFields::default()
            }),
            ..SignatureProfile::default()
        };
        assert!(profile_matches_filter(&profile, ""));
        assert!(profile_matches_filter(&profile, "школа 7"));
        assert!(profile_matches_filter(&profile, "иванов"));
        assert!(profile_matches_filter(&profile, "мбоу"));
        assert!(!profile_matches_filter(&profile, "бухгалтер"));
        assert_eq!(profile_kind_badge_key(&profile), "sign.badge_gost");

        let drawn = SignatureProfile {
            kind: SignatureKind::Drawn,
            ..SignatureProfile::default()
        };
        assert_eq!(profile_kind_badge_key(&drawn), "sign.badge_drawn");

        let image = SignatureProfile {
            kind: SignatureKind::Image,
            ..SignatureProfile::default()
        };
        assert_eq!(profile_kind_badge_key(&image), "sign.badge_image");
    }
}
