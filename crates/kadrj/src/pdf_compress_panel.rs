//! Adaptive panels for open-PDF compression (`Right`/`Top`/`Bottom`) and
//! multi-page `TIFF -> compressed PDF` export inside the Resize & Compress panel.

use std::sync::atomic::Ordering;

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Column, Row, Space, button, column, container, opaque, row, scrollable, text};
use iced::{Background, Border, Color, Element, Length, Padding, Shadow};
use kadrj_platform::{EditPanelPosition, UiShadowLevel};
use kadrj_resizer::{MessageLocale, PdfCompressOutcome};
use kadrj_ui::{
    ButtonTone, IconName, SegmentedOption, SplitMenuItem, TooltipPosition, UiTheme, action_button,
    hairline_h, hairline_v, icon, icon_button, segmented_control, split_dropdown_button,
    text_field, toggle_switch, toolbar_separator, ui_tooltip,
};
use kadrj_viewer::{
    ActionId, PdfQualityProfile, PdfSaveMode, format_bytes_compact, format_delta_label,
};
use rust_i18n::t;

use crate::app::{KadrjApp, Message};
use crate::compress_flow::{CompressPanelState, resizer_locale};
use crate::compress_panel::{compare_toggle_button, compress_slider};
use crate::overlays::{PanelShadowKind, ui_panel_shadow};
use crate::pdf_compress_flow::PdfCompressPanelState;
use crate::pdf_export_panel::view_pdf_mode_switcher;

pub(crate) const PDF_SIDEBAR_WIDTH: f32 = 274.0;
pub(crate) const PDF_BAR_INFO_WIDTH: f32 = 224.0;
pub(crate) const PDF_BAR_NARROW_WIDTH: f32 = 1080.0;

pub(crate) fn section_label<'a>(ui: &UiTheme, label: impl Into<String>) -> Element<'a, Message> {
    text(label.into())
        .size(ui.tokens.text.micro)
        .font(ui.tokens.fonts.semibold)
        .color(ui.palette.text_muted.to_iced())
        .into()
}

pub(crate) fn section_card<'a>(
    ui: &UiTheme,
    icon_name: IconName,
    title: impl Into<String>,
    header_right: Option<Element<'a, Message>>,
    body: Element<'a, Message>,
) -> Element<'a, Message> {
    let bg = ui.palette.canvas.to_iced();
    let border_col = ui.palette.border.to_iced();
    let radius = ui.tokens.radius.md;
    let mut header = row![
        icon(
            icon_name,
            ui.tokens.scaled(13.0),
            ui.palette.text_secondary.to_iced(),
        ),
        text(title.into())
            .size(ui.tokens.text.micro)
            .font(ui.tokens.fonts.semibold)
            .color(ui.palette.text_secondary.to_iced()),
        Space::new().width(Length::Fill),
    ]
    .spacing(5)
    .align_y(Vertical::Center);
    if let Some(trailing) = header_right {
        header = header.push(trailing);
    }

    container(column![header, body].spacing(8))
        .width(Length::Fill)
        .padding(Padding::from([9.0, 10.0]))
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

pub(crate) fn bar_group_card<'a>(
    ui: &UiTheme,
    content: Element<'a, Message>,
) -> Element<'a, Message> {
    let bg = ui.palette.canvas.to_iced();
    let border_col = ui.palette.border.to_iced();
    let radius = ui.tokens.radius.sm;
    container(content)
        .padding(Padding::from([4.0, 8.0]))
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

pub(crate) fn header_icon_btn<'a>(
    ui: &UiTheme,
    icon_name: IconName,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let enabled = on_press.is_some();
    let hover_bg = ui.palette.surface_hover.to_iced();
    let fg = if enabled {
        ui.palette.text_secondary.to_iced()
    } else {
        ui.palette.text_muted.to_iced_alpha(0.45)
    };
    let fg_hover = ui.palette.text_primary.to_iced();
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
            background: Some(Background::Color(if hovered {
                hover_bg
            } else {
                Color::TRANSPARENT
            })),
            text_color: if hovered { fg_hover } else { fg },
            border: Border {
                radius: radius.into(),
                ..Border::default()
            },
            ..button::Style::default()
        }
    })
    .into()
}

fn profile_title_and_spec(profile: PdfQualityProfile, default_pair: (u32, u8)) -> (String, String) {
    let (dpi, quality) = profile.fixed_params().unwrap_or(default_pair);
    let title = match profile {
        PdfQualityProfile::Default => t!("tiff_pdf.preset_default").into_owned(),
        PdfQualityProfile::Screen => t!("pdf_compress.profile_screen").into_owned(),
        PdfQualityProfile::Print => t!("pdf_compress.profile_print").into_owned(),
        PdfQualityProfile::HighQuality => t!("pdf_compress.profile_high").into_owned(),
    };
    (title, format!("{dpi} DPI · {quality}%"))
}

fn profile_chip<'a>(
    ui: &UiTheme,
    title: String,
    spec: String,
    active: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let accent_border = ui.palette.accent_border.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.16);
    let hover_bg = ui.palette.surface_hover.to_iced();
    let border_idle = ui.palette.border.to_iced();
    let fg = if active {
        ui.palette.accent_fg.to_iced()
    } else {
        ui.palette.text_primary.to_iced()
    };
    let sub_fg = if active {
        ui.palette.accent_fg.to_iced()
    } else {
        ui.palette.text_muted.to_iced()
    };
    let radius = ui.tokens.radius.sm;

    let inner = column![
        text(title)
            .size(ui.tokens.text.caption)
            .font(if active {
                ui.tokens.fonts.semibold
            } else {
                ui.tokens.fonts.regular
            })
            .color(fg),
        text(spec)
            .size(ui.tokens.text.micro)
            .font(ui.tokens.fonts.tabular)
            .color(sub_fg),
    ]
    .spacing(1)
    .align_x(Horizontal::Center);

    button(
        container(inner)
            .width(Length::Fill)
            .align_x(Horizontal::Center),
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
                color: if active { accent_border } else { border_idle },
                width: 1.0,
                radius: radius.into(),
            },
            ..button::Style::default()
        }
    })
    .into()
}

fn view_profiles_grid<'a>(
    ui: &UiTheme,
    active_profile: Option<PdfQualityProfile>,
    default_pair: (u32, u8),
    on_select: fn(PdfQualityProfile) -> Message,
) -> Element<'a, Message> {
    let mut grid = Column::new().spacing(6);
    for pair in PdfQualityProfile::ALL.chunks(2) {
        let mut line = Row::new().spacing(6);
        for &profile in pair {
            let (title, spec) = profile_title_and_spec(profile, default_pair);
            line = line.push(profile_chip(
                ui,
                title,
                spec,
                active_profile == Some(profile),
                on_select(profile),
            ));
        }
        grid = grid.push(line);
    }
    grid.into()
}

fn view_profiles_row<'a>(
    ui: &UiTheme,
    active_profile: Option<PdfQualityProfile>,
    default_pair: (u32, u8),
    on_select: fn(PdfQualityProfile) -> Message,
) -> Element<'a, Message> {
    let mut line = Row::new().spacing(5).align_y(Vertical::Center);
    for &profile in PdfQualityProfile::ALL {
        let (title, spec) = profile_title_and_spec(profile, default_pair);
        line = line.push(
            container(profile_chip(
                ui,
                title,
                spec,
                active_profile == Some(profile),
                on_select(profile),
            ))
            .width(Length::Fixed(ui.tokens.scaled(102.0))),
        );
    }
    line.into()
}

pub(crate) fn primary_footer_button<'a>(
    ui: &UiTheme,
    icon_name: IconName,
    label: impl Into<String>,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let enabled = on_press.is_some();
    let radius = ui.tokens.radius.sm;
    let bg_idle = if enabled {
        ui.palette.accent.to_iced()
    } else {
        ui.palette.surface_sunken.to_iced()
    };
    let bg_hover = ui.palette.accent_hover.to_iced();
    let fg = if enabled {
        ui.palette.accent_text.to_iced()
    } else {
        ui.palette.text_muted.to_iced_alpha(0.6)
    };

    button(
        container(
            row![
                icon(icon_name, ui.tokens.scaled(14.0), fg),
                text(label.into())
                    .size(ui.tokens.text.caption)
                    .font(ui.tokens.fonts.semibold)
                    .color(fg),
            ]
            .spacing(6)
            .align_y(Vertical::Center),
        )
        .width(Length::Fill)
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([6.0, 10.0]))
    .on_press_maybe(on_press)
    .style(move |_, status| {
        let hovered =
            enabled && matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if hovered { bg_hover } else { bg_idle })),
            text_color: fg,
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: radius.into(),
            },
            ..button::Style::default()
        }
    })
    .into()
}

fn pdf_estimate_summary(
    ui: &UiTheme,
    panel: &PdfCompressPanelState,
    locale: MessageLocale,
) -> (String, Color, bool) {
    if let Some(err) = &panel.estimate_error {
        return (err.clone(), ui.palette.danger.to_iced(), true);
    }
    if panel.estimating {
        let pct = panel
            .estimate_progress
            .as_ref()
            .map_or(0, |prog| prog.percent.load(Ordering::Relaxed));
        let label = if pct > 0 {
            format!("{pct}%")
        } else {
            t!("compress.estimating").into_owned()
        };
        return (label, ui.palette.text_muted.to_iced(), false);
    }
    let key = panel.session.cache_key();
    if let Some((cached_key, outcome)) = &panel.cached
        && *cached_key == key
    {
        return match outcome {
            PdfCompressOutcome::Compressed {
                original_bytes,
                compressed_bytes,
                ..
            } => {
                let after_str = format_bytes_compact(*compressed_bytes, locale);
                let text_out = match format_delta_label(*original_bytes, *compressed_bytes) {
                    Some(delta) => format!("~{after_str} ({delta})"),
                    None => format!("~{after_str}"),
                };
                (text_out, ui.palette.success.to_iced(), false)
            }
            PdfCompressOutcome::NotSmaller { .. } => (
                t!("pdf_compress.not_smaller").into_owned(),
                ui.palette.text_muted.to_iced(),
                false,
            ),
        };
    }
    ("—".to_string(), ui.palette.text_muted.to_iced(), false)
}

fn pdf_save_label(panel: &PdfCompressPanelState) -> String {
    if panel.committing {
        t!("compress.saving").into_owned()
    } else {
        match panel.session.save_mode() {
            PdfSaveMode::SaveAs => t!("file.save_as").into_owned(),
            PdfSaveMode::SaveNextTo => t!("compress.save_copy_btn").into_owned(),
            PdfSaveMode::ReplaceOriginal => t!("pdf_compress.replace_btn").into_owned(),
        }
    }
}

fn pdf_save_split_button<'a>(
    ui: &UiTheme,
    panel: &PdfCompressPanelState,
    width: Length,
) -> Element<'a, Message> {
    let can_commit =
        !panel.committing && panel.save_as_generation.is_none() && panel.estimate_error.is_none();
    let save_mode = panel.session.save_mode();
    let items = vec![
        SplitMenuItem::new(
            t!("pdf_compress.save_mode_as"),
            save_mode == PdfSaveMode::SaveAs,
            Message::PdfCompressSetSaveMode(PdfSaveMode::SaveAs),
        ),
        SplitMenuItem::new(
            t!("pdf_compress.save_mode_next"),
            save_mode == PdfSaveMode::SaveNextTo,
            Message::PdfCompressSetSaveMode(PdfSaveMode::SaveNextTo),
        ),
        SplitMenuItem::new(
            t!("pdf_compress.save_mode_replace"),
            save_mode == PdfSaveMode::ReplaceOriginal,
            Message::PdfCompressSetSaveMode(PdfSaveMode::ReplaceOriginal),
        ),
    ];
    split_dropdown_button(
        ui,
        pdf_save_label(panel),
        Some(IconName::Save),
        ButtonTone::Primary,
        width,
        can_commit.then_some(Message::PdfCompressCommit),
        items,
    )
}

fn view_pdf_params_card<'a>(
    ui: &UiTheme,
    panel: &'a PdfCompressPanelState,
    show_hints: bool,
) -> Element<'a, Message> {
    let quality_pct = panel.session.quality();
    let active_profile = panel.session.active_profile();
    let custom_badge = active_profile.is_none().then(|| {
        text(t!("compress.preset_custom").into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.accent_fg.to_iced())
            .into()
    });
    let profiles_grid = view_profiles_grid(
        ui,
        active_profile,
        panel.session.default_params(),
        Message::PdfCompressApplyProfile,
    );

    let dpi_input = row![
        text_field(
            ui,
            "144",
            &panel.dpi_text,
            Length::Fill,
            ui.tokens.fonts.tabular,
            Message::PdfCompressDpiChanged,
        ),
        text("DPI")
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_muted.to_iced()),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    let quality_block = column![
        row![
            section_label(ui, t!("compress.quality")),
            Space::new().width(Length::Fill),
            text(format!("{quality_pct}%"))
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.tabular)
                .color(ui.palette.text_primary.to_iced()),
        ]
        .align_y(Vertical::Center),
        compress_slider(
            ui,
            1u8..=100u8,
            quality_pct,
            1u8,
            Message::PdfCompressSetQuality,
            Message::PdfCompressQualityReleased,
        ),
    ]
    .spacing(6);

    let mut body = column![
        profiles_grid,
        hairline_h(ui),
        section_label(ui, t!("pdf_compress.dpi")),
        dpi_input,
        quality_block,
    ]
    .spacing(8);
    if show_hints && panel.session.replace_original() {
        body = body.push(hairline_h(ui)).push(
            text(t!("compress.replace_hint").into_owned())
                .size(ui.tokens.text.micro)
                .color(ui.palette.text_muted.to_iced()),
        );
    }

    section_card(
        ui,
        IconName::FilePdf,
        t!("pdf_compress.params"),
        custom_badge,
        body.into(),
    )
}

fn view_pdf_summary_dock<'a>(
    ui: &UiTheme,
    panel: &'a PdfCompressPanelState,
    locale: MessageLocale,
) -> Element<'a, Message> {
    let bg = ui.palette.surface_sunken.to_iced();
    let border_col = ui.palette.border.to_iced();
    let radius = ui.tokens.radius.sm;
    let (est_text, est_col, is_err) = pdf_estimate_summary(ui, panel, locale);

    let mut rows = Column::new().spacing(5).push(
        row![
            section_label(ui, t!("props.pages")),
            Space::new().width(Length::Fill),
            text(panel.session.page_count().to_string())
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.tabular)
                .color(ui.palette.text_primary.to_iced()),
        ]
        .align_y(Vertical::Center),
    );
    if let Some(orig_bytes) = panel.session.original_bytes() {
        rows = rows.push(
            row![
                section_label(ui, t!("compress.original_size")),
                Space::new().width(Length::Fill),
                text(format_bytes_compact(orig_bytes, locale))
                    .size(ui.tokens.text.caption)
                    .font(ui.tokens.fonts.tabular)
                    .color(ui.palette.text_muted.to_iced()),
            ]
            .align_y(Vertical::Center),
        );
    }
    let est_label = text(est_text)
        .size(ui.tokens.text.caption)
        .wrapping(if is_err {
            text::Wrapping::WordOrGlyph
        } else {
            text::Wrapping::None
        })
        .color(est_col);
    rows = if is_err {
        rows.push(est_label)
    } else {
        rows.push(
            row![
                section_label(ui, t!("compress.result_size")),
                Space::new().width(Length::Fill),
                est_label,
            ]
            .align_y(Vertical::Center),
        )
    };

    let card = container(rows)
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
        });
    let compare_btn = compare_toggle_button(
        ui,
        panel.compare_original,
        panel
            .preview_handle
            .is_some()
            .then_some(Message::PdfCompressToggleCompare),
        true,
    );

    column![card, compare_btn].spacing(6).into()
}

pub(crate) fn view_pdf_sidebar_header<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    title_key: &'static str,
) -> Element<'a, Message> {
    container(
        row![
            icon(
                IconName::FilePdf,
                ui.tokens.scaled(15.0),
                ui.palette.text_secondary.to_iced(),
            ),
            text(t!(title_key).into_owned())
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
                    IconName::Redo,
                    app.can_redo_active()
                        .then_some(Message::TriggerAction(ActionId::Redo)),
                ),
                t!("keyact.redo"),
                TooltipPosition::Bottom,
            ),
            ui_tooltip(
                ui,
                header_icon_btn(ui, IconName::Close, Some(Message::CompressCancel)),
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

fn view_pdf_compress_sidebar<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    panel: &'a PdfCompressPanelState,
    overlay: bool,
) -> Element<'a, Message> {
    let locale = resizer_locale(app.config.resolved_language());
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
    let busy = panel.committing || panel.save_as_generation.is_some();

    let footer = container(
        row![
            ui_tooltip(
                ui,
                icon_button(
                    ui,
                    IconName::Refresh,
                    ButtonTone::Ghost,
                    (!panel.session.is_default() && !busy).then_some(Message::PdfCompressReset),
                ),
                t!("edit.reset"),
                TooltipPosition::Top,
            ),
            ui_tooltip(
                ui,
                icon_button(
                    ui,
                    IconName::Pin,
                    ButtonTone::Ghost,
                    (!busy).then_some(Message::PdfCompressSaveDefaults),
                ),
                t!("pdf_compress.pin_tip"),
                TooltipPosition::Top,
            ),
            pdf_save_split_button(ui, panel, Length::Fill),
        ]
        .spacing(6)
        .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([8.0, 10.0]));

    let body = column![
        view_pdf_mode_switcher(ui, false),
        view_pdf_params_card(ui, panel, app.config.show_hints),
    ]
    .spacing(10);
    let summary_dock = container(view_pdf_summary_dock(ui, panel, locale))
        .width(Length::Fill)
        .padding(Padding::from([8.0, 10.0]));
    let panel_box = container(
        column![
            view_pdf_sidebar_header(app, ui, "pdf_compress.title"),
            hairline_h(ui),
            scrollable(container(body).padding(10.0)).height(Length::Fill),
            hairline_h(ui),
            summary_dock,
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

fn view_pdf_bar_info<'a>(
    ui: &UiTheme,
    panel: &'a PdfCompressPanelState,
    locale: MessageLocale,
) -> Element<'a, Message> {
    let bg = ui.palette.surface_sunken.to_iced();
    let border_col = ui.palette.border.to_iced();
    let radius = ui.tokens.radius.md;
    let (est_text, est_col, is_err) = pdf_estimate_summary(ui, panel, locale);
    let orig_str = panel
        .session
        .original_bytes()
        .map_or_else(|| "—".to_string(), |b| format_bytes_compact(b, locale));
    let top_row = row![
        text(format!(
            "{} {}",
            panel.session.page_count(),
            t!("sidebar.page_n")
        ))
        .size(ui.tokens.text.caption)
        .font(ui.tokens.fonts.tabular)
        .color(ui.palette.text_primary.to_iced()),
        Space::new().width(Length::Fill),
        compare_toggle_button(
            ui,
            panel.compare_original,
            panel
                .preview_handle
                .is_some()
                .then_some(Message::PdfCompressToggleCompare),
            false,
        ),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    let est_widget = text(est_text)
        .size(ui.tokens.text.caption)
        .wrapping(if is_err {
            text::Wrapping::WordOrGlyph
        } else {
            text::Wrapping::None
        })
        .color(est_col);
    let bottom_row: Element<'a, Message> = if is_err {
        est_widget.into()
    } else {
        row![
            text(orig_str)
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.tabular)
                .color(ui.palette.text_muted.to_iced()),
            Space::new().width(Length::Fill),
            est_widget,
        ]
        .spacing(6)
        .align_y(Vertical::Center)
        .into()
    };

    container(column![top_row, hairline_h(ui), bottom_row].spacing(6))
        .width(Length::Fixed(ui.tokens.scaled(PDF_BAR_INFO_WIDTH)))
        .padding(Padding::from([7.0, 10.0]))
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

fn view_pdf_bar_actions<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    panel: &'a PdfCompressPanelState,
    tip_pos: TooltipPosition,
) -> Element<'a, Message> {
    let busy = panel.committing || panel.save_as_generation.is_some();
    row![
        ui_tooltip(
            ui,
            icon_button(
                ui,
                IconName::Undo,
                ButtonTone::Ghost,
                app.can_undo_active()
                    .then_some(Message::TriggerAction(ActionId::Undo)),
            ),
            t!("keyact.undo"),
            tip_pos,
        ),
        ui_tooltip(
            ui,
            icon_button(
                ui,
                IconName::Refresh,
                ButtonTone::Ghost,
                (!panel.session.is_default() && !busy).then_some(Message::PdfCompressReset),
            ),
            t!("edit.reset"),
            tip_pos,
        ),
        ui_tooltip(
            ui,
            icon_button(
                ui,
                IconName::Pin,
                ButtonTone::Ghost,
                (!busy).then_some(Message::PdfCompressSaveDefaults),
            ),
            t!("pdf_compress.pin_tip"),
            tip_pos,
        ),
        pdf_save_split_button(ui, panel, Length::Shrink),
        ui_tooltip(
            ui,
            icon_button(
                ui,
                IconName::Close,
                ButtonTone::Ghost,
                Some(Message::CompressCancel),
            ),
            t!("btn.close"),
            tip_pos,
        ),
    ]
    .spacing(6)
    .align_y(Vertical::Center)
    .into()
}

pub(crate) fn pdf_bar_shell<'a>(
    ui: &UiTheme,
    content: Element<'a, Message>,
    at_top: bool,
) -> Element<'a, Message> {
    let surface_bg = ui.palette.surface.to_iced();
    let shell = container(content)
        .width(Length::Fill)
        .padding(Padding::from([7.0, 12.0]))
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .style(move |_| container::Style {
            background: Some(Background::Color(surface_bg)),
            ..container::Style::default()
        });
    if at_top {
        column![shell, hairline_h(ui)].width(Length::Fill).into()
    } else {
        column![hairline_h(ui), shell].width(Length::Fill).into()
    }
}

fn view_pdf_bar_controls<'a>(
    ui: &UiTheme,
    panel: &'a PdfCompressPanelState,
) -> (Element<'a, Message>, Element<'a, Message>) {
    let quality_pct = panel.session.quality();
    let profiles = view_profiles_row(
        ui,
        panel.session.active_profile(),
        panel.session.default_params(),
        Message::PdfCompressApplyProfile,
    );
    let dpi_row = row![
        profiles,
        toolbar_separator(ui, ui.tokens.scaled(18.0)),
        text_field(
            ui,
            "144",
            &panel.dpi_text,
            Length::Fixed(ui.tokens.scaled(56.0)),
            ui.tokens.fonts.tabular,
            Message::PdfCompressDpiChanged,
        ),
        text("DPI")
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_muted.to_iced()),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    let quality_row = row![
        container(compress_slider(
            ui,
            1u8..=100u8,
            quality_pct,
            1u8,
            Message::PdfCompressSetQuality,
            Message::PdfCompressQualityReleased,
        ))
        .width(Length::Fixed(ui.tokens.scaled(96.0))),
        text(format!("{quality_pct}%"))
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.tabular)
            .color(ui.palette.text_primary.to_iced()),
    ]
    .spacing(6)
    .align_y(Vertical::Center);
    (
        bar_group_card(ui, dpi_row.into()),
        bar_group_card(ui, quality_row.into()),
    )
}

fn view_pdf_compress_bar<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    panel: &'a PdfCompressPanelState,
    at_top: bool,
) -> Element<'a, Message> {
    let locale = resizer_locale(app.config.resolved_language());
    let tip_pos = if at_top {
        TooltipPosition::Bottom
    } else {
        TooltipPosition::Top
    };
    let (params_card, quality_card) = view_pdf_bar_controls(ui, panel);
    let actions = view_pdf_bar_actions(app, ui, panel, tip_pos);
    let info_card = view_pdf_bar_info(ui, panel, locale);
    let narrow = app.window_size.width < ui.tokens.scaled(PDF_BAR_NARROW_WIDTH);
    let content: Element<'a, Message> = if narrow {
        column![
            view_pdf_mode_switcher(ui, false),
            params_card,
            quality_card,
            row![info_card, actions]
                .spacing(8)
                .align_y(Vertical::Center),
        ]
        .spacing(6)
        .align_x(Horizontal::Center)
        .into()
    } else {
        row![
            info_card,
            column![
                row![view_pdf_mode_switcher(ui, false), params_card]
                    .spacing(8)
                    .align_y(Vertical::Center),
                row![quality_card, actions]
                    .spacing(6)
                    .align_y(Vertical::Center),
            ]
            .spacing(6),
        ]
        .spacing(8)
        .align_y(Vertical::Center)
        .into()
    };

    pdf_bar_shell(ui, content, at_top)
}

#[must_use]
pub fn view_pdf_compress_panel<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    panel: &'a PdfCompressPanelState,
    overlay: bool,
) -> Element<'a, Message> {
    let pos = app.config.ui_layout.edit_panel_position;
    if pos == EditPanelPosition::Right {
        return view_pdf_compress_sidebar(app, ui, panel, overlay);
    }
    view_pdf_compress_bar(app, ui, panel, pos == EditPanelPosition::Top)
}

#[must_use]
pub fn view_tiff_mode_switcher<'a>(ui: &UiTheme, export_mode: bool) -> Element<'a, Message> {
    let opts = [
        SegmentedOption::new(false, t!("tiff_pdf.mode_pdf")),
        SegmentedOption::new(true, t!("tiff_export.mode_images")),
    ];
    segmented_control(ui, &opts, &export_mode, |is_export| {
        if is_export {
            Message::OpenTiffExport
        } else {
            Message::OpenTiffPdfExport
        }
    })
}

fn tiff_export_button_label(panel: &CompressPanelState, save_next_to: bool) -> String {
    if panel.tiff_exporting {
        t!("tiff_pdf.exporting").into_owned()
    } else if save_next_to {
        t!("tiff_pdf.export_btn").into_owned()
    } else {
        t!("tiff_pdf.save_as_btn").into_owned()
    }
}

#[must_use]
pub fn view_tiff_pdf_sidebar_body<'a>(
    ui: &UiTheme,
    panel: &'a CompressPanelState,
) -> Element<'a, Message> {
    let Some(ts) = panel.tiff_session.as_ref() else {
        return Space::new().into();
    };
    let active_profile = ts.active_profile();
    let custom_badge = active_profile.is_none().then(|| {
        text(t!("compress.preset_custom").into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.accent_fg.to_iced())
            .into()
    });
    let quality_pct = ts.effective_quality();
    let grid = view_profiles_grid(
        ui,
        active_profile,
        ts.default_params(),
        Message::TiffPdfApplyProfile,
    );

    let dpi_row = row![
        text_field(
            ui,
            "200",
            &panel.tiff_dpi_text,
            Length::Fill,
            ui.tokens.fonts.tabular,
            Message::TiffPdfDpiChanged,
        ),
        text("DPI")
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_muted.to_iced()),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    let quality_block = column![
        row![
            section_label(ui, t!("compress.quality")),
            Space::new().width(Length::Fill),
            text(format!("{quality_pct}%"))
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.tabular)
                .color(ui.palette.text_primary.to_iced()),
        ]
        .align_y(Vertical::Center),
        compress_slider(
            ui,
            1u8..=100u8,
            quality_pct,
            1u8,
            Message::TiffPdfSetQuality,
            Message::TiffPdfQualityReleased,
        ),
    ]
    .spacing(6);

    let save_row = row![
        text(t!("compress.save_next_to").into_owned())
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_primary.to_iced()),
        Space::new().width(Length::Fill),
        toggle_switch(
            ui,
            ts.save_next_to_source(),
            Some(Message::TiffPdfToggleSaveNextTo),
        ),
    ]
    .align_y(Vertical::Center);

    section_card(
        ui,
        IconName::FilePdf,
        t!("tiff_pdf.title"),
        custom_badge,
        column![
            grid,
            hairline_h(ui),
            section_label(ui, t!("pdf_compress.dpi")),
            dpi_row,
            quality_block,
            hairline_h(ui),
            save_row,
        ]
        .spacing(8)
        .into(),
    )
}

#[must_use]
pub fn view_tiff_pdf_summary_card<'a>(
    ui: &UiTheme,
    panel: &'a CompressPanelState,
    locale: MessageLocale,
) -> Element<'a, Message> {
    let Some(ts) = panel.tiff_session.as_ref() else {
        return Space::new().into();
    };
    let bg = ui.palette.surface_sunken.to_iced();
    let border_col = ui.palette.border.to_iced();
    let radius = ui.tokens.radius.sm;
    let (page_est, doc_est) = if panel.tiff_preview_in_flight.is_some() {
        (t!("compress.estimating").into_owned(), "—".to_string())
    } else if let Some(page_bytes) = panel.tiff_preview_page_bytes {
        let total_est = page_bytes.saturating_mul(ts.page_count() as u64);
        (
            format!("~{}", format_bytes_compact(page_bytes, locale)),
            format!("~{}", format_bytes_compact(total_est, locale)),
        )
    } else {
        ("—".to_string(), "—".to_string())
    };
    let rows = column![
        row![
            section_label(ui, t!("props.pages")),
            Space::new().width(Length::Fill),
            text(ts.page_count().to_string())
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.tabular)
                .color(ui.palette.text_primary.to_iced()),
        ]
        .align_y(Vertical::Center),
        row![
            section_label(ui, t!("tiff_pdf.page_estimate")),
            Space::new().width(Length::Fill),
            text(page_est)
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.tabular)
                .color(ui.palette.text_muted.to_iced()),
        ]
        .align_y(Vertical::Center),
        row![
            section_label(ui, t!("tiff_pdf.doc_estimate")),
            Space::new().width(Length::Fill),
            text(doc_est)
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.semibold)
                .color(ui.palette.accent_fg.to_iced()),
        ]
        .align_y(Vertical::Center),
    ]
    .spacing(5);

    let card = container(rows)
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
        });
    let compare_btn = compare_toggle_button(
        ui,
        panel.compare_original,
        panel
            .tiff_preview_handle
            .is_some()
            .then_some(Message::CompressToggleCompareOriginal),
        true,
    );
    column![card, compare_btn].spacing(6).into()
}

#[must_use]
pub fn view_tiff_pdf_sidebar_footer<'a>(
    ui: &UiTheme,
    panel: &'a CompressPanelState,
) -> Element<'a, Message> {
    let busy = panel.tiff_exporting || panel.tiff_save_as_generation.is_some();
    let save_next = panel
        .tiff_session
        .as_ref()
        .is_some_and(kadrj_viewer::TiffPdfExportSession::save_next_to_source);
    let can_reset = panel
        .tiff_session
        .as_ref()
        .is_some_and(|ts| !ts.is_default())
        && !busy;
    let export_label = tiff_export_button_label(panel, save_next);
    container(
        row![
            ui_tooltip(
                ui,
                icon_button(
                    ui,
                    IconName::Refresh,
                    ButtonTone::Ghost,
                    can_reset.then_some(Message::CompressReset),
                ),
                t!("edit.reset"),
                TooltipPosition::Top,
            ),
            ui_tooltip(
                ui,
                icon_button(
                    ui,
                    IconName::Pin,
                    ButtonTone::Ghost,
                    (!busy).then_some(Message::TiffPdfSaveDefaults),
                ),
                t!("tiff_pdf.pin_tip"),
                TooltipPosition::Top,
            ),
            primary_footer_button(
                ui,
                IconName::FilePdf,
                export_label,
                (!busy).then_some(Message::TiffPdfExportCommit),
            ),
        ]
        .spacing(6)
        .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([8.0, 10.0]))
    .into()
}

fn view_tiff_bar_info<'a>(
    ui: &UiTheme,
    panel: &'a CompressPanelState,
    page_count: usize,
    locale: MessageLocale,
) -> Element<'a, Message> {
    let bg = ui.palette.surface_sunken.to_iced();
    let border_col = ui.palette.border.to_iced();
    let radius = ui.tokens.radius.md;
    let est_str = if panel.tiff_preview_in_flight.is_some() {
        t!("compress.estimating").into_owned()
    } else if let Some(page_bytes) = panel.tiff_preview_page_bytes {
        let total_est = page_bytes.saturating_mul(page_count as u64);
        format!("~{}", format_bytes_compact(total_est, locale))
    } else {
        "—".to_string()
    };
    let top_row = row![
        text(format!("{page_count} {}", t!("sidebar.page_n")))
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.tabular)
            .color(ui.palette.text_primary.to_iced()),
        Space::new().width(Length::Fill),
        compare_toggle_button(
            ui,
            panel.compare_original,
            panel
                .tiff_preview_handle
                .is_some()
                .then_some(Message::CompressToggleCompareOriginal),
            false,
        ),
    ]
    .spacing(6)
    .align_y(Vertical::Center);
    let bottom_row = row![
        section_label(ui, t!("tiff_pdf.doc_estimate")),
        Space::new().width(Length::Fill),
        text(est_str)
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.semibold)
            .color(ui.palette.accent_fg.to_iced()),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    container(column![top_row, hairline_h(ui), bottom_row].spacing(6))
        .width(Length::Fixed(ui.tokens.scaled(PDF_BAR_INFO_WIDTH)))
        .padding(Padding::from([7.0, 10.0]))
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

fn view_tiff_bar_actions<'a>(
    ui: &UiTheme,
    panel: &'a CompressPanelState,
    is_default: bool,
    save_next: bool,
    tip_pos: TooltipPosition,
) -> Element<'a, Message> {
    let busy = panel.tiff_exporting || panel.tiff_save_as_generation.is_some();
    let export_label = tiff_export_button_label(panel, save_next);
    row![
        ui_tooltip(
            ui,
            icon_button(
                ui,
                IconName::Refresh,
                ButtonTone::Ghost,
                (!is_default && !busy).then_some(Message::CompressReset),
            ),
            t!("edit.reset"),
            tip_pos,
        ),
        ui_tooltip(
            ui,
            icon_button(
                ui,
                IconName::Pin,
                ButtonTone::Ghost,
                (!busy).then_some(Message::TiffPdfSaveDefaults),
            ),
            t!("tiff_pdf.pin_tip"),
            tip_pos,
        ),
        action_button(
            ui,
            export_label,
            Some(IconName::FilePdf),
            ButtonTone::Primary,
            (!busy).then_some(Message::TiffPdfExportCommit),
        ),
        ui_tooltip(
            ui,
            icon_button(
                ui,
                IconName::Close,
                ButtonTone::Ghost,
                Some(Message::CompressCancel),
            ),
            t!("btn.close"),
            tip_pos,
        ),
    ]
    .spacing(6)
    .align_y(Vertical::Center)
    .into()
}

#[must_use]
pub fn view_tiff_pdf_bar<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    panel: &'a CompressPanelState,
    at_top: bool,
) -> Element<'a, Message> {
    let Some(ts) = panel.tiff_session.as_ref() else {
        return Space::new().into();
    };
    let locale = resizer_locale(app.config.resolved_language());
    let tip_pos = if at_top {
        TooltipPosition::Bottom
    } else {
        TooltipPosition::Top
    };
    let quality_pct = ts.effective_quality();
    let profiles = view_profiles_row(
        ui,
        ts.active_profile(),
        ts.default_params(),
        Message::TiffPdfApplyProfile,
    );

    let controls_row = row![
        text_field(
            ui,
            "200",
            &panel.tiff_dpi_text,
            Length::Fixed(ui.tokens.scaled(56.0)),
            ui.tokens.fonts.tabular,
            Message::TiffPdfDpiChanged,
        ),
        text("DPI")
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_muted.to_iced()),
        toolbar_separator(ui, ui.tokens.scaled(18.0)),
        container(compress_slider(
            ui,
            1u8..=100u8,
            quality_pct,
            1u8,
            Message::TiffPdfSetQuality,
            Message::TiffPdfQualityReleased,
        ))
        .width(Length::Fixed(ui.tokens.scaled(96.0))),
        text(format!("{quality_pct}%"))
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.tabular)
            .color(ui.palette.text_primary.to_iced()),
        toolbar_separator(ui, ui.tokens.scaled(18.0)),
        text(t!("compress.save_next_to").into_owned())
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_secondary.to_iced()),
        toggle_switch(
            ui,
            ts.save_next_to_source(),
            Some(Message::TiffPdfToggleSaveNextTo),
        ),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    let actions = view_tiff_bar_actions(
        ui,
        panel,
        ts.is_default(),
        ts.save_next_to_source(),
        tip_pos,
    );
    let info_card = view_tiff_bar_info(ui, panel, ts.page_count(), locale);

    let narrow = app.window_size.width < ui.tokens.scaled(PDF_BAR_NARROW_WIDTH);
    let preset_card = bar_group_card(ui, profiles);
    let params_card = bar_group_card(ui, controls_row.into());
    let body: Element<'a, Message> = if narrow {
        column![
            view_tiff_mode_switcher(ui, false),
            preset_card,
            params_card,
            row![info_card, actions]
                .spacing(8)
                .align_y(Vertical::Center),
        ]
        .spacing(6)
        .align_x(Horizontal::Center)
        .into()
    } else {
        row![
            info_card,
            column![
                row![view_tiff_mode_switcher(ui, false), preset_card]
                    .spacing(8)
                    .align_y(Vertical::Center),
                row![params_card, actions]
                    .spacing(6)
                    .align_y(Vertical::Center),
            ]
            .spacing(6),
        ]
        .spacing(8)
        .align_y(Vertical::Center)
        .into()
    };

    let surface_bg = ui.palette.surface.to_iced();
    let shell = container(body)
        .width(Length::Fill)
        .padding(Padding::from([7.0, 12.0]))
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .style(move |_| container::Style {
            background: Some(Background::Color(surface_bg)),
            ..container::Style::default()
        });
    if at_top {
        column![shell, hairline_h(ui)].width(Length::Fill).into()
    } else {
        column![hairline_h(ui), shell].width(Length::Fill).into()
    }
}

#[must_use]
pub(crate) fn view_progress_overlay<'a>(
    ui: &UiTheme,
    shadow_level: UiShadowLevel,
    percent: u8,
    is_saving: bool,
) -> Element<'a, Message> {
    let clamped = percent.min(100);
    let scrim = ui.palette.shadow_color.to_iced_alpha(0.36);
    let card_bg = ui.palette.overlay_surface.to_iced();
    let card_border = ui.palette.overlay_border.to_iced();
    let track_bg = ui.palette.surface_sunken.to_iced();
    let accent = ui.palette.accent.to_iced();
    let label_color = ui.palette.overlay_text.to_iced();
    let radius = ui.tokens.radius.md;
    let card_shadow = ui_panel_shadow(ui, shadow_level, PanelShadowKind::Capsule);

    let filled = u16::from(clamped);
    let remaining = 100u16.saturating_sub(filled);
    let mut track_row = Row::new()
        .width(Length::Fill)
        .height(Length::Fixed(ui.tokens.scaled(6.0)));
    if filled > 0 {
        track_row = track_row.push(
            container(Space::new().width(Length::Fill).height(Length::Fill))
                .width(Length::FillPortion(filled))
                .style(move |_| container::Style {
                    background: Some(Background::Color(accent)),
                    border: Border {
                        radius: 999.0.into(),
                        ..Border::default()
                    },
                    ..container::Style::default()
                }),
        );
    }
    if remaining > 0 {
        track_row = track_row.push(Space::new().width(Length::FillPortion(remaining)));
    }
    let track = container(track_row)
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(track_bg)),
            border: Border {
                radius: 999.0.into(),
                ..Border::default()
            },
            ..container::Style::default()
        });

    let title_key = if is_saving {
        "progress.saving"
    } else {
        "progress.applying"
    };
    let header = row![
        text(t!(title_key).into_owned())
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.semibold)
            .wrapping(text::Wrapping::None)
            .color(label_color),
        Space::new().width(Length::Fill),
        text(format!("{clamped}%"))
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.tabular)
            .wrapping(text::Wrapping::None)
            .color(ui.palette.accent_fg.to_iced()),
    ]
    .spacing(12)
    .align_y(Vertical::Center);

    let card = container(column![header, track].spacing(8))
        .width(Length::Fixed(ui.tokens.scaled(292.0)))
        .padding(Padding::from([12.0, 16.0]))
        .style(move |_| container::Style {
            background: Some(Background::Color(card_bg)),
            border: Border {
                color: card_border,
                width: 1.0,
                radius: radius.into(),
            },
            shadow: card_shadow,
            ..container::Style::default()
        });

    opaque(
        container(card)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center)
            .style(move |_| container::Style {
                background: Some(Background::Color(scrim)),
                ..container::Style::default()
            }),
    )
}
