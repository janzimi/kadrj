//! Popover menus (`File`, `QAT`, `Zoom`, `PdfModes`, `More`, `Context`, `Help`, `SlideshowInterval`).

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Column, Row, Space, button, container, mouse_area, opaque, row, slider, text};
use iced::{Background, Border, Color, Element, Length, Padding};
use kadrj_platform::{ActionPlacement, BottomBarStyle, PdfReadingMode, PdfViewMode, UiShadowLevel};
use kadrj_ui::{IconName, UiTheme, divider, icon, ui_slider};
use kadrj_viewer::{
    ActionId, DecodedMedia, QatActionId, ToolActionId, ZoomMode, active_qat_actions,
};
use rust_i18n::t;

use crate::app::{KadrjApp, Message, PopoverKind, pdf_reading_mode_label_key};
use crate::bottom_bar::{pdf_mode_icon, tool_icon};
use crate::settings_view::SettingsTab;
use crate::top_bar::qat_icon;

use super::{
    ActiveMediaClass, PanelShadowKind, active_media_class, qat_label, tool_label, ui_panel_shadow,
    visible_tools_in_placement,
};

const SLIDESHOW_INTERVALS: &[u16] = &[2, 3, 5, 10, 15, 30];
const URL_RELEASES: &str = "https://github.com/janzimi/kadrj/releases";
const URL_ISSUES: &str = "https://github.com/janzimi/kadrj/issues";
const URL_LICENSES: &str = "https://github.com/janzimi/kadrj/blob/main/THIRD_PARTY_NOTICES.md";

fn pop_item<'a>(
    ui: &UiTheme,
    leading_icon: Option<IconName>,
    label: impl Into<String>,
    shortcut: Option<&'static str>,
    checked: bool,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let hover_bg = ui.palette.surface_hover.to_iced();
    let accent = ui.palette.accent_fg.to_iced();
    let text_col = if on_press.is_none() {
        ui.palette.text_muted.to_iced()
    } else if checked {
        accent
    } else {
        ui.palette.text_primary.to_iced()
    };
    let icon_col = if on_press.is_none() {
        ui.palette.text_muted.to_iced()
    } else if checked {
        accent
    } else {
        ui.palette.text_secondary.to_iced()
    };

    let left_slot: Element<'a, Message> = if let Some(name) = leading_icon {
        icon(name, ui.tokens.scaled(14.0), icon_col).into()
    } else if checked {
        icon(IconName::Check, ui.tokens.scaled(13.0), accent).into()
    } else {
        Space::new().into()
    };
    let mut content = Row::new().spacing(8).align_y(Vertical::Center);
    content = content.push(
        container(left_slot)
            .width(Length::Fixed(ui.tokens.scaled(16.0)))
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
    );
    content = content
        .push(
            text(label.into())
                .size(ui.tokens.text.caption)
                .font(if checked {
                    ui.tokens.fonts.semibold
                } else {
                    ui.tokens.fonts.regular
                })
                .color(text_col),
        )
        .push(Space::new().width(Length::Fill));
    if checked && leading_icon.is_some() {
        content = content.push(icon(IconName::Check, ui.tokens.scaled(13.0), accent));
    }
    if let Some(sc) = shortcut {
        content = content.push(
            text(sc)
                .size(ui.tokens.text.micro)
                .font(ui.tokens.fonts.mono)
                .color(ui.palette.text_muted.to_iced()),
        );
    }

    button(content)
        .width(Length::Fill)
        .padding(Padding::from([5.0, 10.0]))
        .on_press_maybe(on_press)
        .style(move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: Some(Background::Color(if hovered {
                    hover_bg
                } else {
                    Color::TRANSPARENT
                })),
                text_color: text_col,
                border: Border {
                    radius: 6.0.into(),
                    ..Border::default()
                },
                ..button::Style::default()
            }
        })
        .into()
}

fn popover_shell<'a>(
    ui: &UiTheme,
    shadow_level: UiShadowLevel,
    items: Vec<Element<'a, Message>>,
    align_x: Horizontal,
    align_y: Vertical,
    pad: Padding,
) -> Element<'a, Message> {
    popover_shell_sized(ui, shadow_level, items, align_x, align_y, pad, 268.0)
}

fn popover_shell_sized<'a>(
    ui: &UiTheme,
    shadow_level: UiShadowLevel,
    items: Vec<Element<'a, Message>>,
    align_x: Horizontal,
    align_y: Vertical,
    pad: Padding,
    panel_width: f32,
) -> Element<'a, Message> {
    let bg = ui.palette.surface_raised.to_iced();
    let border_col = ui.palette.border_strong.to_iced();
    let shadow = ui_panel_shadow(ui, shadow_level, PanelShadowKind::Capsule);

    let panel = container(
        Column::with_children(items)
            .spacing(2)
            .width(Length::Fixed(ui.tokens.scaled(panel_width))),
    )
    .padding(6.0)
    .style(move |_| container::Style {
        background: Some(Background::Color(bg)),
        border: Border {
            color: border_col,
            width: 1.0,
            radius: 9.0.into(),
        },
        shadow,
        ..container::Style::default()
    });

    let placed = container(opaque(panel))
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(pad)
        .align_x(align_x)
        .align_y(align_y);

    mouse_area(placed).on_press(Message::CloseOverlays).into()
}

#[derive(Clone, Copy)]
struct HoverPopoverLayout {
    align_x: Horizontal,
    align_y: Vertical,
    panel_width: f32,
    outer_pad: Padding,
    inner_pad: Padding,
}

fn hover_popover_shell<'a>(
    ui: &UiTheme,
    shadow_level: UiShadowLevel,
    items: Vec<Element<'a, Message>>,
    layout: HoverPopoverLayout,
    on_hover: fn(bool) -> Message,
) -> Element<'a, Message> {
    let bg = ui.palette.surface_raised.to_iced();
    let border_col = ui.palette.border_strong.to_iced();
    let shadow = ui_panel_shadow(ui, shadow_level, PanelShadowKind::Capsule);

    let panel = container(
        Column::with_children(items)
            .spacing(2)
            .width(Length::Fixed(ui.tokens.scaled(layout.panel_width))),
    )
    .padding(6.0)
    .style(move |_| container::Style {
        background: Some(Background::Color(bg)),
        border: Border {
            color: border_col,
            width: 1.0,
            radius: 9.0.into(),
        },
        shadow,
        ..container::Style::default()
    });

    let panel_interactive = mouse_area(panel)
        .on_enter(on_hover(true))
        .on_exit(on_hover(false));

    let placed = container(opaque(panel_interactive))
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(layout.inner_pad)
        .align_x(layout.align_x)
        .align_y(layout.align_y);

    let backdrop = mouse_area(placed).on_press(Message::CloseOverlays);
    container(backdrop)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(layout.outer_pad)
        .into()
}

fn view_zoom_popover<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let mode = app.fitter.mode();
    let pct = app
        .fitter
        .zoom_percent(app.viewport_size, app.active_reserved_space());

    let mut items = vec![
        pop_item(
            ui,
            Some(IconName::FitScreen),
            t!("zoom.fit"),
            Some("0"),
            mode == ZoomMode::FitWindow,
            Some(Message::TriggerAction(ActionId::ZoomResetFit)),
        ),
        pop_item(
            ui,
            Some(IconName::FitScreen),
            t!("zoom.fit_width"),
            None,
            mode == ZoomMode::FitWidth,
            Some(Message::TriggerAction(ActionId::ZoomFitWidth)),
        ),
        pop_item(
            ui,
            Some(IconName::ZoomIn),
            t!("zoom.actual"),
            Some("1"),
            mode == ZoomMode::Manual && pct == 100,
            Some(Message::TriggerAction(ActionId::ZoomActual100)),
        ),
        divider(ui),
    ];

    for preset in [25u32, 50, 75, 150, 200, 400] {
        items.push(pop_item(
            ui,
            None,
            format!("{preset}%"),
            None,
            mode == ZoomMode::Manual && pct == preset,
            Some(Message::SetZoomPercent(preset)),
        ));
    }

    items.push(divider(ui));
    let zoom_slider_row = container(
        row![
            slider(10u32..=400u32, pct.clamp(10, 400), Message::SetZoomPercent)
                .step(5u32)
                .width(Length::Fill),
            text(format!("{pct}%"))
                .size(ui.tokens.text.micro)
                .font(ui.tokens.fonts.tabular)
                .color(ui.palette.text_secondary.to_iced())
                .width(Length::Fixed(38.0))
                .align_x(Horizontal::Right),
        ]
        .spacing(8)
        .align_y(Vertical::Center),
    )
    .padding(Padding::from([4.0, 8.0]));
    items.push(zoom_slider_row.into());

    if app.is_pdf_active() {
        items.push(divider(ui));
        items.push(pop_item(
            ui,
            Some(IconName::PdfSpread),
            t!("pdf.cover_separate"),
            None,
            app.config.viewer.pdf_cover_separate,
            Some(Message::TogglePdfCoverSeparate),
        ));
    }

    popover_shell(
        ui,
        app.config.ui_layout.panel_shadows,
        items,
        Horizontal::Left,
        Vertical::Bottom,
        Padding {
            top: 0.0,
            right: 12.0,
            bottom: 52.0,
            left: 12.0,
        },
    )
}

fn view_pdf_modes_popover<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let mode = app.config.viewer.pdf_view_mode;
    let modes = [
        (PdfViewMode::Single, "pdf.single"),
        (PdfViewMode::Continuous, "pdf.continuous"),
        (PdfViewMode::Spread, "pdf.spread"),
        (PdfViewMode::ContinuousSpread, "pdf.continuous_spread"),
    ];
    let mut items: Vec<Element<'a, Message>> = modes
        .into_iter()
        .map(|(variant, label_key)| {
            pop_item(
                ui,
                Some(pdf_mode_icon(variant)),
                t!(label_key),
                None,
                mode == variant,
                Some(Message::SetPdfViewMode(variant)),
            )
        })
        .collect();
    items.push(divider(ui));
    items.push(pop_item(
        ui,
        Some(IconName::PdfSpread),
        t!("pdf.cover_separate"),
        None,
        app.config.viewer.pdf_cover_separate,
        Some(Message::TogglePdfCoverSeparate),
    ));

    let is_capsule =
        app.config.ui_layout.bottom_bar_style == BottomBarStyle::Capsule && !app.edit_ui_mode;
    let bar_h = ui.tokens.scaled(46.0);
    let layout = if is_capsule {
        HoverPopoverLayout {
            align_x: Horizontal::Center,
            align_y: Vertical::Bottom,
            panel_width: 248.0,
            outer_pad: Padding {
                top: 0.0,
                right: 0.0,
                bottom: 14.0 + bar_h,
                left: 0.0,
            },
            inner_pad: Padding {
                top: 0.0,
                right: ui.tokens.scaled(120.0),
                bottom: 0.0,
                left: 0.0,
            },
        }
    } else {
        HoverPopoverLayout {
            align_x: Horizontal::Left,
            align_y: Vertical::Bottom,
            panel_width: 248.0,
            outer_pad: Padding {
                top: 0.0,
                right: 0.0,
                bottom: bar_h,
                left: 0.0,
            },
            inner_pad: Padding {
                top: 0.0,
                right: 0.0,
                bottom: 0.0,
                left: ui.tokens.scaled(86.0),
            },
        }
    };
    hover_popover_shell(
        ui,
        app.config.ui_layout.panel_shadows,
        items,
        layout,
        Message::PdfPopoverHover,
    )
}

fn view_more_popover<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let mut items: Vec<Element<'a, Message>> =
        visible_tools_in_placement(app, ActionPlacement::More)
            .into_iter()
            .map(|tool| {
                let label = if tool == ToolActionId::PdfReadingMode {
                    format!(
                        "{}: {}",
                        tool_label(tool),
                        t!(pdf_reading_mode_label_key(
                            app.config.viewer.pdf_reading_mode
                        ))
                    )
                } else {
                    tool_label(tool)
                };
                pop_item(
                    ui,
                    Some(tool_icon(tool)),
                    label,
                    None,
                    false,
                    Some(Message::RunToolAction(tool)),
                )
            })
            .collect();

    if !items.is_empty() {
        items.push(divider(ui));
    }
    let next_style = if app.config.ui_layout.bottom_bar_style == BottomBarStyle::Docked {
        BottomBarStyle::Capsule
    } else {
        BottomBarStyle::Docked
    };
    let style_label = if app.config.ui_layout.bottom_bar_style == BottomBarStyle::Docked {
        t!("bar.style_docked")
    } else {
        t!("bar.style_capsule")
    };
    items.push(pop_item(
        ui,
        Some(IconName::LayoutOrientation),
        style_label,
        None,
        false,
        Some(Message::SetBottomBarStyle(next_style)),
    ));
    items.push(pop_item(
        ui,
        Some(IconName::Settings),
        t!("bar.configure_right"),
        None,
        false,
        Some(Message::OpenSettingsTab(SettingsTab::Actions)),
    ));

    popover_shell(
        ui,
        app.config.ui_layout.panel_shadows,
        items,
        Horizontal::Right,
        Vertical::Bottom,
        Padding {
            top: 0.0,
            right: 12.0,
            bottom: 52.0,
            left: 12.0,
        },
    )
}

fn push_file_export_items<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    items: &mut Vec<Element<'a, Message>>,
) {
    let is_multipage_tiff = matches!(
        app.active_media.as_deref(),
        Some(DecodedMedia::MultiPageTiff(_))
    );
    if is_multipage_tiff {
        items.push(pop_item(
            ui,
            Some(IconName::FilePdf),
            t!("file.export_tiff_pdf"),
            None,
            false,
            Some(Message::OpenTiffPdfExport),
        ));
        items.push(pop_item(
            ui,
            Some(IconName::Image),
            t!("file.export_tiff_images"),
            None,
            false,
            Some(Message::OpenTiffExport),
        ));
    }
    if app.is_pdf_active() && app.active_path.is_some() {
        items.push(pop_item(
            ui,
            Some(IconName::Image),
            t!("file.export_pdf_images"),
            None,
            false,
            Some(Message::OpenPdfExport),
        ));
    }
}

fn copy_action_item<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let (label, enabled) = if app.is_pdf_active() {
        (t!("file.copy_text"), app.has_pdf_text_selection())
    } else {
        (t!("file.copy_image"), app.active_rgba.is_some())
    };
    pop_item(
        ui,
        Some(IconName::Copy),
        label,
        Some("Ctrl+C"),
        false,
        enabled.then_some(Message::TriggerAction(ActionId::CopyImage)),
    )
}

fn file_popover_items<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Vec<Element<'a, Message>> {
    let has_file = app.active_path.is_some();
    let can_save_img = !app.is_pdf_active() && app.active_rgba.is_some();
    let can_save_pdf = app.is_pdf_active() && has_file && app.has_unsaved_annotations();
    let can_save_now = (can_save_img && (app.has_unsaved_edits() || app.has_unsaved_annotations()))
        || can_save_pdf;
    let mut items = vec![
        pop_item(
            ui,
            Some(IconName::FolderOpen),
            t!("file.open"),
            Some("Ctrl+O"),
            false,
            Some(Message::OpenFileDialog),
        ),
        pop_item(
            ui,
            Some(IconName::Save),
            t!("file.save"),
            Some("Ctrl+S"),
            false,
            can_save_now.then_some(Message::TriggerAction(ActionId::Save)),
        ),
        pop_item(
            ui,
            Some(IconName::Image),
            t!("file.save_as"),
            Some("Ctrl+Shift+S"),
            false,
            (can_save_img || can_save_pdf).then_some(Message::TriggerAction(ActionId::SaveAs)),
        ),
    ];
    push_file_export_items(app, ui, &mut items);
    items.extend([
        divider(ui),
        copy_action_item(app, ui),
        pop_item(
            ui,
            Some(IconName::Copy),
            t!("file.copy_path"),
            None,
            false,
            has_file.then_some(Message::CopyFilePath),
        ),
        pop_item(
            ui,
            Some(IconName::Plus),
            t!("file.paste_image"),
            Some("Ctrl+V"),
            false,
            Some(Message::TriggerAction(ActionId::PasteImage)),
        ),
        divider(ui),
        pop_item(
            ui,
            Some(IconName::Printer),
            t!("file.print"),
            Some("Ctrl+P"),
            false,
            has_file.then_some(Message::RunToolAction(ToolActionId::ContactSheet)),
        ),
        pop_item(
            ui,
            Some(IconName::FolderOpen),
            t!("menu.batch"),
            Some("G"),
            false,
            has_file.then_some(Message::RunToolAction(ToolActionId::BatchMode)),
        ),
        pop_item(
            ui,
            Some(IconName::FolderOpen),
            t!("file.open_folder"),
            None,
            false,
            has_file.then_some(Message::OpenContainingFolder),
        ),
        pop_item(
            ui,
            Some(IconName::Monitor),
            t!("file.open_with"),
            None,
            false,
            has_file.then_some(Message::ShowPlannedFeature),
        ),
        divider(ui),
        pop_item(
            ui,
            Some(IconName::Fullscreen),
            t!("file.fullscreen"),
            Some("F11"),
            app.fullscreen,
            Some(Message::ToggleFullscreen),
        ),
        pop_item(
            ui,
            Some(IconName::Close),
            t!("file.exit"),
            Some("Alt+F4"),
            false,
            Some(Message::WindowClose),
        ),
    ]);
    items
}

fn view_file_popover<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let top_h = ui.tokens.scaled(36.0);
    hover_popover_shell(
        ui,
        app.config.ui_layout.panel_shadows,
        file_popover_items(app, ui),
        HoverPopoverLayout {
            align_x: Horizontal::Left,
            align_y: Vertical::Top,
            panel_width: 268.0,
            outer_pad: Padding {
                top: top_h,
                right: 0.0,
                bottom: 0.0,
                left: 0.0,
            },
            inner_pad: Padding {
                top: 0.0,
                right: 0.0,
                bottom: 0.0,
                left: ui.tokens.scaled(34.0),
            },
        },
        Message::TopPopoverHover,
    )
}

fn edit_image_items<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    is_multipage_tiff: bool,
) -> Vec<Element<'a, Message>> {
    let mut items = vec![
        pop_item(
            ui,
            Some(IconName::Undo),
            t!("keyact.undo"),
            Some("Ctrl+Z"),
            false,
            app.can_undo_active()
                .then_some(Message::TriggerAction(ActionId::Undo)),
        ),
        pop_item(
            ui,
            Some(IconName::Redo),
            t!("keyact.redo"),
            Some("Ctrl+Y"),
            false,
            app.can_redo_active()
                .then_some(Message::TriggerAction(ActionId::Redo)),
        ),
        divider(ui),
        pop_item(
            ui,
            Some(IconName::RotateCcw),
            t!("action.rot_left"),
            Some("L"),
            false,
            Some(Message::RunToolAction(ToolActionId::RotateLeft)),
        ),
        pop_item(
            ui,
            Some(IconName::RotateCw),
            t!("action.rot_right"),
            Some("R"),
            false,
            Some(Message::RunToolAction(ToolActionId::RotateRight)),
        ),
        pop_item(
            ui,
            Some(IconName::FlipHorizontal),
            t!("action.flip_h"),
            Some("H"),
            false,
            Some(Message::RunToolAction(ToolActionId::FlipHorizontal)),
        ),
        pop_item(
            ui,
            Some(IconName::FlipVertical),
            t!("action.flip_v"),
            Some("V"),
            false,
            Some(Message::RunToolAction(ToolActionId::FlipVertical)),
        ),
        divider(ui),
        pop_item(
            ui,
            Some(IconName::Crop),
            t!("action.crop"),
            Some("C"),
            app.is_editing_tool_active(),
            Some(Message::RunToolAction(ToolActionId::CropAndHorizon)),
        ),
        pop_item(
            ui,
            Some(IconName::Pen),
            t!("action.annotate"),
            Some("P"),
            app.is_annotate_active(),
            Some(Message::RunToolAction(ToolActionId::Annotate)),
        ),
        pop_item(
            ui,
            Some(IconName::Compress),
            t!("action.compress"),
            Some("E"),
            app.is_compress_panel_open(),
            Some(Message::RunToolAction(ToolActionId::CompressResize)),
        ),
    ];
    if is_multipage_tiff {
        items.push(divider(ui));
        if app.total_pages() > 1 {
            items.push(pop_item(
                ui,
                Some(IconName::Trash),
                t!("delete.tiff_delete_page"),
                None,
                false,
                Some(Message::DeleteCurrentTiffPage),
            ));
        }
        items.push(pop_item(
            ui,
            Some(IconName::FilePdf),
            t!("file.export_tiff_pdf"),
            None,
            false,
            Some(Message::OpenTiffPdfExport),
        ));
        items.push(pop_item(
            ui,
            Some(IconName::Image),
            t!("file.export_tiff_images"),
            None,
            false,
            Some(Message::OpenTiffExport),
        ));
    }
    items
}

fn pdf_reading_mode_item<'a>(
    ui: &UiTheme,
    icon_name: IconName,
    mode: PdfReadingMode,
    active: PdfReadingMode,
) -> Element<'a, Message> {
    pop_item(
        ui,
        Some(icon_name),
        format!(
            "{}: {}",
            t!("action.pdf_reading_mode"),
            t!(pdf_reading_mode_label_key(mode))
        ),
        None,
        active == mode,
        Some(Message::SetPdfReadingMode(mode)),
    )
}

fn edit_pdf_items<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Vec<Element<'a, Message>> {
    let reading = app.config.viewer.pdf_reading_mode;
    vec![
        pop_item(
            ui,
            Some(IconName::Undo),
            t!("keyact.undo"),
            Some("Ctrl+Z"),
            false,
            app.can_undo_active()
                .then_some(Message::TriggerAction(ActionId::Undo)),
        ),
        divider(ui),
        pop_item(
            ui,
            Some(IconName::RotateCcw),
            t!("action.rot_left"),
            Some("L"),
            false,
            Some(Message::RunToolAction(ToolActionId::RotateLeft)),
        ),
        pop_item(
            ui,
            Some(IconName::RotateCw),
            t!("action.rot_right"),
            Some("R"),
            false,
            Some(Message::RunToolAction(ToolActionId::RotateRight)),
        ),
        divider(ui),
        pop_item(
            ui,
            Some(IconName::Compress),
            t!("pdf_compress.title"),
            Some("E"),
            app.compress.pdf_panel.is_some(),
            Some(Message::RunToolAction(ToolActionId::CompressResize)),
        ),
        pop_item(
            ui,
            Some(IconName::Image),
            t!("file.export_pdf_images"),
            None,
            app.compress.pdf_export.is_some(),
            app.active_path.is_some().then_some(Message::OpenPdfExport),
        ),
        divider(ui),
        pop_item(
            ui,
            Some(IconName::Type),
            tool_label(ToolActionId::PdfTextOcr),
            None,
            app.pdf_tools.text_tool_active,
            Some(Message::RunToolAction(ToolActionId::PdfTextOcr)),
        ),
        pop_item(
            ui,
            Some(IconName::Search),
            tool_label(ToolActionId::PdfSearch),
            Some("Ctrl+F"),
            app.pdf_tools.search.open,
            Some(Message::RunToolAction(ToolActionId::PdfSearch)),
        ),
        pop_item(
            ui,
            Some(IconName::Pen),
            tool_label(ToolActionId::Annotate),
            Some("P"),
            app.is_annotate_active(),
            Some(Message::RunToolAction(ToolActionId::Annotate)),
        ),
        pop_item(
            ui,
            Some(IconName::Check),
            tool_label(ToolActionId::PdfStampSign),
            None,
            app.is_pdf_sign_open(),
            Some(Message::RunToolAction(ToolActionId::PdfStampSign)),
        ),
        pop_item(
            ui,
            Some(IconName::PdfSpreadContinuous),
            tool_label(ToolActionId::PdfPageOrganizer),
            None,
            false,
            Some(Message::RunToolAction(ToolActionId::PdfPageOrganizer)),
        ),
        divider(ui),
        pdf_reading_mode_item(ui, IconName::Sun, PdfReadingMode::Paper, reading),
        pdf_reading_mode_item(ui, IconName::FilePdf, PdfReadingMode::Sepia, reading),
        pdf_reading_mode_item(ui, IconName::Moon, PdfReadingMode::Night, reading),
    ]
}

fn view_edit_popover<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let top_h = ui.tokens.scaled(36.0);
    let is_multipage_tiff = matches!(
        app.active_media.as_deref(),
        Some(DecodedMedia::MultiPageTiff(_))
    );
    let items = match active_media_class(app) {
        ActiveMediaClass::Pdf => edit_pdf_items(app, ui),
        ActiveMediaClass::Image { .. } => edit_image_items(app, ui, is_multipage_tiff),
        ActiveMediaClass::Empty => vec![pop_item(
            ui,
            Some(IconName::Plus),
            t!("file.paste_image"),
            Some("Ctrl+V"),
            false,
            Some(Message::TriggerAction(ActionId::PasteImage)),
        )],
    };
    hover_popover_shell(
        ui,
        app.config.ui_layout.panel_shadows,
        items,
        HoverPopoverLayout {
            align_x: Horizontal::Left,
            align_y: Vertical::Top,
            panel_width: 280.0,
            outer_pad: Padding {
                top: top_h,
                right: 0.0,
                bottom: 0.0,
                left: 0.0,
            },
            inner_pad: Padding {
                top: 0.0,
                right: 0.0,
                bottom: 0.0,
                left: ui.tokens.scaled(86.0),
            },
        },
        Message::TopPopoverHover,
    )
}

fn view_context_popover<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let has_file = app.active_path.is_some();
    let (align_x, align_y, pad) = if let Some(pos) = app.context_menu_pos {
        let max_x = (app.window_size.width - 264.0).max(8.0);
        let max_y = (app.window_size.height - 230.0).max(40.0);
        (
            Horizontal::Left,
            Vertical::Top,
            Padding {
                top: pos.y.clamp(40.0, max_y),
                right: 0.0,
                bottom: 0.0,
                left: pos.x.clamp(8.0, max_x),
            },
        )
    } else {
        (Horizontal::Center, Vertical::Center, Padding::from(16.0))
    };
    popover_shell(
        ui,
        app.config.ui_layout.panel_shadows,
        vec![
            copy_action_item(app, ui),
            pop_item(
                ui,
                Some(IconName::Copy),
                t!("file.copy_path"),
                None,
                false,
                has_file.then_some(Message::CopyFilePath),
            ),
            pop_item(
                ui,
                Some(IconName::FolderOpen),
                t!("file.open_folder"),
                None,
                false,
                has_file.then_some(Message::OpenContainingFolder),
            ),
            divider(ui),
            pop_item(
                ui,
                Some(IconName::Info),
                t!("action.props"),
                Some("Ctrl+I"),
                app.config.ui_layout.show_properties_panel,
                Some(Message::ToggleProperties),
            ),
            pop_item(
                ui,
                Some(IconName::Trash),
                t!("action.delete"),
                Some("Del"),
                false,
                has_file.then_some(Message::TriggerAction(ActionId::DeleteToTrash)),
            ),
        ],
        align_x,
        align_y,
        pad,
    )
}

fn view_help_popover<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let top_h = ui.tokens.scaled(36.0);
    hover_popover_shell(
        ui,
        app.config.ui_layout.panel_shadows,
        vec![
            pop_item(
                ui,
                Some(IconName::Monitor),
                t!("help.shortcuts"),
                None,
                false,
                Some(Message::OpenSettingsTab(SettingsTab::Input)),
            ),
            pop_item(
                ui,
                Some(IconName::Refresh),
                t!("help.check_updates"),
                None,
                false,
                Some(Message::OpenExternalUrl(URL_RELEASES)),
            ),
            pop_item(
                ui,
                Some(IconName::Warning),
                t!("help.report_issue"),
                None,
                false,
                Some(Message::OpenExternalUrl(URL_ISSUES)),
            ),
            divider(ui),
            pop_item(
                ui,
                Some(IconName::FolderOpen),
                t!("help.open_config_dir"),
                None,
                false,
                Some(Message::OpenConfigFolder),
            ),
            pop_item(
                ui,
                Some(IconName::FilePdf),
                t!("help.licenses"),
                None,
                false,
                Some(Message::OpenExternalUrl(URL_LICENSES)),
            ),
            divider(ui),
            pop_item(
                ui,
                Some(IconName::Info),
                t!("help.about"),
                None,
                false,
                Some(Message::OpenSettingsTab(SettingsTab::About)),
            ),
        ],
        HoverPopoverLayout {
            align_x: Horizontal::Left,
            align_y: Vertical::Top,
            panel_width: 268.0,
            outer_pad: Padding {
                top: top_h,
                right: 0.0,
                bottom: 0.0,
                left: 0.0,
            },
            inner_pad: Padding {
                top: 0.0,
                right: 0.0,
                bottom: 0.0,
                left: ui.tokens.scaled(220.0),
            },
        },
        Message::TopPopoverHover,
    )
}

fn slideshow_preset_chip<'a>(
    ui: &UiTheme,
    label: String,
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
    let radius = ui.tokens.radius.sm;

    button(
        container(
            text(label)
                .size(ui.tokens.text.caption)
                .font(if active {
                    ui.tokens.fonts.semibold
                } else {
                    ui.tokens.fonts.tabular
                })
                .color(fg),
        )
        .width(Length::Fill)
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([5.0, 6.0]))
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

fn view_slideshow_interval_popover<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let current = app.config.viewer.slideshow_interval_secs;
    let unit = t!("unit.sec");
    let mut grid = Column::new().spacing(6);
    for row_vals in SLIDESHOW_INTERVALS.chunks(3) {
        let mut line = Row::new().spacing(6);
        for &secs in row_vals {
            line = line.push(slideshow_preset_chip(
                ui,
                format!("{secs} {unit}"),
                current == secs,
                Message::SetSlideshowInterval(secs),
            ));
        }
        grid = grid.push(line);
    }

    let slider_row = container(
        row![
            container(ui_slider(
                ui,
                1u16..=60u16,
                current.clamp(1, 60),
                1u16,
                Message::SetSlideshowIntervalLive,
            ))
            .width(Length::Fill),
            text(format!("{current} {unit}"))
                .size(ui.tokens.text.micro)
                .font(ui.tokens.fonts.tabular)
                .color(ui.palette.text_secondary.to_iced())
                .width(Length::Fixed(ui.tokens.scaled(38.0)))
                .align_x(Horizontal::Right),
        ]
        .spacing(8)
        .align_y(Vertical::Center),
    )
    .padding(Padding::from([4.0, 4.0]));

    let items = vec![
        container(grid).padding(Padding::from([2.0, 2.0])).into(),
        divider(ui),
        slider_row.into(),
    ];
    popover_shell_sized(
        ui,
        app.config.ui_layout.panel_shadows,
        items,
        Horizontal::Center,
        Vertical::Bottom,
        Padding {
            top: 0.0,
            right: 0.0,
            bottom: 72.0,
            left: 0.0,
        },
        228.0,
    )
}

pub fn view_active_popover<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    kind: PopoverKind,
) -> Element<'a, Message> {
    match kind {
        PopoverKind::File => view_file_popover(app, ui),
        PopoverKind::Edit => view_edit_popover(app, ui),
        PopoverKind::Qat => {
            let active = active_qat_actions(&app.config.ui_layout);
            let items = QatActionId::ALL
                .iter()
                .map(|&qat| {
                    pop_item(
                        ui,
                        Some(qat_icon(qat)),
                        qat_label(qat),
                        None,
                        active.contains(&qat),
                        Some(Message::ToggleQat(qat)),
                    )
                })
                .collect();
            popover_shell(
                ui,
                app.config.ui_layout.panel_shadows,
                items,
                Horizontal::Left,
                Vertical::Top,
                Padding::from([40.0, 44.0]),
            )
        }
        PopoverKind::Zoom => view_zoom_popover(app, ui),
        PopoverKind::PdfModes => view_pdf_modes_popover(app, ui),
        PopoverKind::More => view_more_popover(app, ui),
        PopoverKind::Context => view_context_popover(app, ui),
        PopoverKind::Help => view_help_popover(app, ui),
        PopoverKind::SlideshowInterval => view_slideshow_interval_popover(app, ui),
    }
}
