//! Popover menus (`File`, `QAT`, `Zoom`, `More`, `Context`, `Help`, `SlideshowInterval`),
//! and compact floating editing bar inside the viewport.

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{
    Column, Row, Space, button, container, mouse_area, opaque, row, slider, stack, text,
};
use iced::{Background, Border, Color, Element, Length, Padding, Shadow, Vector, mouse};
use kadrj_platform::{
    ActionPlacement, BottomBarStyle, EdgeNavIconStyle, EdgeNavMode, FloatingBarOrientation,
    PdfViewMode, UiLayoutConfig, UiShadowLevel,
};
use kadrj_ui::{
    ButtonTone, IconName, TooltipPosition, UiTheme, action_button, divider, icon, modal_dialog,
    ui_slider, ui_tooltip,
};
use kadrj_viewer::{
    ActionId, DecodedMedia, QatActionId, ToolActionId, ZoomMode, actions_in_placement,
    active_qat_actions,
};
use rust_i18n::t;

use crate::app::{KadrjApp, Message, PendingBoundaryNav, PendingDeleteConfirm, PopoverKind};
use crate::bottom_bar::{pdf_mode_icon, tool_icon};
use crate::settings_view::SettingsTab;
use crate::top_bar::qat_icon;
use crate::viewer_canvas::EdgeHoverZone;

const SLIDESHOW_INTERVALS: &[u16] = &[2, 3, 5, 10, 15, 30];
const URL_RELEASES: &str = "https://github.com/janzimi/kadrj/releases";
const URL_ISSUES: &str = "https://github.com/janzimi/kadrj/issues";
const URL_LICENSES: &str = "https://github.com/janzimi/kadrj/blob/main/THIRD_PARTY_NOTICES.md";
const FLOATING_EDGE_MARGIN: f32 = 12.0;
const FLOATING_SNAP_PX: f32 = 10.0;
const FLOATING_CENTER_EPS: f32 = 0.005;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PanelShadowKind {
    Capsule,
    NavPill,
    EdgeButton,
    SideDrawer,
}

#[must_use]
pub(crate) fn ui_panel_shadow(ui: &UiTheme, level: UiShadowLevel, kind: PanelShadowKind) -> Shadow {
    let is_light = ui.palette.variant.is_light();
    let (alpha_scale, blur_scale, offset_scale) = match level {
        UiShadowLevel::Off => return Shadow::default(),
        UiShadowLevel::Subtle => (0.45, 0.48, 0.42),
        UiShadowLevel::Medium => (0.74, 0.76, 0.70),
        UiShadowLevel::Strong => (1.0, 1.0, 1.0),
    };
    let (base_alpha, base_blur, horiz_shift, vert_drop) = match kind {
        PanelShadowKind::Capsule => (if is_light { 0.22 } else { 0.40 }, 20.0, 0.0, 7.0),
        PanelShadowKind::NavPill => (if is_light { 0.14 } else { 0.26 }, 10.0, 0.0, 2.0),
        PanelShadowKind::EdgeButton => (if is_light { 0.18 } else { 0.34 }, 13.0, 0.0, 4.0),
        PanelShadowKind::SideDrawer => (if is_light { 0.20 } else { 0.40 }, 20.0, -7.0, 0.0),
    };
    Shadow {
        color: ui
            .palette
            .shadow_color
            .to_iced_alpha(base_alpha * alpha_scale),
        offset: Vector::new(horiz_shift * offset_scale, vert_drop * offset_scale),
        blur_radius: base_blur * blur_scale,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ActiveMediaClass {
    Empty,
    Image { has_file: bool },
    Pdf,
}

#[must_use]
pub(crate) fn active_media_class(app: &KadrjApp) -> ActiveMediaClass {
    if app.is_pdf_active() {
        return ActiveMediaClass::Pdf;
    }
    let has_file = app.active_path.is_some();
    let has_image = app.load_error.is_none()
        && (has_file || app.active_rgba.is_some() || app.active_handle.is_some());
    if has_image {
        ActiveMediaClass::Image { has_file }
    } else {
        ActiveMediaClass::Empty
    }
}

#[must_use]
pub(crate) const fn is_tool_supported_for_media(
    tool: ToolActionId,
    media: ActiveMediaClass,
) -> bool {
    match tool {
        ToolActionId::Properties => true,
        ToolActionId::DeleteToTrash | ToolActionId::BatchMode | ToolActionId::ContactSheet => {
            match media {
                ActiveMediaClass::Pdf => true,
                ActiveMediaClass::Image { has_file } => has_file,
                ActiveMediaClass::Empty => false,
            }
        }
        ToolActionId::RotateLeft
        | ToolActionId::RotateRight
        | ToolActionId::FlipHorizontal
        | ToolActionId::FlipVertical
        | ToolActionId::CropAndHorizon => matches!(media, ActiveMediaClass::Image { .. }),
        ToolActionId::CompressResize => {
            matches!(
                media,
                ActiveMediaClass::Image { .. } | ActiveMediaClass::Pdf
            )
        }
        ToolActionId::PdfTextOcr | ToolActionId::PdfStampSign => {
            matches!(media, ActiveMediaClass::Pdf)
        }
    }
}

#[must_use]
pub(crate) fn visible_tools_in_placement(
    app: &KadrjApp,
    placement: ActionPlacement,
) -> Vec<ToolActionId> {
    let all = actions_in_placement(&app.config.ui_layout, placement);
    if app.edit_ui_mode {
        return all;
    }
    let media = active_media_class(app);
    all.into_iter()
        .filter(|&tool| is_tool_supported_for_media(tool, media))
        .collect()
}

pub(crate) fn tool_label(tool: ToolActionId) -> String {
    let key = match tool {
        ToolActionId::Properties => "action.props",
        ToolActionId::DeleteToTrash => "action.delete",
        ToolActionId::RotateLeft => "action.rot_left",
        ToolActionId::RotateRight => "action.rot_right",
        ToolActionId::FlipHorizontal => "action.flip_h",
        ToolActionId::FlipVertical => "action.flip_v",
        ToolActionId::CropAndHorizon => "action.crop",
        ToolActionId::CompressResize => "action.compress",
        ToolActionId::BatchMode => "action.batch",
        ToolActionId::ContactSheet => "action.contact_sheet",
        ToolActionId::PdfTextOcr => "action.pdf_text",
        ToolActionId::PdfStampSign => "action.pdf_stamp",
    };
    let base = t!(key).into_owned();
    match tool.planned_version() {
        Some(ver) => format!("{base} ({ver})"),
        None => base,
    }
}

pub(crate) fn qat_label(qat: QatActionId) -> String {
    let key = match qat {
        QatActionId::Filmstrip => "qat.filmstrip",
        QatActionId::Print => "qat.print",
        QatActionId::OpenFile => "qat.open_file",
        QatActionId::CopyImage => "qat.copy_image",
        QatActionId::Fullscreen => "qat.fullscreen",
        QatActionId::Properties => "qat.props",
        QatActionId::Settings => "qat.settings",
    };
    t!(key).into_owned()
}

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
                pop_item(
                    ui,
                    Some(tool_icon(tool)),
                    tool_label(tool),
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

fn file_popover_items<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Vec<Element<'a, Message>> {
    let has_file = app.active_path.is_some();
    let can_save_img = !app.is_pdf_active() && app.active_rgba.is_some();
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
            (can_save_img && app.has_unsaved_edits())
                .then_some(Message::TriggerAction(ActionId::Save)),
        ),
        pop_item(
            ui,
            Some(IconName::Image),
            t!("file.save_as"),
            Some("Ctrl+Shift+S"),
            false,
            can_save_img.then_some(Message::TriggerAction(ActionId::SaveAs)),
        ),
    ];
    push_file_export_items(app, ui, &mut items);
    items.extend([
        divider(ui),
        pop_item(
            ui,
            Some(IconName::Copy),
            t!("file.copy_image"),
            Some("Ctrl+C"),
            false,
            app.active_rgba
                .is_some()
                .then_some(Message::TriggerAction(ActionId::CopyImage)),
        ),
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
            has_file.then_some(Message::ShowPlannedFeature("v0.4")),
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
            pop_item(
                ui,
                Some(IconName::Copy),
                t!("file.copy_image"),
                Some("Ctrl+C"),
                false,
                app.active_rgba
                    .is_some()
                    .then_some(Message::TriggerAction(ActionId::CopyImage)),
            ),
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

fn float_icon_btn<'a>(
    ui: &UiTheme,
    icon_name: IconName,
    danger: bool,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let hover_bg = ui.palette.surface_hover.to_iced();
    let danger_soft = ui.palette.danger.to_iced_alpha(0.14);
    let danger_col = ui.palette.danger.to_iced();
    let fg = if on_press.is_some() {
        ui.palette.overlay_text.to_iced()
    } else {
        ui.palette.overlay_text_muted.to_iced()
    };
    let side = ui.tokens.scaled(26.0);
    let radius = ui.tokens.radius.sm;

    button(
        container(icon(icon_name, ui.tokens.scaled(14.0), fg))
            .width(Length::Fixed(side))
            .height(Length::Fixed(side))
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
    )
    .padding(0)
    .on_press_maybe(on_press)
    .style(move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if hovered && danger {
                danger_soft
            } else if hovered {
                hover_bg
            } else {
                Color::TRANSPARENT
            })),
            text_color: if hovered && danger { danger_col } else { fg },
            border: Border {
                radius: radius.into(),
                ..Border::default()
            },
            ..button::Style::default()
        }
    })
    .into()
}

fn float_sep<'a>(ui: &UiTheme, vertical: bool) -> Element<'a, Message> {
    let col = ui.palette.overlay_border.to_iced();
    let (w, h) = if vertical { (18.0, 1.0) } else { (1.0, 18.0) };
    let line = container(
        Space::new()
            .width(Length::Fixed(w))
            .height(Length::Fixed(h)),
    )
    .width(Length::Fixed(w))
    .height(Length::Fixed(h))
    .style(move |_| container::Style {
        background: Some(Background::Color(col)),
        ..container::Style::default()
    });
    let pad = if vertical {
        Padding::from([2.0, 0.0])
    } else {
        Padding::from([0.0, 2.0])
    };
    container(line)
        .padding(pad)
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .into()
}

const fn floating_extra_btn_count(layout: &UiLayoutConfig) -> usize {
    (if layout.floating_toolbar_show_orient {
        1
    } else {
        0
    }) + (if layout.floating_toolbar_show_settings {
        1
    } else {
        0
    })
}

fn floating_toolbar_size_for(
    ui: &UiTheme,
    tool_count: usize,
    extra_count: usize,
    vertical: bool,
) -> (f32, f32) {
    let grip_len = ui.tokens.scaled(22.0);
    let btn_len = ui.tokens.scaled(26.0);
    let button_count = tool_count + extra_count;
    let sep_count = if extra_count > 0 { 2 } else { 1 };
    let sep_total = (sep_count as f32) * 5.0;
    let item_count = button_count + 1 + sep_count;
    let spacing_total = (item_count.saturating_sub(1) as f32) * 2.0;
    let main_axis = grip_len + sep_total + (button_count as f32) * btn_len + spacing_total + 14.0;
    let cross_axis = btn_len + 10.0;
    if vertical {
        (cross_axis, main_axis)
    } else {
        (main_axis, cross_axis)
    }
}

#[must_use]
pub(crate) fn floating_toolbar_bounds_size(app: &KadrjApp, ui: &UiTheme) -> (f32, f32) {
    let tools = visible_tools_in_placement(app, ActionPlacement::Floating);
    let vertical =
        app.config.ui_layout.floating_toolbar_orientation == FloatingBarOrientation::Vertical;
    let extra = floating_extra_btn_count(&app.config.ui_layout);
    floating_toolbar_size_for(ui, tools.len(), extra, vertical)
}

fn default_floating_rel(vertical: bool) -> (f32, f32) {
    if vertical { (1.0, 0.5) } else { (1.0, 0.0) }
}

fn snap_axis_ratio(offset_px: f32, movable: f32) -> f32 {
    if movable < 1.0 {
        return 0.5;
    }
    let clamped = offset_px.clamp(0.0, movable);
    if clamped <= FLOATING_SNAP_PX {
        0.0
    } else if movable - clamped <= FLOATING_SNAP_PX {
        1.0
    } else if (clamped - movable * 0.5).abs() <= FLOATING_SNAP_PX {
        0.5
    } else {
        (clamped / movable).clamp(0.0, 1.0)
    }
}

#[must_use]
pub(crate) fn rel_permille_from_ratio(rel: (f32, f32)) -> (u16, u16) {
    (
        (rel.0.clamp(0.0, 1.0) * 1000.0).round() as u16,
        (rel.1.clamp(0.0, 1.0) * 1000.0).round() as u16,
    )
}

#[must_use]
pub(crate) fn floating_rel_to_px(
    rel: (f32, f32),
    viewport: (f32, f32),
    bar_size: (f32, f32),
) -> (f32, f32) {
    let movable_w = (viewport.0 - bar_size.0 - FLOATING_EDGE_MARGIN * 2.0).max(0.0);
    let movable_h = (viewport.1 - bar_size.1 - FLOATING_EDGE_MARGIN * 2.0).max(0.0);
    (
        FLOATING_EDGE_MARGIN + rel.0.clamp(0.0, 1.0) * movable_w,
        FLOATING_EDGE_MARGIN + rel.1.clamp(0.0, 1.0) * movable_h,
    )
}

#[must_use]
pub(crate) fn px_to_floating_rel(
    pos: (f32, f32),
    viewport: (f32, f32),
    bar_size: (f32, f32),
) -> (f32, f32) {
    let movable_w = (viewport.0 - bar_size.0 - FLOATING_EDGE_MARGIN * 2.0).max(0.0);
    let movable_h = (viewport.1 - bar_size.1 - FLOATING_EDGE_MARGIN * 2.0).max(0.0);
    (
        snap_axis_ratio(pos.0 - FLOATING_EDGE_MARGIN, movable_w),
        snap_axis_ratio(pos.1 - FLOATING_EDGE_MARGIN, movable_h),
    )
}

fn active_floating_rel(app: &KadrjApp) -> (f32, f32) {
    if let Some(drag) = app.floating_drag {
        return drag.current_rel;
    }
    if let Some((rx, ry)) = app.config.ui_layout.floating_toolbar_rel {
        return (
            f32::from(rx.min(1000)) / 1000.0,
            f32::from(ry.min(1000)) / 1000.0,
        );
    }
    let vertical =
        app.config.ui_layout.floating_toolbar_orientation == FloatingBarOrientation::Vertical;
    default_floating_rel(vertical)
}

#[must_use]
pub(crate) fn floating_toolbar_origin(app: &KadrjApp, ui: &UiTheme) -> ((f32, f32), (f32, f32)) {
    let vp = (
        app.viewport_size.width as f32,
        app.viewport_size.height as f32,
    );
    let bar_size = floating_toolbar_bounds_size(app, ui);
    let rel = active_floating_rel(app);
    (floating_rel_to_px(rel, vp, bar_size), rel)
}

fn place_floating_toolbar<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    bar: Element<'a, Message>,
    wrap_opaque: bool,
) -> Element<'a, Message> {
    let (rx, ry) = active_floating_rel(app);
    let vp = (
        app.viewport_size.width as f32,
        app.viewport_size.height as f32,
    );
    let bar_size = floating_toolbar_bounds_size(app, ui);
    let movable_w = (vp.0 - bar_size.0 - FLOATING_EDGE_MARGIN * 2.0).max(0.0);
    let movable_h = (vp.1 - bar_size.1 - FLOATING_EDGE_MARGIN * 2.0).max(0.0);

    let (align_x, left, right) = if (rx - 0.5).abs() <= FLOATING_CENTER_EPS {
        (Horizontal::Center, 0.0, 0.0)
    } else if rx > 0.5 {
        (
            Horizontal::Right,
            0.0,
            FLOATING_EDGE_MARGIN + (1.0 - rx) * movable_w,
        )
    } else {
        (Horizontal::Left, FLOATING_EDGE_MARGIN + rx * movable_w, 0.0)
    };

    let (align_y, top, bottom) = if (ry - 0.5).abs() <= FLOATING_CENTER_EPS {
        (Vertical::Center, 0.0, 0.0)
    } else if ry > 0.5 {
        (
            Vertical::Bottom,
            0.0,
            FLOATING_EDGE_MARGIN + (1.0 - ry) * movable_h,
        )
    } else {
        (Vertical::Top, FLOATING_EDGE_MARGIN + ry * movable_h, 0.0)
    };

    let child = if wrap_opaque { opaque(bar) } else { bar };
    container(child)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding {
            top,
            right,
            bottom,
            left,
        })
        .align_x(align_x)
        .align_y(align_y)
        .into()
}

fn floating_tooltip_position(app: &KadrjApp, vertical: bool) -> TooltipPosition {
    let (rx, ry) = active_floating_rel(app);
    if vertical {
        if rx > 0.5 {
            TooltipPosition::Left
        } else {
            TooltipPosition::Right
        }
    } else if ry > 0.5 {
        TooltipPosition::Top
    } else {
        TooltipPosition::Bottom
    }
}

fn maybe_float_tip<'a>(
    ui: &UiTheme,
    el: Element<'a, Message>,
    label: impl Into<String>,
    pos: TooltipPosition,
    dragging: bool,
) -> Element<'a, Message> {
    if dragging {
        el
    } else {
        ui_tooltip(ui, el, label, pos)
    }
}

fn build_floating_grip<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    tip_pos: TooltipPosition,
) -> Element<'a, Message> {
    let dragging = app.floating_drag.is_some();
    let grip_col = if dragging {
        ui.palette.accent_fg.to_iced()
    } else {
        ui.palette.overlay_text_muted.to_iced()
    };
    let grip_cursor = if dragging {
        mouse::Interaction::Grabbing
    } else {
        mouse::Interaction::Grab
    };

    let grip = mouse_area(
        container(icon(
            IconName::GripVertical,
            ui.tokens.scaled(14.0),
            grip_col,
        ))
        .width(Length::Fixed(ui.tokens.scaled(22.0)))
        .height(Length::Fixed(ui.tokens.scaled(22.0)))
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center),
    )
    .on_press(Message::FloatingBarDragStart)
    .on_double_click(Message::ResetFloatingToolbarPosition)
    .interaction(grip_cursor);
    maybe_float_tip(ui, grip.into(), t!("tip.floating_drag"), tip_pos, dragging)
}

fn build_floating_toolbar_box<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    tools: &[ToolActionId],
    vertical: bool,
) -> Element<'a, Message> {
    let bg = ui.palette.overlay_surface.to_iced();
    let border_col = ui.palette.overlay_border.to_iced();
    let bar_shadow = ui_panel_shadow(
        ui,
        app.config.ui_layout.panel_shadows,
        PanelShadowKind::Capsule,
    );
    let dragging = app.floating_drag.is_some();
    let tip_pos = floating_tooltip_position(app, vertical);

    let mut items: Vec<Element<'a, Message>> = vec![
        build_floating_grip(app, ui, tip_pos),
        float_sep(ui, vertical),
    ];
    let media = active_media_class(app);
    for &tool in tools {
        let enabled = is_tool_supported_for_media(tool, media);
        let btn = float_icon_btn(
            ui,
            tool_icon(tool),
            tool == ToolActionId::DeleteToTrash,
            enabled.then_some(Message::RunToolAction(tool)),
        );
        items.push(maybe_float_tip(
            ui,
            btn,
            tool_label(tool),
            tip_pos,
            dragging,
        ));
    }
    let show_orient = app.config.ui_layout.floating_toolbar_show_orient;
    let show_settings = app.config.ui_layout.floating_toolbar_show_settings;
    if show_orient || show_settings {
        items.push(float_sep(ui, vertical));
        if show_orient {
            let btn = float_icon_btn(
                ui,
                IconName::LayoutOrientation,
                false,
                Some(Message::ToggleFloatingOrientation),
            );
            items.push(maybe_float_tip(
                ui,
                btn,
                t!("tip.floating_orient"),
                tip_pos,
                dragging,
            ));
        }
        if show_settings {
            let btn = float_icon_btn(
                ui,
                IconName::Settings,
                false,
                Some(Message::OpenSettingsTab(SettingsTab::Actions)),
            );
            items.push(maybe_float_tip(
                ui,
                btn,
                t!("tip.floating_settings"),
                tip_pos,
                dragging,
            ));
        }
    }

    let bar_content: Element<'a, Message> = if vertical {
        Column::with_children(items)
            .spacing(2)
            .align_x(Horizontal::Center)
            .into()
    } else {
        Row::with_children(items)
            .spacing(2)
            .align_y(Vertical::Center)
            .into()
    };

    let pad = if vertical {
        Padding::from([6.0, 4.0])
    } else {
        Padding::from([4.0, 6.0])
    };
    container(bar_content)
        .padding(pad)
        .style(move |_| container::Style {
            background: Some(Background::Color(bg)),
            border: Border {
                color: border_col,
                width: 1.0,
                radius: 10.0.into(),
            },
            shadow: bar_shadow,
            ..container::Style::default()
        })
        .into()
}

pub fn view_floating_toolbar<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Option<Element<'a, Message>> {
    if !app.config.ui_layout.floating_toolbar_enabled
        || app.fullscreen
        || active_media_class(app) == ActiveMediaClass::Empty
    {
        return None;
    }
    let tools = visible_tools_in_placement(app, ActionPlacement::Floating);
    if tools.is_empty() {
        return None;
    }
    let autohide_enabled = app.config.ui_layout.floating_toolbar_autohide_secs > 0;
    let hidden_now = autohide_enabled
        && !app.floating_bar_visible
        && !app.floating_bar_hovered
        && app.floating_drag.is_none();
    if hidden_now {
        let (hit_w, hit_h) = floating_toolbar_bounds_size(app, ui);
        let hit_zone = mouse_area(
            Space::new()
                .width(Length::Fixed(hit_w))
                .height(Length::Fixed(hit_h)),
        )
        .on_enter(Message::FloatingBarHover(true));
        return Some(place_floating_toolbar(app, ui, hit_zone.into(), false));
    }

    let vertical =
        app.config.ui_layout.floating_toolbar_orientation == FloatingBarOrientation::Vertical;
    let bar = build_floating_toolbar_box(app, ui, &tools, vertical);
    let content: Element<'a, Message> = if autohide_enabled {
        mouse_area(bar)
            .on_enter(Message::FloatingBarHover(true))
            .on_exit(Message::FloatingBarHover(false))
            .into()
    } else {
        bar
    };

    Some(place_floating_toolbar(app, ui, content, true))
}

const fn edge_nav_icons(style: EdgeNavIconStyle) -> (IconName, IconName) {
    match style {
        EdgeNavIconStyle::Chevron => (IconName::ChevronLeft, IconName::ChevronRight),
        EdgeNavIconStyle::Arrow => (IconName::ArrowLeft, IconName::ArrowRight),
        EdgeNavIconStyle::Triangle => (IconName::TriangleLeft, IconName::TriangleRight),
        EdgeNavIconStyle::DoubleChevron => (IconName::ChevronsLeft, IconName::ChevronsRight),
    }
}

fn build_edge_nav_glyph<'a>(
    icon_name: IconName,
    icon_px: f32,
    fg_color: Color,
    with_halo: bool,
) -> Element<'a, Message> {
    if !with_halo {
        return icon(icon_name, icon_px, fg_color).into();
    }
    let halo_col = Color::from_rgba(0.0, 0.0, 0.0, 0.56);
    let drop_col = Color::from_rgba(0.0, 0.0, 0.0, 0.78);
    let halo_layer = |top: f32, right: f32, bottom: f32, left: f32, col: Color| {
        container(icon(icon_name, icon_px, col)).padding(Padding {
            top,
            right,
            bottom,
            left,
        })
    };
    let center_fg = container(icon(icon_name, icon_px, fg_color)).padding(Padding {
        top: 2.0,
        right: 2.0,
        bottom: 2.0,
        left: 2.0,
    });
    stack![
        halo_layer(4.0, 2.0, 0.0, 2.0, drop_col),
        halo_layer(0.5, 3.5, 3.5, 0.5, halo_col),
        halo_layer(0.5, 0.5, 3.5, 3.5, halo_col),
        halo_layer(3.5, 3.5, 0.5, 0.5, halo_col),
        halo_layer(3.5, 0.5, 0.5, 3.5, halo_col),
        center_fg,
    ]
    .into()
}

fn build_edge_nav_button<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    icon_name: IconName,
    zone: EdgeHoverZone,
) -> Element<'a, Message> {
    let viewer = &app.config.viewer;
    let (action, align_x) = match zone {
        EdgeHoverZone::Left => (ActionId::PrevItem, Horizontal::Left),
        EdgeHoverZone::Right | EdgeHoverZone::None => (ActionId::NextItem, Horizontal::Right),
    };
    let icon_px = ui.tokens.scaled(f32::from(viewer.edge_nav_size_px));
    let with_backdrop = viewer.edge_nav_backdrop;
    let with_shadow = viewer.edge_nav_shadow;
    let pill_shadow = if with_backdrop && with_shadow {
        ui_panel_shadow(
            ui,
            app.config.ui_layout.panel_shadows,
            PanelShadowKind::EdgeButton,
        )
    } else {
        Shadow::default()
    };

    let fg_color = if with_backdrop {
        ui.palette.overlay_text.to_iced()
    } else if with_shadow {
        Color::from_rgba(0.99, 0.99, 1.0, 0.98)
    } else {
        ui.palette.text_primary.to_iced()
    };

    let glyph = build_edge_nav_glyph(icon_name, icon_px, fg_color, !with_backdrop && with_shadow);

    let side = if with_backdrop {
        (icon_px + ui.tokens.scaled(20.0)).max(ui.tokens.scaled(40.0))
    } else {
        (icon_px + ui.tokens.scaled(12.0)).max(ui.tokens.scaled(32.0))
    };
    let radius = side * 0.5;
    let bg_idle = if with_backdrop {
        ui.palette.overlay_surface.to_iced_alpha(0.80)
    } else {
        Color::TRANSPARENT
    };
    let bg_hover = if with_backdrop {
        ui.palette.overlay_surface.to_iced_alpha(0.96)
    } else {
        Color::from_rgba(0.5, 0.5, 0.5, 0.14)
    };
    let border_col = if with_backdrop {
        ui.palette.overlay_border.to_iced()
    } else {
        Color::TRANSPARENT
    };
    let border_hover = if with_backdrop {
        ui.palette.accent_border.to_iced()
    } else {
        Color::TRANSPARENT
    };

    let btn = button(
        container(glyph)
            .width(Length::Fixed(side))
            .height(Length::Fixed(side))
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
    )
    .padding(0)
    .on_press(Message::TriggerAction(action))
    .style(move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if hovered { bg_hover } else { bg_idle })),
            text_color: fg_color,
            border: Border {
                color: if hovered { border_hover } else { border_col },
                width: if with_backdrop { 1.0 } else { 0.0 },
                radius: radius.into(),
            },
            shadow: pill_shadow,
            ..button::Style::default()
        }
    });

    let interactive = mouse_area(btn)
        .on_enter(Message::EdgeNavBtnHover(zone))
        .on_exit(Message::EdgeNavBtnHover(EdgeHoverZone::None));

    container(opaque(interactive))
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding::from([0.0, ui.tokens.scaled(14.0)]))
        .align_x(align_x)
        .align_y(Vertical::Center)
        .into()
}

#[must_use]
pub fn view_edge_nav_buttons<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Vec<Element<'a, Message>> {
    if app.active_handle.is_none()
        && app.pdf_layout.is_none()
        && app.frame_state.stale_visual.is_none()
    {
        return Vec::new();
    }
    let can_prev = app.can_step_item(-1);
    let can_next = app.can_step_item(1);
    if !can_prev && !can_next {
        return Vec::new();
    }
    let (show_left, show_right) = match app.config.viewer.edge_nav_mode {
        EdgeNavMode::Off => (false, false),
        EdgeNavMode::Always => (can_prev, can_next),
        EdgeNavMode::FullscreenOnly => (app.fullscreen && can_prev, app.fullscreen && can_next),
        EdgeNavMode::Hover => (
            can_prev
                && (app.edge_nav_hover == EdgeHoverZone::Left
                    || app.edge_nav_btn_hover == EdgeHoverZone::Left),
            can_next
                && (app.edge_nav_hover == EdgeHoverZone::Right
                    || app.edge_nav_btn_hover == EdgeHoverZone::Right),
        ),
    };
    let (left_icon, right_icon) = edge_nav_icons(app.config.viewer.edge_nav_icon_style);
    let mut out = Vec::with_capacity(2);
    if show_left {
        out.push(build_edge_nav_button(
            app,
            ui,
            left_icon,
            EdgeHoverZone::Left,
        ));
    }
    if show_right {
        out.push(build_edge_nav_button(
            app,
            ui,
            right_icon,
            EdgeHoverZone::Right,
        ));
    }
    out
}

#[must_use]
pub fn view_boundary_nav_confirm_dialog<'a>(
    pending: &PendingBoundaryNav,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let (title_key, body_key) = if pending.forward {
        ("nav.ask_next_title", "nav.ask_next_body")
    } else {
        ("nav.ask_prev_title", "nav.ask_prev_body")
    };
    let body_text = format!("{}: «{}»?", t!(body_key), pending.file_name);
    let body = text(body_text)
        .size(ui.tokens.text.body)
        .color(ui.palette.text_secondary.to_iced());
    let footer = row![
        action_button(
            ui,
            t!("btn.close"),
            None,
            ButtonTone::Secondary,
            Some(Message::CancelBoundaryNav),
        ),
        action_button(
            ui,
            t!("nav.ask_confirm"),
            Some(IconName::ChevronRight),
            ButtonTone::Primary,
            Some(Message::ConfirmBoundaryNav),
        ),
    ]
    .spacing(ui.tokens.spacing.sm);
    modal_dialog(
        ui,
        t!(title_key),
        body,
        footer,
        Some((
            Message::CancelBoundaryNav,
            t!("edit.unsaved_cancel").into_owned(),
        )),
    )
}

fn delete_dont_ask_checkbox<'a>(ui: &UiTheme, checked: bool) -> Element<'a, Message> {
    let box_side = ui.tokens.scaled(16.0);
    let box_radius = ui.tokens.radius.xs;
    let box_bg = if checked {
        ui.palette.accent.to_iced()
    } else {
        ui.palette.surface_sunken.to_iced()
    };
    let box_border = if checked {
        ui.palette.accent_border.to_iced()
    } else {
        ui.palette.border_strong.to_iced()
    };
    let check_fg = ui.palette.accent_text.to_iced();
    let hover_bg = ui.palette.surface_hover.to_iced();
    let label_fg = ui.palette.text_primary.to_iced();
    let btn_radius = ui.tokens.radius.sm;

    let mark: Element<'a, Message> = if checked {
        icon(IconName::Check, ui.tokens.scaled(11.0), check_fg).into()
    } else {
        Space::new().into()
    };
    let check_box = container(mark)
        .width(Length::Fixed(box_side))
        .height(Length::Fixed(box_side))
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .style(move |_| container::Style {
            background: Some(Background::Color(box_bg)),
            border: Border {
                color: box_border,
                width: 1.0,
                radius: box_radius.into(),
            },
            ..container::Style::default()
        });
    let line = row![
        check_box,
        text(t!("delete.dont_ask_again").into_owned())
            .size(ui.tokens.text.caption)
            .color(label_fg),
    ]
    .spacing(ui.tokens.spacing.sm)
    .align_y(Vertical::Center);

    button(line)
        .padding(Padding::from([4.0, 6.0]))
        .on_press(Message::ToggleDeleteDontAskAgain)
        .style(move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: Some(Background::Color(if hovered {
                    hover_bg
                } else {
                    Color::TRANSPARENT
                })),
                text_color: label_fg,
                border: Border {
                    radius: btn_radius.into(),
                    ..Border::default()
                },
                ..button::Style::default()
            }
        })
        .into()
}

#[must_use]
pub fn view_delete_confirm_dialog<'a>(
    pending: &PendingDeleteConfirm,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let body_text = format!("{}: «{}»?", t!("delete.confirm_body"), pending.file_name);
    let mut body = Column::new().spacing(ui.tokens.spacing.sm).push(
        text(body_text)
            .size(ui.tokens.text.body)
            .color(ui.palette.text_secondary.to_iced()),
    );
    if pending.page_count > 1 {
        let note = format!(
            "{} ({} {}).",
            t!("delete.confirm_multipage_note"),
            pending.page_count,
            t!("delete.confirm_pages_unit"),
        );
        body = body.push(
            text(note)
                .size(ui.tokens.text.caption)
                .color(ui.palette.warning.to_iced()),
        );
    }
    body = body.push(delete_dont_ask_checkbox(ui, pending.dont_ask_again));

    let footer = row![
        action_button(
            ui,
            t!("edit.cancel"),
            None,
            ButtonTone::Secondary,
            Some(Message::CancelDeleteToTrash),
        ),
        action_button(
            ui,
            t!("delete.confirm_yes"),
            Some(IconName::Trash),
            ButtonTone::Danger,
            Some(Message::ConfirmDeleteToTrash),
        ),
    ]
    .spacing(ui.tokens.spacing.sm);

    modal_dialog(
        ui,
        t!("delete.confirm_title"),
        body,
        footer,
        Some((
            Message::CancelDeleteToTrash,
            t!("edit.unsaved_cancel").into_owned(),
        )),
    )
}

#[must_use]
pub fn view_unsaved_edits_dialog<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let file_name = app
        .active_path
        .as_deref()
        .and_then(std::path::Path::file_name)
        .map_or_else(
            || t!("edit.unsaved_untitled").into_owned(),
            |name| name.to_string_lossy().into_owned(),
        );
    let body_text = format!("{}: «{file_name}»?", t!("edit.unsaved_body"));
    let body = text(body_text)
        .size(ui.tokens.text.body)
        .color(ui.palette.text_secondary.to_iced());
    let footer = row![
        action_button(
            ui,
            t!("edit.unsaved_discard"),
            None,
            ButtonTone::Danger,
            Some(Message::UnsavedEditsDiscard),
        ),
        action_button(
            ui,
            t!("edit.unsaved_save"),
            Some(IconName::Save),
            ButtonTone::Primary,
            Some(Message::UnsavedEditsSave),
        ),
    ]
    .spacing(ui.tokens.spacing.sm);
    modal_dialog(
        ui,
        t!("edit.unsaved_title"),
        body,
        footer,
        Some((
            Message::UnsavedEditsCancel,
            t!("edit.unsaved_cancel").into_owned(),
        )),
    )
}

#[cfg(test)]
mod tests {
    use kadrj_viewer::ToolActionId;

    use super::{
        ActiveMediaClass, FLOATING_EDGE_MARGIN, floating_rel_to_px, is_tool_supported_for_media,
        px_to_floating_rel,
    };

    #[test]
    fn floating_rel_snaps_to_edges_and_scales_across_resizes() {
        let vp = (800.0, 600.0);
        let bar = (200.0, 40.0);

        assert_eq!(px_to_floating_rel((-50.0, -20.0), vp, bar), (0.0, 0.0));
        assert_eq!(px_to_floating_rel((900.0, 700.0), vp, bar), (1.0, 1.0));
        assert_eq!(px_to_floating_rel((300.0, 280.0), vp, bar), (0.5, 0.5));

        let top_right_small = floating_rel_to_px((1.0, 0.0), vp, bar);
        assert!((top_right_small.0 - (800.0 - 200.0 - FLOATING_EDGE_MARGIN)).abs() < 1e-4);
        assert!((top_right_small.1 - FLOATING_EDGE_MARGIN).abs() < 1e-4);

        let top_right_max = floating_rel_to_px((1.0, 0.0), (1920.0, 1080.0), bar);
        assert!((top_right_max.0 - (1920.0 - 200.0 - FLOATING_EDGE_MARGIN)).abs() < 1e-4);
        assert!((top_right_max.1 - FLOATING_EDGE_MARGIN).abs() < 1e-4);
    }

    #[test]
    fn tool_filter_matches_image_pdf_and_empty_states() {
        let img_file = ActiveMediaClass::Image { has_file: true };
        let img_clip = ActiveMediaClass::Image { has_file: false };

        assert!(is_tool_supported_for_media(
            ToolActionId::CropAndHorizon,
            img_file
        ));
        assert!(is_tool_supported_for_media(
            ToolActionId::CropAndHorizon,
            img_clip
        ));
        assert!(!is_tool_supported_for_media(
            ToolActionId::CropAndHorizon,
            ActiveMediaClass::Pdf
        ));
        assert!(!is_tool_supported_for_media(
            ToolActionId::RotateLeft,
            ActiveMediaClass::Pdf
        ));
        assert!(!is_tool_supported_for_media(
            ToolActionId::CompressResize,
            ActiveMediaClass::Empty
        ));

        assert!(is_tool_supported_for_media(
            ToolActionId::PdfTextOcr,
            ActiveMediaClass::Pdf
        ));
        assert!(!is_tool_supported_for_media(
            ToolActionId::PdfTextOcr,
            img_file
        ));

        assert!(is_tool_supported_for_media(
            ToolActionId::DeleteToTrash,
            img_file
        ));
        assert!(is_tool_supported_for_media(
            ToolActionId::DeleteToTrash,
            ActiveMediaClass::Pdf
        ));
        assert!(!is_tool_supported_for_media(
            ToolActionId::DeleteToTrash,
            img_clip
        ));
        assert!(!is_tool_supported_for_media(
            ToolActionId::DeleteToTrash,
            ActiveMediaClass::Empty
        ));

        assert!(is_tool_supported_for_media(
            ToolActionId::Properties,
            ActiveMediaClass::Empty
        ));
    }
}
