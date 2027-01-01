//! Appearance step (`Stamp` / `Draw` / `Image`) and pinned live preview pane for the creator.

use iced::alignment::{Horizontal, Vertical};
use iced::widget::image::Image as ImageWidget;
use iced::widget::{Column, Row, Space, button, column, container, row, scrollable, text};
use iced::{Background, Border, Color, ContentFit, Element, Length, Padding};
use kadrj_platform::StampTemplate;
use kadrj_ui::{
    ButtonTone, IconName, SegmentedOption, UiTheme, action_button, hairline_v, icon,
    segmented_control, text_field, toggle_switch,
};
use rust_i18n::t;

use super::draw_view::{view_color_swatches, view_draw_tab};
use super::{
    CreatorTab, EditorTab, PdfSignCreatorMessage, PdfSignCreatorState, StampFieldToggle,
    StampFontPreset, StampPreset, wrap_msg,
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

fn view_quiet_chip<'a>(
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
    button(
        container(
            text(label)
                .size(ui.tokens.text.micro)
                .font(if active {
                    ui.tokens.fonts.semibold
                } else {
                    ui.tokens.fonts.regular
                })
                .color(fg),
        )
        .width(Length::Fill)
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([5.0, 8.0]))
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

fn view_template_selector<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let row_one = [
        (StampTemplate::Classic, "sign.tpl_classic"),
        (StampTemplate::Gost, "sign.tpl_gost"),
        (StampTemplate::WithBadge, "sign.tpl_badge"),
    ];
    let row_two = [
        (StampTemplate::Combined, "sign.tpl_combined"),
        (StampTemplate::Compact, "sign.tpl_compact"),
    ];
    let build_row = |items: &[(StampTemplate, &'static str)]| -> Element<'a, Message> {
        let mut line = Row::new().spacing(6).align_y(Vertical::Center);
        for &(tpl, key) in items {
            line = line.push(view_quiet_chip(
                ui,
                t!(key).into_owned(),
                creator.template == tpl,
                wrap_msg(PdfSignCreatorMessage::SetTemplate(tpl)),
            ));
        }
        line.into()
    };
    column![
        text(t!("sign.template_label").into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.text_muted.to_iced()),
        build_row(&row_one),
        build_row(&row_two),
    ]
    .spacing(5)
    .into()
}

fn view_stamp_presets<'a>(creator: &'a PdfSignCreatorState, ui: &UiTheme) -> Element<'a, Message> {
    let mut grid = Column::new().spacing(5);
    for pair in StampPreset::ALL.chunks(2) {
        let mut line = Row::new().spacing(6).align_y(Vertical::Center);
        for &preset in pair {
            line = line.push(view_quiet_chip(
                ui,
                t!(preset.label_key()).into_owned(),
                creator.active_preset == Some(preset),
                wrap_msg(PdfSignCreatorMessage::ApplyPreset(preset)),
            ));
        }
        grid = grid.push(line);
    }
    column![
        text(t!("sign.presets_label").into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.text_muted.to_iced()),
        grid,
    ]
    .spacing(5)
    .into()
}

fn view_field_toggle_chip<'a>(
    ui: &UiTheme,
    label: String,
    active: bool,
    has_value: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let accent_border = ui.palette.accent_border.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.16);
    let hover_bg = ui.palette.surface_hover.to_iced();
    let sunken_bg = ui.palette.surface_sunken.to_iced();
    let idle_border = ui.palette.border.to_iced();
    let fg = if active && has_value {
        ui.palette.accent_fg.to_iced()
    } else if has_value {
        ui.palette.text_secondary.to_iced()
    } else {
        ui.palette.text_muted.to_iced()
    };
    let radius = ui.tokens.radius.sm;
    let mut content = Row::new().spacing(4).align_y(Vertical::Center);
    if active {
        content = content.push(icon(IconName::Check, ui.tokens.scaled(11.0), fg));
    }
    content = content.push(
        text(label)
            .size(ui.tokens.text.micro)
            .font(if active && has_value {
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
        let bg = if active && has_value {
            accent_soft
        } else if hovered {
            hover_bg
        } else if active {
            sunken_bg
        } else {
            Color::TRANSPARENT
        };
        let border_col = if active && has_value {
            accent_border
        } else {
            idle_border
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: fg,
            border: Border {
                color: border_col,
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
                creator.field_has_value(field),
                wrap_msg(PdfSignCreatorMessage::ToggleField(field)),
            ));
        }
        line.into()
    };
    let has_dimmed = StampFieldToggle::ROW_MAIN
        .iter()
        .chain(StampFieldToggle::ROW_META.iter())
        .any(|&field| creator.is_field_visible(field) && !creator.field_has_value(field));
    let mut col = column![
        text(t!("sign.visible_fields_label").into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.text_muted.to_iced()),
        build_row(StampFieldToggle::ROW_MAIN),
        build_row(StampFieldToggle::ROW_META),
    ]
    .spacing(5);
    if has_dimmed {
        col = col.push(
            text(t!("sign.empty_fields_hint").into_owned())
                .size(ui.tokens.text.micro)
                .color(ui.palette.text_muted.to_iced()),
        );
    }
    col.into()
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
    let bg_toggle_row = row![
        text(t!("sign.remove_white_bg").into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.text_secondary.to_iced()),
        Space::new().width(Length::Fill),
        toggle_switch(
            ui,
            creator.remove_white_bg,
            Some(wrap_msg(PdfSignCreatorMessage::ToggleRemoveWhiteBg)),
        ),
    ]
    .align_y(Vertical::Center);
    column![
        actions,
        bg_toggle_row,
        text(t!(status_key).into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.text_muted.to_iced()),
    ]
    .spacing(6)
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

fn view_stamp_tab<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
    busy: bool,
) -> Element<'a, Message> {
    let mut body = column![
        view_template_selector(creator, ui),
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
        view_visible_fields_chips(creator, ui),
    ]
    .spacing(10);

    if creator.template == StampTemplate::Combined {
        body = body.push(view_combined_facsimile_row(creator, ui, busy));
    }
    body.into()
}

fn view_image_tab<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
    busy: bool,
) -> Element<'a, Message> {
    column![
        text(t!("sign.image_hint").into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.text_muted.to_iced()),
        action_button(
            ui,
            t!("sign.pick_image_btn"),
            Some(IconName::FolderOpen),
            ButtonTone::Secondary,
            (!busy).then(|| wrap_msg(PdfSignCreatorMessage::PickProfileImageStart)),
        ),
        row![
            text(t!("sign.remove_white_bg").into_owned())
                .size(ui.tokens.text.caption)
                .color(ui.palette.text_secondary.to_iced()),
            Space::new().width(Length::Fill),
            toggle_switch(
                ui,
                creator.remove_white_bg,
                Some(wrap_msg(PdfSignCreatorMessage::ToggleRemoveWhiteBg)),
            ),
        ]
        .align_y(Vertical::Center),
    ]
    .spacing(10)
    .into()
}

fn view_preview_status_badge<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let has_cert = creator.has_attached_pfx() || creator.pending_create_pfx;
    let bg = if has_cert {
        ui.palette.accent.to_iced_alpha(0.16)
    } else {
        ui.palette.surface_sunken.to_iced()
    };
    let border_col = if has_cert {
        ui.palette.accent_border.to_iced()
    } else {
        ui.palette.border.to_iced()
    };
    let fg = if has_cert {
        ui.palette.accent_fg.to_iced()
    } else {
        ui.palette.text_muted.to_iced()
    };
    let label = if has_cert {
        t!("sign.badge_ep").into_owned()
    } else {
        t!("sign.badge_visual").into_owned()
    };
    container(
        text(label)
            .size(ui.tokens.text.micro)
            .font(if has_cert {
                ui.tokens.fonts.semibold
            } else {
                ui.tokens.fonts.regular
            })
            .color(fg),
    )
    .padding(Padding::from([1.0, 6.0]))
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

fn view_live_preview_pane<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
    tall: bool,
) -> Element<'a, Message> {
    let handle = match creator.tab {
        CreatorTab::Stamp => creator.preview_handle.as_ref(),
        CreatorTab::Image => creator.image_preview_handle.as_ref(),
        CreatorTab::Draw => None,
    };
    let border_col = ui.palette.border.to_iced();
    let card_inner: Element<'a, Message> = if let Some(img_handle) = handle {
        ImageWidget::new(img_handle.clone())
            .width(Length::Fill)
            .height(if tall {
                Length::Fill
            } else {
                Length::Fixed(ui.tokens.scaled(104.0))
            })
            .content_fit(ContentFit::Contain)
            .into()
    } else {
        text(t!("sign.image_hint").into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.text_muted.to_iced())
            .into()
    };
    let preview_card = container(card_inner)
        .width(Length::Fill)
        .height(if tall {
            Length::Fill
        } else {
            Length::Shrink
        })
        .padding(10.0)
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
        });

    let header = row![
        text(t!("sign.preview_title").into_owned())
            .size(ui.tokens.text.micro)
            .font(ui.tokens.fonts.semibold)
            .color(ui.palette.text_secondary.to_iced()),
        Space::new().width(Length::Fill),
        view_preview_status_badge(creator, ui),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    let mut col = column![header, preview_card].spacing(8);
    if tall {
        if !creator.profile_name.trim().is_empty() {
            col = col.push(
                text(&creator.profile_name)
                    .size(ui.tokens.text.caption)
                    .font(ui.tokens.fonts.semibold)
                    .color(ui.palette.text_primary.to_iced()),
            );
        }
        let note = if let Some(summary) = &creator.cert_summary {
            summary.clone()
        } else if creator.pending_create_pfx {
            t!("sign.cert_pending_status").into_owned()
        } else {
            t!("sign.visual_only_short").into_owned()
        };
        col = col.push(
            text(note)
                .size(ui.tokens.text.micro)
                .color(ui.palette.text_muted.to_iced()),
        );
    }
    container(col)
        .width(if tall {
            Length::FillPortion(5)
        } else {
            Length::Fill
        })
        .height(if tall { Length::Fill } else { Length::Shrink })
        .into()
}

pub(super) fn view_appearance_screen<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
    modal_height: f32,
    wide_split: bool,
    busy: bool,
) -> Element<'a, Message> {
    let tab_opts = [
        SegmentedOption::new(CreatorTab::Stamp, t!("sign.tab_stamp")),
        SegmentedOption::new(CreatorTab::Draw, t!("sign.tab_draw")),
        SegmentedOption::new(CreatorTab::Image, t!("sign.tab_image")),
    ];
    let mut root = Column::new().spacing(10).height(Length::Fill);
    if creator.editing_id.is_some() {
        let editor_opts = [
            SegmentedOption::new(EditorTab::DataAndCert, t!("sign.editor_tab_data")),
            SegmentedOption::new(EditorTab::Appearance, t!("sign.editor_tab_appearance")),
        ];
        root = root.push(segmented_control(
            ui,
            &editor_opts,
            &creator.editor_tab,
            |tab| wrap_msg(PdfSignCreatorMessage::SetEditorTab(tab)),
        ));
    }
    root = root.push(segmented_control(ui, &tab_opts, &creator.tab, |tab| {
        wrap_msg(PdfSignCreatorMessage::SetTab(tab))
    }));

    let content_area: Element<'a, Message> = match creator.tab {
        CreatorTab::Draw => scrollable(view_draw_tab(creator, ui, modal_height))
            .height(Length::Fill)
            .into(),
        CreatorTab::Stamp | CreatorTab::Image => {
            let controls = if creator.tab == CreatorTab::Stamp {
                view_stamp_tab(creator, ui, busy)
            } else {
                view_image_tab(creator, ui, busy)
            };
            if wide_split {
                row![
                    scrollable(container(controls).padding(Padding {
                        top: 0.0,
                        right: 6.0,
                        bottom: 0.0,
                        left: 0.0,
                    }))
                    .width(Length::FillPortion(7))
                    .height(Length::Fill),
                    hairline_v(ui),
                    view_live_preview_pane(creator, ui, true),
                ]
                .spacing(12)
                .height(Length::Fill)
                .into()
            } else {
                column![
                    view_live_preview_pane(creator, ui, false),
                    scrollable(controls).height(Length::Fill),
                ]
                .spacing(10)
                .height(Length::Fill)
                .into()
            }
        }
    };
    root = root.push(content_area);
    if let Some(err) = &creator.error {
        root = root.push(
            text(err)
                .size(ui.tokens.text.caption)
                .color(ui.palette.danger.to_iced()),
        );
    }
    root.into()
}
