//! Floating editing toolbar, edge navigation arrows, confirmation dialogs, and popover re-exports.

mod popovers;

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{
    Column, Row, Space, button, container, mouse_area, opaque, row, stack, text, text_input,
};
use iced::{Background, Border, Color, Element, Length, Padding, Shadow, Vector, mouse};
use kadrj_platform::{
    ActionPlacement, AnnotateUnsavedBehavior, EdgeNavIconStyle, EdgeNavMode,
    FloatingBarOrientation, UiLayoutConfig, UiShadowLevel,
};
use kadrj_ui::{
    ButtonTone, IconName, TooltipPosition, UiTheme, action_button, icon, modal_dialog, ui_tooltip,
};
use kadrj_viewer::{ActionId, QatActionId, ToolActionId, actions_in_placement};
use rust_i18n::t;

use crate::annotate_flow::{AnnotateMessage, AnnotatePopoverAnchor};
use crate::app::{KadrjApp, Message, PdfPasswordPrompt, PendingBoundaryNav, pdf_password_input_id};
use crate::bottom_bar::tool_icon;
use crate::settings_view::SettingsTab;
use crate::viewer_canvas::EdgeHoverZone;

pub use self::popovers::view_active_popover;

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
        ToolActionId::FlipHorizontal
        | ToolActionId::FlipVertical
        | ToolActionId::CropAndHorizon => matches!(media, ActiveMediaClass::Image { .. }),
        ToolActionId::RotateLeft
        | ToolActionId::RotateRight
        | ToolActionId::Annotate
        | ToolActionId::CompressResize => {
            matches!(
                media,
                ActiveMediaClass::Image { .. } | ActiveMediaClass::Pdf
            )
        }
        ToolActionId::PdfTextOcr
        | ToolActionId::PdfSearch
        | ToolActionId::PdfStampSign
        | ToolActionId::PdfPageOrganizer
        | ToolActionId::PdfReadingMode => {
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
        ToolActionId::Annotate => "action.annotate",
        ToolActionId::CompressResize => "action.compress",
        ToolActionId::BatchMode => "action.batch",
        ToolActionId::ContactSheet => "action.contact_sheet",
        ToolActionId::PdfTextOcr => "action.pdf_text",
        ToolActionId::PdfSearch => "action.pdf_search",
        ToolActionId::PdfStampSign => "action.pdf_stamp",
        ToolActionId::PdfPageOrganizer => "action.pdf_organizer",
        ToolActionId::PdfReadingMode => "action.pdf_reading_mode",
    };
    let base = t!(key).into_owned();
    if tool.is_planned() {
        format!("{base} ({})", t!("settings.planned_badge"))
    } else {
        base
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

fn float_icon_btn<'a>(
    ui: &UiTheme,
    icon_name: IconName,
    active: bool,
    danger: bool,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let accent_fg = ui.palette.accent_fg.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.20);
    let hover_bg = ui.palette.surface_hover.to_iced();
    let danger_soft = ui.palette.danger.to_iced_alpha(0.14);
    let danger_col = ui.palette.danger.to_iced();
    let fg = if on_press.is_none() {
        ui.palette.overlay_text_muted.to_iced()
    } else if active {
        accent_fg
    } else {
        ui.palette.overlay_text.to_iced()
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
            background: Some(Background::Color(if active {
                accent_soft
            } else if hovered && danger {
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

fn compute_floating_top_avoiding_search(
    viewport: (f32, f32),
    bar_origin: (f32, f32),
    bar_size: (f32, f32),
    search_size: (f32, f32),
) -> Option<f32> {
    let search_left = (viewport.0 - FLOATING_EDGE_MARGIN - search_size.0).max(0.0);
    let search_bottom = FLOATING_EDGE_MARGIN + search_size.1;
    let horiz_overlap = bar_origin.0 + bar_size.0 > search_left - 4.0 && bar_origin.0 < viewport.0;
    let vert_overlap =
        bar_origin.1 < search_bottom + 6.0 && bar_origin.1 + bar_size.1 > FLOATING_EDGE_MARGIN;
    if horiz_overlap && vert_overlap {
        let shifted = search_bottom + 8.0;
        if shifted + bar_size.1 <= viewport.1 - 8.0 {
            return Some(shifted);
        }
    }
    None
}

#[must_use]
pub(crate) fn floating_toolbar_rect(app: &KadrjApp, ui: &UiTheme) -> (f32, f32, f32, f32) {
    let vp = (
        app.viewport_size.width as f32,
        app.viewport_size.height as f32,
    );
    let bar_size = floating_toolbar_bounds_size(app, ui);
    let rel = active_floating_rel(app);
    let (left, mut top) = floating_rel_to_px(rel, vp, bar_size);
    if app.is_pdf_active()
        && app.pdf_tools.search.open
        && app.floating_drag.is_none()
        && let Some(shifted) = compute_floating_top_avoiding_search(
            vp,
            (left, top),
            bar_size,
            (ui.tokens.scaled(360.0), ui.tokens.scaled(40.0)),
        )
    {
        top = shifted;
    }
    (left, top, bar_size.0, bar_size.1)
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

    let search_shift_top =
        if app.is_pdf_active() && app.pdf_tools.search.open && app.floating_drag.is_none() {
            let bar_origin = floating_rel_to_px((rx, ry), vp, bar_size);
            let search_size = (ui.tokens.scaled(360.0), ui.tokens.scaled(40.0));
            compute_floating_top_avoiding_search(vp, bar_origin, bar_size, search_size)
        } else {
            None
        };

    let (align_y, top, bottom) = if let Some(shifted_top) = search_shift_top {
        (Vertical::Top, shifted_top, 0.0)
    } else if (ry - 0.5).abs() <= FLOATING_CENTER_EPS {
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
        let active = (tool == ToolActionId::Annotate && app.is_annotate_active())
            || (tool == ToolActionId::PdfTextOcr && app.pdf_tools.text_tool_active)
            || (tool == ToolActionId::PdfSearch && app.pdf_tools.search.open)
            || (tool == ToolActionId::PdfStampSign && app.is_pdf_sign_open());
        let btn_icon = if tool == ToolActionId::Annotate {
            app.annotate_button_icon()
        } else {
            tool_icon(tool)
        };
        let btn = float_icon_btn(
            ui,
            btn_icon,
            active,
            tool == ToolActionId::DeleteToTrash,
            enabled.then_some(Message::RunToolAction(tool)),
        );
        if tool == ToolActionId::Annotate && enabled && !dragging {
            let hovered_btn = mouse_area(btn)
                .on_enter(Message::Annotate(AnnotateMessage::HoverButton(
                    AnnotatePopoverAnchor::Floating,
                    true,
                )))
                .on_exit(Message::Annotate(AnnotateMessage::HoverButton(
                    AnnotatePopoverAnchor::Floating,
                    false,
                )))
                .into();
            items.push(maybe_float_tip(
                ui,
                hovered_btn,
                tool_label(tool),
                tip_pos,
                app.annotate.popover_open(),
            ));
        } else {
            items.push(maybe_float_tip(
                ui,
                btn,
                tool_label(tool),
                tip_pos,
                dragging,
            ));
        }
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
        && app.floating_drag.is_none()
        && !app.annotate.popover_open();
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

#[must_use]
pub fn view_unsaved_annotations_dialog<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let file_name = app
        .active_path
        .as_deref()
        .and_then(std::path::Path::file_name)
        .map_or_else(
            || t!("edit.unsaved_untitled").into_owned(),
            |name| name.to_string_lossy().into_owned(),
        );
    let body_text = format!("{}: «{file_name}»?", t!("annotate.unsaved_body"));
    let checked = app.annotate.remember_choice;
    let accent = ui.palette.accent.to_iced();
    let border_col = if checked {
        accent
    } else {
        ui.palette.border_strong.to_iced()
    };
    let box_bg = if checked {
        accent
    } else {
        ui.palette.surface_sunken.to_iced()
    };
    let box_inner: Element<'a, Message> = if checked {
        icon(IconName::Check, ui.tokens.scaled(11.0), Color::WHITE).into()
    } else {
        Space::new().into()
    };
    let check_box = container(box_inner)
        .width(Length::Fixed(ui.tokens.scaled(16.0)))
        .height(Length::Fixed(ui.tokens.scaled(16.0)))
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .style(move |_| container::Style {
            background: Some(Background::Color(box_bg)),
            border: Border {
                color: border_col,
                width: 1.0,
                radius: 4.0.into(),
            },
            ..container::Style::default()
        });
    let remember_btn = button(
        row![
            check_box,
            text(t!("annotate.unsaved_remember").into_owned())
                .size(ui.tokens.text.caption)
                .color(ui.palette.text_primary.to_iced()),
        ]
        .spacing(8)
        .align_y(Vertical::Center),
    )
    .padding(Padding::from([2.0, 0.0]))
    .on_press(Message::Annotate(AnnotateMessage::ToggleRememberChoice))
    .style(|_, _| button::Style {
        background: None,
        ..button::Style::default()
    });
    let body = Column::new()
        .spacing(ui.tokens.spacing.sm)
        .push(
            text(body_text)
                .size(ui.tokens.text.body)
                .color(ui.palette.text_secondary.to_iced()),
        )
        .push(remember_btn);
    let footer = row![
        action_button(
            ui,
            t!("edit.unsaved_discard"),
            None,
            ButtonTone::Danger,
            Some(Message::Annotate(AnnotateMessage::UnsavedChoose(
                AnnotateUnsavedBehavior::Discard
            ))),
        ),
        action_button(
            ui,
            t!("file.save_as"),
            None,
            ButtonTone::Secondary,
            Some(Message::Annotate(AnnotateMessage::UnsavedChoose(
                AnnotateUnsavedBehavior::SaveAs
            ))),
        ),
        action_button(
            ui,
            t!("edit.unsaved_save"),
            Some(IconName::Save),
            ButtonTone::Primary,
            Some(Message::Annotate(AnnotateMessage::UnsavedChoose(
                AnnotateUnsavedBehavior::Save
            ))),
        ),
    ]
    .spacing(ui.tokens.spacing.sm);
    modal_dialog(
        ui,
        t!("annotate.unsaved_title"),
        body,
        footer,
        Some((
            Message::Annotate(AnnotateMessage::UnsavedCancel),
            t!("edit.unsaved_cancel").into_owned(),
        )),
    )
}

#[must_use]
pub fn view_pdf_password_dialog<'a>(
    prompt: &PdfPasswordPrompt,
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
    let placeholder = t!("pdf.password_placeholder").into_owned();

    let pw_field = text_input(&placeholder, &prompt.input)
        .id(pdf_password_input_id())
        .secure(true)
        .on_input(Message::PdfPasswordChanged)
        .on_submit(Message::PdfPasswordSubmit)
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

    let body_text = format!("{}: «{}»", t!("pdf.password_body"), prompt.file_name);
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
            text(t!("pdf.password_wrong").into_owned())
                .size(ui.tokens.text.caption)
                .color(ui.palette.danger.to_iced()),
        );
    }

    let can_submit = !prompt.input.is_empty() && !prompt.submitting;
    let footer = row![
        action_button(
            ui,
            t!("edit.cancel"),
            None,
            ButtonTone::Secondary,
            Some(Message::PdfPasswordCancel),
        ),
        action_button(
            ui,
            t!("pdf.password_open"),
            Some(IconName::Check),
            ButtonTone::Primary,
            can_submit.then_some(Message::PdfPasswordSubmit),
        ),
    ]
    .spacing(ui.tokens.spacing.sm);

    modal_dialog(
        ui,
        t!("pdf.password_title"),
        body,
        footer,
        Some((
            Message::PdfPasswordCancel,
            t!("edit.unsaved_cancel").into_owned(),
        )),
    )
}

#[cfg(test)]
mod tests {
    use kadrj_viewer::ToolActionId;

    use super::{
        ActiveMediaClass, FLOATING_EDGE_MARGIN, compute_floating_top_avoiding_search,
        floating_rel_to_px, is_tool_supported_for_media, px_to_floating_rel,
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
    fn floating_toolbar_shifts_below_open_pdf_search_bar() {
        let shifted = compute_floating_top_avoiding_search(
            (1280.0, 720.0),
            (1048.0, 12.0),
            (220.0, 36.0),
            (360.0, 40.0),
        );
        assert_eq!(shifted, Some(60.0));

        let top_left = compute_floating_top_avoiding_search(
            (1280.0, 720.0),
            (12.0, 12.0),
            (220.0, 36.0),
            (360.0, 40.0),
        );
        assert_eq!(top_left, None);

        let vertical_mid = compute_floating_top_avoiding_search(
            (1280.0, 720.0),
            (1232.0, 250.0),
            (36.0, 220.0),
            (360.0, 40.0),
        );
        assert_eq!(vertical_mid, None);

        let tiny_viewport = compute_floating_top_avoiding_search(
            (800.0, 90.0),
            (568.0, 12.0),
            (220.0, 36.0),
            (360.0, 40.0),
        );
        assert_eq!(tiny_viewport, None);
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
        assert!(is_tool_supported_for_media(
            ToolActionId::RotateLeft,
            ActiveMediaClass::Pdf
        ));
        assert!(!is_tool_supported_for_media(
            ToolActionId::FlipHorizontal,
            ActiveMediaClass::Pdf
        ));
        assert!(is_tool_supported_for_media(
            ToolActionId::Annotate,
            img_file
        ));
        assert!(is_tool_supported_for_media(
            ToolActionId::Annotate,
            img_clip
        ));
        assert!(is_tool_supported_for_media(
            ToolActionId::Annotate,
            ActiveMediaClass::Pdf
        ));
        assert!(!is_tool_supported_for_media(
            ToolActionId::Annotate,
            ActiveMediaClass::Empty
        ));
        assert!(!is_tool_supported_for_media(
            ToolActionId::CompressResize,
            ActiveMediaClass::Empty
        ));

        for pdf_tool in [
            ToolActionId::PdfTextOcr,
            ToolActionId::PdfSearch,
            ToolActionId::PdfStampSign,
            ToolActionId::PdfPageOrganizer,
            ToolActionId::PdfReadingMode,
        ] {
            assert!(is_tool_supported_for_media(pdf_tool, ActiveMediaClass::Pdf));
            assert!(!is_tool_supported_for_media(pdf_tool, img_file));
        }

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
