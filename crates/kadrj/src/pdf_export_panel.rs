//! Adaptive `PDF -> images` export panel (`Right` sidebar and `Top`/`Bottom` bars)
//! sharing visual grammar with `pdf_compress_panel.rs` and `compress_panel.rs`.

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Column, Row, Space, button, column, container, opaque, row, scrollable, text};
use iced::{Background, Border, Color, Element, Length, Padding, Shadow};
use kadrj_pdf::{MAX_RENDER_DIM, MIN_RENDER_DIM};
use kadrj_platform::EditPanelPosition;
use kadrj_resizer::{OutputFormat, ResizeMode};
use kadrj_ui::{
    ButtonTone, DropdownOption, IconName, SegmentedOption, TooltipPosition, UiTheme, action_button,
    dropdown, hairline_h, hairline_v, icon_button, segmented_control, text_field, toggle_switch,
    toolbar_separator, ui_slider, ui_tooltip,
};
use kadrj_viewer::{
    DecodedMedia, DocExportKind, MAX_PDF_COMPRESS_DPI, MIN_PDF_COMPRESS_DPI,
    PDF_EXPORT_DPI_PRESETS, PdfExportScope, PdfExportSizeMode,
};
use rust_i18n::t;

const EXPORT_PX_PRESETS: &[u32] = &[2560, 1920, 1600, 1280, 1024, 800];
const EXPORT_PCT_PRESETS: &[u8] = &[75, 50, 25];

use crate::app::{KadrjApp, Message};
use crate::overlays::{PanelShadowKind, ui_panel_shadow};
use crate::pdf_compress_panel::{
    PDF_BAR_INFO_WIDTH, PDF_BAR_NARROW_WIDTH, PDF_SIDEBAR_WIDTH, bar_group_card, pdf_bar_shell,
    primary_footer_button, section_card, section_label, view_pdf_sidebar_header,
    view_tiff_mode_switcher,
};
use crate::pdf_export_flow::PdfExportPanelState;

#[must_use]
pub fn view_pdf_mode_switcher<'a>(ui: &UiTheme, export_mode: bool) -> Element<'a, Message> {
    let opts = [
        SegmentedOption::new(false, t!("pdf_export.mode_compress")),
        SegmentedOption::new(true, t!("pdf_export.mode_images")),
    ];
    segmented_control(ui, &opts, &export_mode, |is_export| {
        if is_export {
            Message::OpenPdfExport
        } else {
            Message::OpenPdfCompress
        }
    })
}

fn export_button_label(panel: &PdfExportPanelState) -> String {
    if panel.exporting {
        t!("pdf_export.exporting").into_owned()
    } else if panel.session.save_next_to_source() {
        t!("pdf_export.export_btn").into_owned()
    } else if panel.session.is_multipage_export() {
        t!("pdf_export.choose_folder_btn").into_owned()
    } else {
        t!("file.save_as").into_owned()
    }
}

fn dpi_preset_chip<'a>(ui: &UiTheme, dpi: u32, active: bool) -> Element<'a, Message> {
    let accent_border = ui.palette.accent_border.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.16);
    let hover_bg = ui.palette.surface_hover.to_iced();
    let border_idle = ui.palette.border.to_iced();
    let fg = if active {
        ui.palette.accent_fg.to_iced()
    } else {
        ui.palette.text_primary.to_iced()
    };
    let radius = ui.tokens.radius.sm;

    button(
        container(
            text(format!("{dpi}"))
                .size(ui.tokens.text.caption)
                .font(if active {
                    ui.tokens.fonts.semibold
                } else {
                    ui.tokens.fonts.tabular
                })
                .color(fg),
        )
        .width(Length::Fill)
        .align_x(Horizontal::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([4.0, 6.0]))
    .on_press(Message::PdfExportApplyDpiPreset(dpi))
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExportPxPreset {
    Original,
    Percent(u8),
    Px(u32),
    Custom,
}

fn current_tiff_page_dims(app: &KadrjApp) -> Option<(u32, u32)> {
    match app.active_media.as_deref()? {
        DecodedMedia::MultiPageTiff(doc) => doc.page_dimensions(app.current_page),
        _ => None,
    }
}

fn tiff_ref_side(dims: (u32, u32), mode: ResizeMode) -> u32 {
    match mode {
        ResizeMode::Width => dims.0.max(1),
        ResizeMode::Height => dims.1.max(1),
        ResizeMode::MaxSide => dims.0.max(dims.1).max(1),
    }
}

fn export_px_options_and_active(
    panel: &PdfExportPanelState,
    ref_side: Option<u32>,
) -> (Vec<DropdownOption<ExportPxPreset>>, ExportPxPreset) {
    let is_tiff = panel.session.kind() == DocExportKind::Tiff;
    let px_unit = t!("edit.unit_px");
    let mut opts = Vec::with_capacity(1 + EXPORT_PCT_PRESETS.len() + EXPORT_PX_PRESETS.len());
    if is_tiff {
        opts.push(DropdownOption::new(
            ExportPxPreset::Original,
            t!("compress.preset_original"),
        ));
        if let Some(base) = ref_side {
            for &pct in EXPORT_PCT_PRESETS {
                let scaled = ((f64::from(base) * f64::from(pct)) / 100.0).round() as u32;
                if scaled >= MIN_RENDER_DIM {
                    opts.push(DropdownOption::new(
                        ExportPxPreset::Percent(pct),
                        format!("{pct}%"),
                    ));
                }
            }
        }
    }
    for &preset_px in EXPORT_PX_PRESETS {
        if !is_tiff || ref_side.is_none_or(|base| preset_px < base) {
            opts.push(DropdownOption::new(
                ExportPxPreset::Px(preset_px),
                format!("{preset_px} {px_unit}"),
            ));
        }
    }
    let cur = panel.session.target_size();
    let selected = if is_tiff && panel.session.size_mode() == PdfExportSizeMode::Original {
        ExportPxPreset::Original
    } else if opts.iter().any(|opt| opt.value == ExportPxPreset::Px(cur)) {
        ExportPxPreset::Px(cur)
    } else if is_tiff
        && let Some(base) = ref_side
        && let Some(&pct) = EXPORT_PCT_PRESETS.iter().find(|&&pct| {
            let expected = ((f64::from(base) * f64::from(pct)) / 100.0).round() as u32;
            cur.abs_diff(expected) <= 1
        })
    {
        ExportPxPreset::Percent(pct)
    } else {
        opts.push(DropdownOption::new(
            ExportPxPreset::Custom,
            format!("{} ({cur} {px_unit})", t!("compress.preset_custom")),
        ));
        ExportPxPreset::Custom
    };
    (opts, selected)
}

fn export_px_preset_message(
    choice: ExportPxPreset,
    ref_side: Option<u32>,
    current_px: u32,
) -> Message {
    match choice {
        ExportPxPreset::Original => Message::PdfExportApplyPxTarget(None),
        ExportPxPreset::Percent(pct) => {
            let base = ref_side.unwrap_or(current_px);
            let px = ((f64::from(base) * f64::from(pct)) / 100.0).round() as u32;
            Message::PdfExportApplyPxTarget(Some(px.clamp(MIN_RENDER_DIM, MAX_RENDER_DIM)))
        }
        ExportPxPreset::Px(px) => Message::PdfExportApplyPxTarget(Some(px)),
        ExportPxPreset::Custom => Message::PdfExportApplyPxTarget(Some(current_px)),
    }
}

fn view_pdf_dpi_size_body<'a>(
    ui: &UiTheme,
    panel: &'a PdfExportPanelState,
) -> Element<'a, Message> {
    let mut chips = Row::new().spacing(6).align_y(Vertical::Center);
    for &dpi in PDF_EXPORT_DPI_PRESETS {
        chips = chips.push(dpi_preset_chip(ui, dpi, panel.session.dpi() == dpi));
    }
    let dpi_input = row![
        text_field(
            ui,
            "200",
            &panel.dpi_text,
            Length::Fill,
            ui.tokens.fonts.tabular,
            Message::PdfExportDpiChanged,
        ),
        text("DPI")
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_muted.to_iced()),
    ]
    .spacing(6)
    .align_y(Vertical::Center);
    let dpi_slider = ui_slider(
        ui,
        MIN_PDF_COMPRESS_DPI..=MAX_PDF_COMPRESS_DPI,
        panel.session.dpi(),
        1u32,
        Message::PdfExportApplyDpiPreset,
    );
    column![chips, dpi_input, dpi_slider].spacing(8).into()
}

fn view_px_size_body<'a>(
    ui: &UiTheme,
    panel: &'a PdfExportPanelState,
    tiff_dims: Option<(u32, u32)>,
) -> Element<'a, Message> {
    let is_tiff = panel.session.kind() == DocExportKind::Tiff;
    let resize_mode = panel.session.resize_mode();
    let ref_side = tiff_dims.map(|dims| tiff_ref_side(dims, resize_mode));
    let is_original = is_tiff && panel.session.size_mode() == PdfExportSizeMode::Original;
    let active_px = if is_original {
        ref_side.unwrap_or_else(|| panel.session.target_size())
    } else {
        panel.session.target_size()
    };
    let display_text = if is_original {
        active_px.to_string()
    } else {
        panel.px_text.clone()
    };
    let resize_opts = [
        SegmentedOption::new(ResizeMode::Width, t!("edit.resize_by_width"))
            .with_icon(IconName::ArrowsHorizontal),
        SegmentedOption::new(ResizeMode::Height, t!("edit.resize_by_height"))
            .with_icon(IconName::ArrowsVertical),
    ];
    let (preset_opts, selected_preset) = export_px_options_and_active(panel, ref_side);
    let current_px = panel.session.target_size();
    let px_input = row![
        text_field(
            ui,
            "1024",
            &display_text,
            Length::Fill,
            ui.tokens.fonts.tabular,
            Message::PdfExportPxChanged,
        ),
        text(t!("edit.unit_px").into_owned())
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_muted.to_iced()),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    let mut col = column![
        segmented_control(
            ui,
            &resize_opts,
            &resize_mode,
            Message::PdfExportSetResizeMode
        ),
        dropdown(
            ui,
            preset_opts,
            Some(&selected_preset),
            Length::Fill,
            move |choice| export_px_preset_message(choice, ref_side, current_px),
        ),
        px_input,
    ]
    .spacing(8);

    if is_tiff {
        if let Some(max_side) = ref_side.filter(|&side| side > MIN_RENDER_DIM) {
            let slider_val = active_px.clamp(MIN_RENDER_DIM, max_side);
            let pct = ((f64::from(slider_val) / f64::from(max_side)) * 100.0)
                .round()
                .max(1.0) as u32;
            col = col.push(
                row![
                    ui_slider(
                        ui,
                        MIN_RENDER_DIM..=max_side,
                        slider_val,
                        1u32,
                        move |val| {
                            if val >= max_side {
                                Message::PdfExportApplyPxTarget(None)
                            } else {
                                Message::PdfExportApplyPxTarget(Some(val))
                            }
                        },
                    ),
                    text(format!("{pct}%"))
                        .size(ui.tokens.text.caption)
                        .font(ui.tokens.fonts.tabular)
                        .color(ui.palette.text_secondary.to_iced()),
                ]
                .spacing(8)
                .align_y(Vertical::Center),
            );
        }
    } else {
        let max_side = MAX_RENDER_DIM.min(4096).max(active_px);
        let slider_val = active_px.clamp(MIN_RENDER_DIM, max_side);
        col = col.push(ui_slider(
            ui,
            MIN_RENDER_DIM..=max_side,
            slider_val,
            1u32,
            |val| Message::PdfExportApplyPxTarget(Some(val)),
        ));
    }
    col.into()
}

fn view_export_size_card<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    panel: &'a PdfExportPanelState,
) -> Element<'a, Message> {
    let mode_opts = match panel.session.kind() {
        DocExportKind::Pdf => [
            SegmentedOption::new(PdfExportSizeMode::Dpi, "DPI"),
            SegmentedOption::new(PdfExportSizeMode::Pixels, t!("edit.unit_px")),
        ],
        DocExportKind::Tiff => [
            SegmentedOption::new(PdfExportSizeMode::Original, t!("compress.preset_original")),
            SegmentedOption::new(PdfExportSizeMode::Pixels, t!("edit.unit_px")),
        ],
    };
    let size_mode = panel.session.size_mode();
    let body = match panel.session.kind() {
        DocExportKind::Pdf if size_mode != PdfExportSizeMode::Pixels => {
            view_pdf_dpi_size_body(ui, panel)
        }
        DocExportKind::Pdf => view_px_size_body(ui, panel, None),
        DocExportKind::Tiff => view_px_size_body(ui, panel, current_tiff_page_dims(app)),
    };
    section_card(
        ui,
        IconName::Resize,
        t!("pdf_export.size_mode"),
        Some(segmented_control(
            ui,
            &mode_opts,
            &size_mode,
            Message::PdfExportSetSizeMode,
        )),
        body,
    )
}

fn view_export_save_block<'a>(
    ui: &UiTheme,
    panel: &'a PdfExportPanelState,
) -> Element<'a, Message> {
    let mut save_col = Column::new().spacing(6);
    if panel.session.page_count() > 1 {
        let scope_opts = [
            SegmentedOption::new(PdfExportScope::CurrentPage, t!("pdf_export.scope_current")),
            SegmentedOption::new(PdfExportScope::AllPages, t!("pdf_export.scope_all")),
        ];
        let scope = panel.session.scope();
        save_col = save_col
            .push(section_label(ui, t!("pdf_export.scope")))
            .push(segmented_control(
                ui,
                &scope_opts,
                &scope,
                Message::PdfExportSetScope,
            ));
    }
    save_col = save_col.push(
        row![
            text(t!("compress.save_next_to").into_owned())
                .size(ui.tokens.text.caption)
                .color(ui.palette.text_primary.to_iced()),
            Space::new().width(Length::Fill),
            toggle_switch(
                ui,
                panel.session.save_next_to_source(),
                Some(Message::PdfExportToggleSaveNextTo),
            ),
        ]
        .align_y(Vertical::Center),
    );
    if panel.session.is_multipage_export() {
        save_col = save_col.push(
            row![
                text(t!("pdf_export.use_subfolder").into_owned())
                    .size(ui.tokens.text.caption)
                    .color(ui.palette.text_primary.to_iced()),
                Space::new().width(Length::Fill),
                toggle_switch(
                    ui,
                    panel.session.use_subfolder(),
                    Some(Message::PdfExportToggleSubfolder),
                ),
            ]
            .align_y(Vertical::Center),
        );
    }
    save_col.into()
}

fn view_export_format_card<'a>(
    ui: &UiTheme,
    panel: &'a PdfExportPanelState,
) -> Element<'a, Message> {
    let fmt_opts = [
        SegmentedOption::new(OutputFormat::Jpg, "JPG"),
        SegmentedOption::new(OutputFormat::Png, "PNG"),
        SegmentedOption::new(OutputFormat::Webp, "WebP"),
        SegmentedOption::new(OutputFormat::Avif, "AVIF"),
    ];
    let active_fmt = panel.session.format();
    let quality_pct = panel.session.quality();
    let quality_block: Element<'a, Message> = if panel.session.supports_quality() {
        column![
            row![
                section_label(ui, t!("compress.quality")),
                Space::new().width(Length::Fill),
                text(format!("{quality_pct}%"))
                    .size(ui.tokens.text.caption)
                    .font(ui.tokens.fonts.tabular)
                    .color(ui.palette.text_primary.to_iced()),
            ]
            .align_y(Vertical::Center),
            ui_slider(
                ui,
                1u8..=100u8,
                quality_pct,
                1u8,
                Message::PdfExportSetQuality
            ),
        ]
        .spacing(6)
        .into()
    } else {
        text(t!("compress.lossless_note").into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.text_muted.to_iced())
            .into()
    };

    section_card(
        ui,
        IconName::Image,
        t!("pdf_export.params"),
        None,
        column![
            segmented_control(ui, &fmt_opts, &active_fmt, Message::PdfExportSetFormat),
            quality_block,
            hairline_h(ui),
            view_export_save_block(ui, panel),
        ]
        .spacing(8)
        .into(),
    )
}

fn current_page_output_dims(app: &KadrjApp, panel: &PdfExportPanelState) -> Option<(u32, u32)> {
    match panel.session.kind() {
        DocExportKind::Pdf => {
            let metric = app
                .pdf_info
                .as_ref()?
                .pages
                .get(app.current_page)
                .copied()?;
            Some(panel.session.output_dimensions(metric))
        }
        DocExportKind::Tiff => {
            current_tiff_page_dims(app).map(|dims| panel.session.tiff_output_dimensions(dims))
        }
    }
}

fn scope_summary_text(app: &KadrjApp, panel: &PdfExportPanelState) -> String {
    let total = panel.session.page_count();
    if panel.session.is_multipage_export() {
        format!("{total} {}", t!("sidebar.page_n"))
    } else if total > 1 {
        format!(
            "{} ({} / {total})",
            t!("compress.single_page_scope"),
            app.current_page + 1
        )
    } else {
        format!("1 {}", t!("sidebar.page_n"))
    }
}

fn view_export_summary_card<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    panel: &'a PdfExportPanelState,
) -> Element<'a, Message> {
    let bg = ui.palette.surface_sunken.to_iced();
    let border_col = ui.palette.border.to_iced();
    let radius = ui.tokens.radius.sm;
    let dims_str = current_page_output_dims(app, panel).map_or_else(
        || "—".to_string(),
        |dims| format!("{} × {} px", dims.0, dims.1),
    );
    let rows = column![
        row![
            section_label(ui, t!("props.pages")),
            Space::new().width(Length::Fill),
            text(scope_summary_text(app, panel))
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.tabular)
                .color(ui.palette.text_primary.to_iced()),
        ]
        .align_y(Vertical::Center),
        row![
            section_label(ui, t!("edit.output_size")),
            Space::new().width(Length::Fill),
            text(dims_str)
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.semibold)
                .color(ui.palette.accent_fg.to_iced()),
        ]
        .align_y(Vertical::Center),
    ]
    .spacing(5);

    container(rows)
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

fn view_pdf_export_sidebar<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    panel: &'a PdfExportPanelState,
    overlay: bool,
) -> Element<'a, Message> {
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
    let busy = panel.exporting || panel.dialog_generation.is_some();
    let mode_switcher = match panel.session.kind() {
        DocExportKind::Pdf => view_pdf_mode_switcher(ui, true),
        DocExportKind::Tiff => view_tiff_mode_switcher(ui, true),
    };
    let title_key = match panel.session.kind() {
        DocExportKind::Pdf => "pdf_export.title",
        DocExportKind::Tiff => "tiff_export.title",
    };
    let body = column![
        mode_switcher,
        view_export_size_card(app, ui, panel),
        view_export_format_card(ui, panel),
    ]
    .spacing(10);
    let summary_dock = container(view_export_summary_card(app, ui, panel))
        .width(Length::Fill)
        .padding(Padding::from([8.0, 10.0]));
    let footer = container(
        row![
            ui_tooltip(
                ui,
                icon_button(
                    ui,
                    IconName::Refresh,
                    ButtonTone::Ghost,
                    (!panel.session.is_default() && !busy).then_some(Message::PdfExportReset),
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
                    (!busy).then_some(Message::PdfExportSaveDefaults),
                ),
                t!("pdf_export.pin_tip"),
                TooltipPosition::Top,
            ),
            primary_footer_button(
                ui,
                IconName::Image,
                export_button_label(panel),
                (!busy).then_some(Message::PdfExportCommit),
            ),
        ]
        .spacing(6)
        .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([8.0, 10.0]));

    let panel_box = container(
        column![
            view_pdf_sidebar_header(app, ui, title_key),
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

fn view_export_bar_format_card<'a>(
    ui: &UiTheme,
    panel: &'a PdfExportPanelState,
) -> Element<'a, Message> {
    let fmt_opts = [
        SegmentedOption::new(OutputFormat::Jpg, "JPG"),
        SegmentedOption::new(OutputFormat::Png, "PNG"),
        SegmentedOption::new(OutputFormat::Webp, "WebP"),
        SegmentedOption::new(OutputFormat::Avif, "AVIF"),
    ];
    let active_fmt = panel.session.format();
    let quality_pct = panel.session.quality();
    let mut fmt_row = Row::new()
        .spacing(6)
        .align_y(Vertical::Center)
        .push(segmented_control(
            ui,
            &fmt_opts,
            &active_fmt,
            Message::PdfExportSetFormat,
        ));
    if panel.session.supports_quality() {
        fmt_row = fmt_row
            .push(
                container(ui_slider(
                    ui,
                    1u8..=100u8,
                    quality_pct,
                    1u8,
                    Message::PdfExportSetQuality,
                ))
                .width(Length::Fixed(ui.tokens.scaled(86.0))),
            )
            .push(
                text(format!("{quality_pct}%"))
                    .size(ui.tokens.text.caption)
                    .font(ui.tokens.fonts.tabular)
                    .color(ui.palette.text_primary.to_iced()),
            );
    }
    bar_group_card(ui, fmt_row.into())
}

fn view_export_bar_size_card<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    panel: &'a PdfExportPanelState,
    compact: bool,
) -> Element<'a, Message> {
    let mode_opts = match panel.session.kind() {
        DocExportKind::Pdf => [
            SegmentedOption::new(PdfExportSizeMode::Dpi, "DPI"),
            SegmentedOption::new(PdfExportSizeMode::Pixels, "px"),
        ],
        DocExportKind::Tiff => [
            SegmentedOption::new(PdfExportSizeMode::Original, "100%"),
            SegmentedOption::new(PdfExportSizeMode::Pixels, "px"),
        ],
    };
    let size_mode = panel.session.size_mode();
    let mode_ctrl = segmented_control(ui, &mode_opts, &size_mode, Message::PdfExportSetSizeMode);
    let tiff_ref = (panel.session.kind() == DocExportKind::Tiff)
        .then(|| {
            current_tiff_page_dims(app).map(|dims| tiff_ref_side(dims, panel.session.resize_mode()))
        })
        .flatten();
    let content: Element<'a, Message> = match size_mode {
        PdfExportSizeMode::Original => {
            let (opts, selected) = export_px_options_and_active(panel, tiff_ref);
            let cur_px = panel.session.target_size();
            row![
                mode_ctrl,
                dropdown(
                    ui,
                    opts,
                    Some(&selected),
                    Length::Fixed(ui.tokens.scaled(116.0)),
                    move |choice| export_px_preset_message(choice, tiff_ref, cur_px),
                ),
            ]
            .spacing(6)
            .align_y(Vertical::Center)
            .into()
        }
        PdfExportSizeMode::Dpi => row![
            mode_ctrl,
            text_field(
                ui,
                "200",
                &panel.dpi_text,
                Length::Fixed(ui.tokens.scaled(54.0)),
                ui.tokens.fonts.tabular,
                Message::PdfExportDpiChanged,
            ),
            text("DPI")
                .size(ui.tokens.text.caption)
                .color(ui.palette.text_muted.to_iced()),
        ]
        .spacing(6)
        .align_y(Vertical::Center)
        .into(),
        PdfExportSizeMode::Pixels => {
            let resize_opts = [
                SegmentedOption::new(ResizeMode::Width, t!("edit.resize_by_width"))
                    .with_icon(IconName::ArrowsHorizontal),
                SegmentedOption::new(ResizeMode::Height, t!("edit.resize_by_height"))
                    .with_icon(IconName::ArrowsVertical),
            ];
            let resize_mode = panel.session.resize_mode();
            let (opts, selected) = export_px_options_and_active(panel, tiff_ref);
            let cur_px = panel.session.target_size();
            let axis_row = row![
                mode_ctrl,
                segmented_control(
                    ui,
                    &resize_opts,
                    &resize_mode,
                    Message::PdfExportSetResizeMode,
                ),
            ]
            .spacing(6)
            .align_y(Vertical::Center);
            let input_row = row![
                dropdown(
                    ui,
                    opts,
                    Some(&selected),
                    Length::Fixed(ui.tokens.scaled(116.0)),
                    move |choice| export_px_preset_message(choice, tiff_ref, cur_px),
                ),
                text_field(
                    ui,
                    "1024",
                    &panel.px_text,
                    Length::Fixed(ui.tokens.scaled(62.0)),
                    ui.tokens.fonts.tabular,
                    Message::PdfExportPxChanged,
                ),
                text(t!("edit.unit_px").into_owned())
                    .size(ui.tokens.text.caption)
                    .color(ui.palette.text_muted.to_iced()),
            ]
            .spacing(6)
            .align_y(Vertical::Center);
            if compact {
                column![axis_row, input_row]
                    .spacing(6)
                    .align_x(Horizontal::Center)
                    .into()
            } else {
                row![axis_row, input_row]
                    .spacing(6)
                    .align_y(Vertical::Center)
                    .into()
            }
        }
    };
    bar_group_card(ui, content)
}

fn view_export_bar_dest_card<'a>(
    ui: &UiTheme,
    panel: &'a PdfExportPanelState,
    compact: bool,
) -> Element<'a, Message> {
    let mut toggles = Row::new()
        .spacing(6)
        .align_y(Vertical::Center)
        .push(
            text(t!("compress.save_next_to").into_owned())
                .size(ui.tokens.text.caption)
                .color(ui.palette.text_secondary.to_iced()),
        )
        .push(toggle_switch(
            ui,
            panel.session.save_next_to_source(),
            Some(Message::PdfExportToggleSaveNextTo),
        ));
    if panel.session.is_multipage_export() {
        toggles = toggles
            .push(toolbar_separator(ui, ui.tokens.scaled(18.0)))
            .push(
                text(t!("pdf_export.use_subfolder").into_owned())
                    .size(ui.tokens.text.caption)
                    .color(ui.palette.text_secondary.to_iced()),
            )
            .push(toggle_switch(
                ui,
                panel.session.use_subfolder(),
                Some(Message::PdfExportToggleSubfolder),
            ));
    }
    if panel.session.page_count() <= 1 {
        return bar_group_card(ui, toggles.into());
    }
    let scope_opts = [
        SegmentedOption::new(PdfExportScope::CurrentPage, t!("pdf_export.scope_current")),
        SegmentedOption::new(PdfExportScope::AllPages, t!("pdf_export.scope_all")),
    ];
    let scope = panel.session.scope();
    let scope_ctrl = segmented_control(ui, &scope_opts, &scope, Message::PdfExportSetScope);
    let content: Element<'a, Message> = if compact {
        column![scope_ctrl, toggles]
            .spacing(6)
            .align_x(Horizontal::Center)
            .into()
    } else {
        row![
            scope_ctrl,
            toolbar_separator(ui, ui.tokens.scaled(18.0)),
            toggles,
        ]
        .spacing(6)
        .align_y(Vertical::Center)
        .into()
    };
    bar_group_card(ui, content)
}

fn view_export_bar_actions<'a>(
    ui: &UiTheme,
    panel: &'a PdfExportPanelState,
    tip_pos: TooltipPosition,
) -> Element<'a, Message> {
    let busy = panel.exporting || panel.dialog_generation.is_some();
    row![
        ui_tooltip(
            ui,
            icon_button(
                ui,
                IconName::Refresh,
                ButtonTone::Ghost,
                (!panel.session.is_default() && !busy).then_some(Message::PdfExportReset),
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
                (!busy).then_some(Message::PdfExportSaveDefaults),
            ),
            t!("pdf_export.pin_tip"),
            tip_pos,
        ),
        action_button(
            ui,
            export_button_label(panel),
            Some(IconName::Image),
            ButtonTone::Primary,
            (!busy).then_some(Message::PdfExportCommit),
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

fn view_pdf_export_bar<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    panel: &'a PdfExportPanelState,
    at_top: bool,
) -> Element<'a, Message> {
    let tip_pos = if at_top {
        TooltipPosition::Bottom
    } else {
        TooltipPosition::Top
    };
    let narrow = app.window_size.width < ui.tokens.scaled(PDF_BAR_NARROW_WIDTH);
    let fmt_card = view_export_bar_format_card(ui, panel);
    let size_card = view_export_bar_size_card(app, ui, panel, narrow);
    let dest_card = view_export_bar_dest_card(ui, panel, narrow);
    let actions = view_export_bar_actions(ui, panel, tip_pos);
    let info_card = container(view_export_summary_card(app, ui, panel))
        .width(Length::Fixed(ui.tokens.scaled(PDF_BAR_INFO_WIDTH)));
    let mode_switcher = match panel.session.kind() {
        DocExportKind::Pdf => view_pdf_mode_switcher(ui, true),
        DocExportKind::Tiff => view_tiff_mode_switcher(ui, true),
    };
    let body: Element<'a, Message> = if narrow {
        column![
            mode_switcher,
            fmt_card,
            size_card,
            dest_card,
            row![info_card, actions]
                .spacing(8)
                .align_y(Vertical::Center),
        ]
        .spacing(6)
        .align_x(Horizontal::Center)
        .into()
    } else {
        let controls: Element<'a, Message> =
            if panel.session.size_mode() == PdfExportSizeMode::Pixels {
                column![
                    row![mode_switcher, fmt_card]
                        .spacing(8)
                        .align_y(Vertical::Center),
                    size_card,
                    row![dest_card, actions]
                        .spacing(6)
                        .align_y(Vertical::Center),
                ]
                .spacing(6)
                .into()
            } else {
                column![
                    row![mode_switcher, fmt_card, size_card]
                        .spacing(8)
                        .align_y(Vertical::Center),
                    row![dest_card, actions]
                        .spacing(6)
                        .align_y(Vertical::Center),
                ]
                .spacing(6)
                .into()
            };
        row![info_card, controls,]
            .spacing(8)
            .align_y(Vertical::Center)
            .into()
    };
    pdf_bar_shell(ui, body, at_top)
}

#[must_use]
pub fn view_pdf_export_panel<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    panel: &'a PdfExportPanelState,
    overlay: bool,
) -> Element<'a, Message> {
    let pos = app.config.ui_layout.edit_panel_position;
    if pos == EditPanelPosition::Right {
        return view_pdf_export_sidebar(app, ui, panel, overlay);
    }
    view_pdf_export_bar(app, ui, panel, pos == EditPanelPosition::Top)
}
