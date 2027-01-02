//! Adaptive multi-page `TIFF -> compressed PDF` export controls (`Right` sidebar and
//! `Top`/`Bottom` bar) shared inside the Resize & Compress panel.

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Space, column, container, row, text};
use iced::{Background, Border, Element, Length, Padding};
use kadrj_resizer::MessageLocale;
use kadrj_ui::{
    ButtonTone, IconName, SegmentedOption, TooltipPosition, UiTheme, action_button, hairline_h,
    icon_button, segmented_control, text_field, toggle_switch, toolbar_separator, ui_tooltip,
};
use kadrj_viewer::{TiffPdfExportSession, format_bytes_compact};
use rust_i18n::t;

use super::{
    PDF_BAR_INFO_WIDTH, PDF_BAR_NARROW_WIDTH, bar_group_card, pdf_bar_shell, primary_footer_button,
    section_card, section_label, view_profiles_grid, view_profiles_row,
};
use crate::app::{KadrjApp, Message};
use crate::compress_flow::{CompressPanelState, resizer_locale};
use crate::compress_panel::{compare_toggle_button, compress_slider};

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
        .is_some_and(TiffPdfExportSession::save_next_to_source);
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

    pdf_bar_shell(ui, body, at_top)
}
