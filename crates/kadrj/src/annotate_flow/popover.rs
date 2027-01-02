//! Hover-revealed annotation capsule popover (tool, color presets, stroke thickness, undo/clear).

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Row, Space, button, container, mouse_area, opaque, row};
use iced::{Background, Border, Color, Element, Length, Padding};
use kadrj_platform::{
    AnnotateThicknessPref, AnnotateToolPref, BottomBarStyle, FloatingBarOrientation,
};
use kadrj_ui::{IconName, TooltipPosition, UiTheme, icon, toolbar_separator, ui_tooltip};
use kadrj_viewer::{ANNOTATE_COLOR_PRESETS, normalize_annotate_color};
use rust_i18n::t;

use crate::app::{KadrjApp, Message};
use crate::overlays::{PanelShadowKind, floating_toolbar_rect, ui_panel_shadow};

use super::{AnnotateMessage, AnnotatePopoverAnchor};

const POPOVER_BRIDGE_PX: f32 = 6.0;
const POPOVER_EST_WIDTH: f32 = 426.0;
const POPOVER_EST_HEIGHT: f32 = 38.0;

fn pop_icon_btn<'a>(
    ui: &UiTheme,
    icon_name: IconName,
    active: bool,
    danger: bool,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let accent_fg = ui.palette.accent_fg.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.22);
    let hover_bg = ui.palette.surface_hover.to_iced();
    let danger_soft = ui.palette.danger.to_iced_alpha(0.16);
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

fn color_swatch_btn<'a>(
    ui: &UiTheme,
    hex: &str,
    rgb: [u8; 3],
    selected: bool,
) -> Element<'a, Message> {
    let side = ui.tokens.scaled(19.0);
    let fill = Color::from_rgb8(rgb[0], rgb[1], rgb[2]);
    let ring = if selected {
        ui.palette.overlay_text.to_iced()
    } else {
        ui.palette.overlay_border.to_iced()
    };
    let ring_w = if selected { 2.0 } else { 1.0 };
    let luma = 0.299 * f32::from(rgb[0]) + 0.587 * f32::from(rgb[1]) + 0.114 * f32::from(rgb[2]);
    let check_col = if luma > 155.0 {
        Color::from_rgb8(0x11, 0x18, 0x27)
    } else {
        Color::WHITE
    };
    let inner: Element<'a, Message> = if selected {
        icon(IconName::Check, ui.tokens.scaled(10.0), check_col).into()
    } else {
        Space::new().into()
    };
    button(
        container(inner)
            .width(Length::Fixed(side))
            .height(Length::Fixed(side))
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
    )
    .padding(0)
    .on_press(Message::Annotate(AnnotateMessage::SelectColor(
        hex.to_string(),
    )))
    .style(move |_, _| button::Style {
        background: Some(Background::Color(fill)),
        border: Border {
            color: ring,
            width: ring_w,
            radius: (side * 0.5).into(),
        },
        ..button::Style::default()
    })
    .into()
}

fn thickness_dot_btn<'a>(
    ui: &UiTheme,
    pref: AnnotateThicknessPref,
    dot_px: f32,
    selected: bool,
) -> Element<'a, Message> {
    let side = ui.tokens.scaled(24.0);
    let dot_d = ui.tokens.scaled(dot_px);
    let accent_soft = ui.palette.accent.to_iced_alpha(0.22);
    let hover_bg = ui.palette.surface_hover.to_iced();
    let dot_col = if selected {
        ui.palette.accent_fg.to_iced()
    } else {
        ui.palette.overlay_text.to_iced()
    };
    let radius = ui.tokens.radius.sm;
    let dot = container(
        Space::new()
            .width(Length::Fixed(dot_d))
            .height(Length::Fixed(dot_d)),
    )
    .style(move |_| container::Style {
        background: Some(Background::Color(dot_col)),
        border: Border {
            radius: (dot_d * 0.5).into(),
            ..Border::default()
        },
        ..container::Style::default()
    });
    button(
        container(dot)
            .width(Length::Fixed(side))
            .height(Length::Fixed(side))
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
    )
    .padding(0)
    .on_press(Message::Annotate(AnnotateMessage::SelectThickness(pref)))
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
                radius: radius.into(),
                ..Border::default()
            },
            ..button::Style::default()
        }
    })
    .into()
}

fn build_tool_group<'a>(
    ui: &UiTheme,
    cur_tool: AnnotateToolPref,
    tip_pos: TooltipPosition,
) -> Element<'a, Message> {
    row![
        ui_tooltip(
            ui,
            pop_icon_btn(
                ui,
                IconName::Pen,
                cur_tool == AnnotateToolPref::Pen,
                false,
                Some(Message::Annotate(AnnotateMessage::SelectTool(
                    AnnotateToolPref::Pen
                ))),
            ),
            t!("annotate.tool_pen"),
            tip_pos,
        ),
        ui_tooltip(
            ui,
            pop_icon_btn(
                ui,
                IconName::Highlighter,
                cur_tool == AnnotateToolPref::Highlighter,
                false,
                Some(Message::Annotate(AnnotateMessage::SelectTool(
                    AnnotateToolPref::Highlighter
                ))),
            ),
            t!("annotate.tool_highlighter"),
            tip_pos,
        ),
        ui_tooltip(
            ui,
            pop_icon_btn(
                ui,
                IconName::Eraser,
                cur_tool == AnnotateToolPref::Eraser,
                false,
                Some(Message::Annotate(AnnotateMessage::SelectTool(
                    AnnotateToolPref::Eraser
                ))),
            ),
            t!("annotate.tool_eraser"),
            tip_pos,
        ),
    ]
    .spacing(2)
    .align_y(Vertical::Center)
    .into()
}

fn build_thickness_group<'a>(
    ui: &UiTheme,
    cur_thick: AnnotateThicknessPref,
    tip_pos: TooltipPosition,
) -> Element<'a, Message> {
    row![
        ui_tooltip(
            ui,
            thickness_dot_btn(
                ui,
                AnnotateThicknessPref::Thin,
                4.0,
                cur_thick == AnnotateThicknessPref::Thin,
            ),
            t!("annotate.size_thin"),
            tip_pos,
        ),
        ui_tooltip(
            ui,
            thickness_dot_btn(
                ui,
                AnnotateThicknessPref::Medium,
                7.0,
                cur_thick == AnnotateThicknessPref::Medium,
            ),
            t!("annotate.size_medium"),
            tip_pos,
        ),
        ui_tooltip(
            ui,
            thickness_dot_btn(
                ui,
                AnnotateThicknessPref::Thick,
                10.0,
                cur_thick == AnnotateThicknessPref::Thick,
            ),
            t!("annotate.size_thick"),
            tip_pos,
        ),
    ]
    .spacing(2)
    .align_y(Vertical::Center)
    .into()
}

fn build_action_group<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    tip_pos: TooltipPosition,
) -> Element<'a, Message> {
    row![
        ui_tooltip(
            ui,
            pop_icon_btn(
                ui,
                IconName::Undo,
                false,
                false,
                app.annotate
                    .session
                    .can_undo()
                    .then_some(Message::Annotate(AnnotateMessage::Undo)),
            ),
            t!("keyact.undo"),
            tip_pos,
        ),
        ui_tooltip(
            ui,
            pop_icon_btn(
                ui,
                IconName::Trash,
                false,
                true,
                app.annotate
                    .session
                    .has_strokes()
                    .then_some(Message::Annotate(AnnotateMessage::Clear)),
            ),
            t!("annotate.clear_all"),
            tip_pos,
        ),
    ]
    .spacing(2)
    .align_y(Vertical::Center)
    .into()
}

pub(crate) fn build_annotate_capsule_card<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    tip_pos: TooltipPosition,
) -> Element<'a, Message> {
    let cur_tool = app.config.viewer.annotate_tool;
    let cur_thick = app.config.viewer.annotate_thickness;
    let (cur_hex, _) = normalize_annotate_color(&app.config.viewer.annotate_color_hex);
    let show_color_selected = cur_tool != AnnotateToolPref::Eraser;

    let tool_group = build_tool_group(ui, cur_tool, tip_pos);
    let mut swatches = Row::new().spacing(4).align_y(Vertical::Center);
    for &(hex, rgb) in ANNOTATE_COLOR_PRESETS {
        let selected = show_color_selected && cur_hex.eq_ignore_ascii_case(hex);
        swatches = swatches.push(color_swatch_btn(ui, hex, rgb, selected));
    }
    let sizes = build_thickness_group(ui, cur_thick, tip_pos);
    let actions = build_action_group(app, ui, tip_pos);

    let bg = ui.palette.overlay_surface.to_iced();
    let border_col = ui.palette.overlay_border.to_iced();
    let shadow = ui_panel_shadow(
        ui,
        app.config.ui_layout.panel_shadows,
        PanelShadowKind::Capsule,
    );
    let sep_h = ui.tokens.scaled(18.0);

    container(
        row![
            tool_group,
            toolbar_separator(ui, sep_h),
            swatches,
            toolbar_separator(ui, sep_h),
            sizes,
            toolbar_separator(ui, sep_h),
            actions,
        ]
        .spacing(6)
        .align_y(Vertical::Center),
    )
    .padding(Padding::from([5.0, 8.0]))
    .style(move |_| container::Style {
        background: Some(Background::Color(bg)),
        border: Border {
            color: border_col,
            width: 1.0,
            radius: 10.0.into(),
        },
        shadow,
        ..container::Style::default()
    })
    .into()
}

pub(crate) fn view_floating_annotate_popover<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
) -> Option<Element<'a, Message>> {
    if app.annotate.popover_anchor != Some(AnnotatePopoverAnchor::Floating)
        || app.fullscreen
        || app.floating_drag.is_some()
    {
        return None;
    }
    let vp_w = app.viewport_size.width as f32;
    let vp_h = app.viewport_size.height as f32;
    let (bar_x, bar_y, bar_w, bar_h) = floating_toolbar_rect(app, ui);
    let pop_w = ui.tokens.scaled(POPOVER_EST_WIDTH);
    let pop_h = ui.tokens.scaled(POPOVER_EST_HEIGHT);
    let vertical =
        app.config.ui_layout.floating_toolbar_orientation == FloatingBarOrientation::Vertical;

    let (align_x, align_y, outer_pad, bridge_pad, tip_pos) = if vertical {
        let top = (bar_y + (bar_h - pop_h) * 0.5).clamp(8.0, (vp_h - pop_h - 8.0).max(8.0));
        if bar_x > vp_w * 0.5 {
            (
                Horizontal::Right,
                Vertical::Top,
                Padding {
                    top,
                    right: (vp_w - bar_x).max(0.0),
                    bottom: 0.0,
                    left: 0.0,
                },
                Padding {
                    top: 0.0,
                    right: POPOVER_BRIDGE_PX,
                    bottom: 0.0,
                    left: 0.0,
                },
                TooltipPosition::Bottom,
            )
        } else {
            (
                Horizontal::Left,
                Vertical::Top,
                Padding {
                    top,
                    right: 0.0,
                    bottom: 0.0,
                    left: (bar_x + bar_w).max(0.0),
                },
                Padding {
                    top: 0.0,
                    right: 0.0,
                    bottom: 0.0,
                    left: POPOVER_BRIDGE_PX,
                },
                TooltipPosition::Bottom,
            )
        }
    } else {
        let left = (bar_x + (bar_w - pop_w) * 0.5).clamp(8.0, (vp_w - pop_w - 8.0).max(8.0));
        let place_below = bar_y + bar_h + pop_h + 16.0 <= vp_h || bar_y < vp_h * 0.5;
        if place_below {
            (
                Horizontal::Left,
                Vertical::Top,
                Padding {
                    top: (bar_y + bar_h).max(0.0),
                    right: 0.0,
                    bottom: 0.0,
                    left,
                },
                Padding {
                    top: POPOVER_BRIDGE_PX,
                    right: 0.0,
                    bottom: 0.0,
                    left: 0.0,
                },
                TooltipPosition::Bottom,
            )
        } else {
            (
                Horizontal::Left,
                Vertical::Bottom,
                Padding {
                    top: 0.0,
                    right: 0.0,
                    bottom: (vp_h - bar_y).max(0.0),
                    left,
                },
                Padding {
                    top: 0.0,
                    right: 0.0,
                    bottom: POPOVER_BRIDGE_PX,
                    left: 0.0,
                },
                TooltipPosition::Top,
            )
        }
    };

    let card = build_annotate_capsule_card(app, ui, tip_pos);
    let interactive = mouse_area(container(card).padding(bridge_pad))
        .on_enter(Message::Annotate(AnnotateMessage::HoverPopover(true)))
        .on_exit(Message::Annotate(AnnotateMessage::HoverPopover(false)));

    Some(
        container(opaque(interactive))
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(outer_pad)
            .align_x(align_x)
            .align_y(align_y)
            .into(),
    )
}

pub(crate) fn view_global_annotate_popover<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
) -> Option<Element<'a, Message>> {
    if app.settings_open || app.active_popover.is_some() {
        return None;
    }
    let anchor = app.annotate.popover_anchor?;
    let (align_x, outer_pad) = match anchor {
        AnnotatePopoverAnchor::Floating => return None,
        AnnotatePopoverAnchor::Fullscreen => {
            if !app.fullscreen || !app.fullscreen_bar_visible {
                return None;
            }
            (
                Horizontal::Center,
                Padding {
                    top: 0.0,
                    right: 0.0,
                    bottom: 20.0 + ui.tokens.scaled(44.0),
                    left: 0.0,
                },
            )
        }
        AnnotatePopoverAnchor::BottomBar => {
            if app.fullscreen {
                return None;
            }
            let bar_h = ui.tokens.scaled(46.0);
            if app.config.ui_layout.bottom_bar_style == BottomBarStyle::Capsule && !app.edit_ui_mode
            {
                (
                    Horizontal::Center,
                    Padding {
                        top: 0.0,
                        right: 0.0,
                        bottom: 14.0 + bar_h,
                        left: 0.0,
                    },
                )
            } else {
                (
                    Horizontal::Right,
                    Padding {
                        top: 0.0,
                        right: 12.0,
                        bottom: bar_h,
                        left: 0.0,
                    },
                )
            }
        }
    };
    let card = build_annotate_capsule_card(app, ui, TooltipPosition::Top);
    let bridge = Padding {
        top: 0.0,
        right: 0.0,
        bottom: POPOVER_BRIDGE_PX,
        left: 0.0,
    };
    let interactive = mouse_area(container(card).padding(bridge))
        .on_enter(Message::Annotate(AnnotateMessage::HoverPopover(true)))
        .on_exit(Message::Annotate(AnnotateMessage::HoverPopover(false)));

    Some(
        container(opaque(interactive))
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(outer_pad)
            .align_x(align_x)
            .align_y(Vertical::Bottom)
            .into(),
    )
}
