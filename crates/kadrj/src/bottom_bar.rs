//! Docked/capsule bottom bar (3 blocks with elevated center navigation capsule)
//! and fullscreen floating slideshow capsule with auto-hide and progress bar.

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Row, Space, button, column, container, mouse_area, row, stack, text};
use iced::{Background, Border, Color, Element, Length, Padding};
use kadrj_platform::{
    ActionPlacement, BackdropMode, BottomBarBlockId, BottomBarStyle, EditPanelPosition,
    PdfModeSwitcherStyle, PdfViewMode,
};
use kadrj_ui::{
    ButtonTone, IconName, TooltipPosition, UiTheme, action_button, hairline_h, icon,
    toolbar_separator, ui_tooltip,
};
use kadrj_viewer::{ActionId, SEPARATOR_ITEM, ToolActionId, resolved_block_items};
use rust_i18n::t;

use crate::annotate_flow::{AnnotateMessage, AnnotatePopoverAnchor};
use crate::app::{KadrjApp, Message, PopoverKind};
use crate::overlays::{
    ActiveMediaClass, PanelShadowKind, active_media_class, is_tool_supported_for_media, tool_label,
    ui_panel_shadow, visible_tools_in_placement,
};
use crate::viewer_canvas::backdrop_colors;

#[must_use]
pub const fn pdf_mode_icon(mode: PdfViewMode) -> IconName {
    match mode {
        PdfViewMode::Single => IconName::PdfSingle,
        PdfViewMode::Continuous => IconName::PdfContinuous,
        PdfViewMode::Spread => IconName::PdfSpread,
        PdfViewMode::ContinuousSpread => IconName::PdfSpreadContinuous,
    }
}

#[must_use]
pub const fn tool_icon(tool: ToolActionId) -> IconName {
    match tool {
        ToolActionId::Properties => IconName::Info,
        ToolActionId::DeleteToTrash => IconName::Trash,
        ToolActionId::RotateLeft => IconName::RotateCcw,
        ToolActionId::RotateRight => IconName::RotateCw,
        ToolActionId::FlipHorizontal => IconName::FlipHorizontal,
        ToolActionId::FlipVertical => IconName::FlipVertical,
        ToolActionId::CropAndHorizon => IconName::Crop,
        ToolActionId::Annotate => IconName::Pen,
        ToolActionId::CompressResize => IconName::Compress,
        ToolActionId::BatchMode => IconName::FolderOpen,
        ToolActionId::ContactSheet => IconName::Printer,
        ToolActionId::PdfTextOcr => IconName::Type,
        ToolActionId::PdfSearch => IconName::Search,
        ToolActionId::PdfStampSign => IconName::Check,
        ToolActionId::PdfPageOrganizer => IconName::PdfSpreadContinuous,
        ToolActionId::PdfReadingMode => IconName::Moon,
    }
}

fn bar_btn<'a>(
    ui: &UiTheme,
    icon_name: IconName,
    active: bool,
    danger: bool,
    compact: bool,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let accent_fg = ui.palette.accent_fg.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.16);
    let danger_col = ui.palette.danger.to_iced();
    let danger_soft = ui.palette.danger.to_iced_alpha(0.14);
    let hover_bg = ui.palette.surface_hover.to_iced();
    let normal_fg = ui.palette.text_secondary.to_iced();
    let muted_fg = ui.palette.text_muted.to_iced();
    let radius = ui.tokens.radius.sm;
    let side = ui.tokens.scaled(if compact { 24.0 } else { 28.0 });
    let icon_sz = ui.tokens.scaled(if compact { 14.0 } else { 15.0 });

    let icon_color = if on_press.is_none() {
        muted_fg
    } else if active {
        accent_fg
    } else {
        normal_fg
    };

    button(
        container(icon(icon_name, icon_sz, icon_color))
            .width(Length::Fixed(side))
            .height(Length::Fixed(side))
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
    )
    .padding(0)
    .on_press_maybe(on_press)
    .style(move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if active {
            accent_soft
        } else if hovered && danger {
            danger_soft
        } else if hovered {
            hover_bg
        } else {
            Color::TRANSPARENT
        };
        let border_col = if hovered && danger {
            danger_col
        } else {
            Color::TRANSPARENT
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if hovered && danger {
                danger_col
            } else {
                icon_color
            },
            border: Border {
                color: border_col,
                width: if hovered && danger { 1.0 } else { 0.0 },
                radius: radius.into(),
            },
            ..button::Style::default()
        }
    })
    .into()
}

fn mini_chip_button<'a>(
    ui: &UiTheme,
    label: impl Into<String>,
    trailing_icon: Option<IconName>,
    active: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let accent_fg = ui.palette.accent_fg.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.18);
    let hover_bg = ui.palette.surface_hover.to_iced();
    let normal_fg = ui.palette.text_primary.to_iced();
    let fg = if active { accent_fg } else { normal_fg };
    let border_col = if active {
        ui.palette.accent_border.to_iced()
    } else {
        ui.palette.border.to_iced()
    };

    let mut content = Row::new().spacing(4).align_y(Vertical::Center).push(
        text(label.into())
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.tabular)
            .color(fg),
    );
    if let Some(icon_name) = trailing_icon {
        let icon_col = if active {
            accent_fg
        } else {
            ui.palette.text_secondary.to_iced()
        };
        content = content.push(icon(icon_name, ui.tokens.scaled(13.0), icon_col));
    }

    button(content)
        .padding(Padding::from([3.0, 8.0]))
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
                    color: border_col,
                    width: 1.0,
                    radius: 6.0.into(),
                },
                ..button::Style::default()
            }
        })
        .into()
}

fn backdrop_label(mode: BackdropMode) -> String {
    let key = match mode {
        BackdropMode::Auto => "backdrop.auto",
        BackdropMode::Checker => "backdrop.checker",
        BackdropMode::DarkGray => "backdrop.dark_gray",
        BackdropMode::LightGray => "backdrop.light_gray",
        BackdropMode::Black => "backdrop.black",
        BackdropMode::White => "backdrop.white",
        BackdropMode::WindowBg => "backdrop.window_bg",
    };
    t!(key).into_owned()
}

fn backdrop_swatch<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let (primary, secondary) = backdrop_colors(ui, app.config.viewer.backdrop);
    let border_col = ui.palette.border_strong.to_iced();
    let hover_bg = ui.palette.surface_hover.to_iced();
    let radius = ui.tokens.radius.sm;
    let side = ui.tokens.scaled(28.0);

    let swatch_inner: Element<'a, Message> = if let Some(alt) = secondary {
        let tile = |col: Color| {
            container(
                Space::new()
                    .width(Length::Fixed(6.0))
                    .height(Length::Fixed(6.0)),
            )
            .style(move |_| container::Style {
                background: Some(Background::Color(col)),
                ..container::Style::default()
            })
        };
        column![
            row![tile(primary), tile(alt)],
            row![tile(alt), tile(primary)],
        ]
        .into()
    } else {
        container(
            Space::new()
                .width(Length::Fixed(12.0))
                .height(Length::Fixed(12.0)),
        )
        .style(move |_| container::Style {
            background: Some(Background::Color(primary)),
            ..container::Style::default()
        })
        .into()
    };

    let framed = container(swatch_inner).style(move |_| container::Style {
        border: Border {
            color: border_col,
            width: 1.0,
            radius: 3.0.into(),
        },
        ..container::Style::default()
    });

    let btn = button(
        container(framed)
            .width(Length::Fixed(side))
            .height(Length::Fixed(side))
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
    )
    .padding(0)
    .on_press(Message::CycleBackdrop)
    .style(move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if hovered {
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
    });

    ui_tooltip(
        ui,
        btn,
        backdrop_label(app.config.viewer.backdrop),
        TooltipPosition::Top,
    )
}

fn build_zoom_controls<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let pct = app
        .fitter
        .zoom_percent(app.viewport_size, app.active_reserved_space());
    let has_content = app.active_handle.is_some()
        || app.pdf_info.is_some()
        || app.frame_state.stale_visual.is_some();

    let zoom_label = row![
        icon(
            IconName::FitScreen,
            ui.tokens.scaled(13.0),
            ui.palette.text_secondary.to_iced(),
        ),
        text(format!("{pct}%"))
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.tabular)
            .color(ui.palette.text_primary.to_iced()),
        icon(
            IconName::ChevronDown,
            ui.tokens.scaled(10.0),
            ui.palette.text_muted.to_iced(),
        ),
    ]
    .spacing(5)
    .align_y(Vertical::Center);

    let pill_bg = ui.palette.surface_sunken.to_iced();
    let hover_bg = ui.palette.surface_hover.to_iced();
    let border_col = ui.palette.border.to_iced();
    let border_hover = ui.palette.border_strong.to_iced();
    let radius = ui.tokens.radius.sm;

    let zoom_pill = button(
        container(zoom_label)
            .height(Length::Fixed(ui.tokens.scaled(28.0)))
            .padding(Padding::from([0.0, 8.0]))
            .align_y(Vertical::Center),
    )
    .padding(0)
    .on_press_maybe(has_content.then_some(Message::OpenPopover(PopoverKind::Zoom)))
    .style(move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if hovered { hover_bg } else { pill_bg })),
            border: Border {
                color: if hovered { border_hover } else { border_col },
                width: 1.0,
                radius: radius.into(),
            },
            ..button::Style::default()
        }
    });
    if app.active_popover == Some(PopoverKind::Zoom) {
        zoom_pill.into()
    } else {
        ui_tooltip(ui, zoom_pill, t!("tip.zoom_menu"), TooltipPosition::Top)
    }
}

fn build_pdf_mode_dropdown_button<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let open = app.active_popover == Some(PopoverKind::PdfModes);
    let accent_fg = ui.palette.accent_fg.to_iced();
    let accent_border = ui.palette.accent_border.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.16);
    let pill_bg = ui.palette.surface_sunken.to_iced();
    let hover_bg = ui.palette.surface_hover.to_iced();
    let border_col = ui.palette.border.to_iced();
    let border_hover = ui.palette.border_strong.to_iced();
    let fg = if open {
        accent_fg
    } else {
        ui.palette.text_secondary.to_iced()
    };
    let radius = ui.tokens.radius.sm;

    let label = row![
        icon(
            pdf_mode_icon(app.config.viewer.pdf_view_mode),
            ui.tokens.scaled(15.0),
            fg,
        ),
        icon(
            IconName::ChevronDown,
            ui.tokens.scaled(10.0),
            if open {
                accent_fg
            } else {
                ui.palette.text_muted.to_iced()
            },
        ),
    ]
    .spacing(4)
    .align_y(Vertical::Center);

    let btn = button(
        container(label)
            .height(Length::Fixed(ui.tokens.scaled(28.0)))
            .padding(Padding::from([0.0, 7.0]))
            .align_y(Vertical::Center),
    )
    .padding(0)
    .on_press(Message::TogglePdfModesPopover)
    .style(move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if open {
                accent_soft
            } else if hovered {
                hover_bg
            } else {
                pill_bg
            })),
            border: Border {
                color: if open {
                    accent_border
                } else if hovered {
                    border_hover
                } else {
                    border_col
                },
                width: 1.0,
                radius: radius.into(),
            },
            ..button::Style::default()
        }
    });

    let content: Element<'a, Message> = if open {
        btn.into()
    } else {
        ui_tooltip(ui, btn, t!("tip.pdf_layout"), TooltipPosition::Top)
    };
    mouse_area(content)
        .on_enter(Message::PdfSwitcherHover(true))
        .on_exit(Message::PdfSwitcherHover(false))
        .into()
}

fn build_backdrop_or_pdf_modes<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    if app.is_pdf_active() {
        let use_expanded = app.config.viewer.pdf_mode_switcher_style
            == PdfModeSwitcherStyle::Expanded
            && (app.config.ui_layout.bottom_bar_style == BottomBarStyle::Docked
                || app.edit_ui_mode);
        if !use_expanded {
            return build_pdf_mode_dropdown_button(app, ui);
        }
        let mode = app.config.viewer.pdf_view_mode;
        let grp_bg = ui.palette.surface_sunken.to_iced();
        let grp_border = ui.palette.border.to_iced();
        let grp = row![
            ui_tooltip(
                ui,
                bar_btn(
                    ui,
                    IconName::PdfSingle,
                    mode == PdfViewMode::Single,
                    false,
                    true,
                    Some(Message::SetPdfViewMode(PdfViewMode::Single)),
                ),
                t!("pdf.single"),
                TooltipPosition::Top,
            ),
            ui_tooltip(
                ui,
                bar_btn(
                    ui,
                    IconName::PdfContinuous,
                    mode == PdfViewMode::Continuous,
                    false,
                    true,
                    Some(Message::SetPdfViewMode(PdfViewMode::Continuous)),
                ),
                t!("pdf.continuous"),
                TooltipPosition::Top,
            ),
            ui_tooltip(
                ui,
                bar_btn(
                    ui,
                    IconName::PdfSpread,
                    mode == PdfViewMode::Spread,
                    false,
                    true,
                    Some(Message::SetPdfViewMode(PdfViewMode::Spread)),
                ),
                t!("pdf.spread"),
                TooltipPosition::Top,
            ),
            ui_tooltip(
                ui,
                bar_btn(
                    ui,
                    IconName::PdfSpreadContinuous,
                    mode == PdfViewMode::ContinuousSpread,
                    false,
                    true,
                    Some(Message::SetPdfViewMode(PdfViewMode::ContinuousSpread)),
                ),
                t!("pdf.continuous_spread"),
                TooltipPosition::Top,
            ),
        ]
        .spacing(2)
        .align_y(Vertical::Center);

        return container(grp)
            .padding(2.0)
            .style(move |_| container::Style {
                background: Some(Background::Color(grp_bg)),
                border: Border {
                    color: grp_border,
                    width: 1.0,
                    radius: 6.0.into(),
                },
                ..container::Style::default()
            })
            .into();
    }

    if app.is_multipage_active() || app.window_size.width < 680.0 {
        return Space::new().width(Length::Shrink).into();
    }

    backdrop_swatch(app, ui)
}

fn nav_pill_segment<'a>(
    ui: &UiTheme,
    icon_name: IconName,
    width_px: f32,
    is_center_fs: bool,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let accent_border = ui.palette.accent_border.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.16);
    let accent_hover = ui.palette.accent.to_iced_alpha(0.28);
    let hover_bg = ui.palette.surface_hover.to_iced();
    let fg_normal = if is_center_fs {
        ui.palette.accent_fg.to_iced()
    } else if on_press.is_some() {
        ui.palette.text_secondary.to_iced()
    } else {
        ui.palette.text_muted.to_iced()
    };
    let seg_h = ui.tokens.scaled(32.0);
    let seg_w = ui.tokens.scaled(width_px);
    let icon_sz = ui.tokens.scaled(18.0);
    let radius = if is_center_fs { 8.0 } else { 999.0 };

    button(
        container(icon(icon_name, icon_sz, fg_normal))
            .width(Length::Fixed(seg_w))
            .height(Length::Fixed(seg_h))
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
    )
    .padding(0)
    .on_press_maybe(on_press)
    .style(move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if is_center_fs {
            if hovered { accent_hover } else { accent_soft }
        } else if hovered {
            hover_bg
        } else {
            Color::TRANSPARENT
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: fg_normal,
            border: Border {
                color: if is_center_fs && hovered {
                    accent_border
                } else {
                    Color::TRANSPARENT
                },
                width: if is_center_fs && hovered { 1.0 } else { 0.0 },
                radius: radius.into(),
            },
            ..button::Style::default()
        }
    })
    .into()
}

fn build_nav_capsule<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let can_prev = app.can_step_item(-1);
    let can_next = app.can_step_item(1);

    let sep_col = ui.palette.border.to_iced();
    let v_sep = || {
        container(
            Space::new()
                .width(Length::Fixed(1.0))
                .height(Length::Fixed(ui.tokens.scaled(22.0))),
        )
        .style(move |_| container::Style {
            background: Some(Background::Color(sep_col)),
            ..container::Style::default()
        })
    };

    let bg = ui.palette.surface_raised.to_iced();
    let border_col = ui.palette.border_strong.to_iced();
    let pill_shadow = ui_panel_shadow(
        ui,
        app.config.ui_layout.panel_shadows,
        PanelShadowKind::NavPill,
    );

    let inner = row![
        ui_tooltip(
            ui,
            nav_pill_segment(
                ui,
                IconName::ChevronLeft,
                46.0,
                false,
                can_prev.then_some(Message::TriggerAction(ActionId::PrevItem)),
            ),
            t!("keyact.prev_item"),
            TooltipPosition::Top,
        ),
        v_sep(),
        container(ui_tooltip(
            ui,
            nav_pill_segment(
                ui,
                IconName::Fullscreen,
                50.0,
                true,
                Some(Message::ToggleFullscreen),
            ),
            t!("file.fullscreen"),
            TooltipPosition::Top,
        ))
        .padding(Padding::from([0.0, 2.0])),
        v_sep(),
        ui_tooltip(
            ui,
            nav_pill_segment(
                ui,
                IconName::ChevronRight,
                46.0,
                false,
                can_next.then_some(Message::TriggerAction(ActionId::NextItem)),
            ),
            t!("keyact.next_item"),
            TooltipPosition::Top,
        ),
    ]
    .align_y(Vertical::Center);

    container(inner)
        .height(Length::Fixed(ui.tokens.scaled(36.0)))
        .padding(Padding::from([0.0, 2.0]))
        .align_y(Vertical::Center)
        .style(move |_| container::Style {
            background: Some(Background::Color(bg)),
            border: Border {
                color: border_col,
                width: 1.0,
                radius: 999.0.into(),
            },
            shadow: pill_shadow,
            ..container::Style::default()
        })
        .into()
}

fn build_right_actions<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let mut row_el = Row::new().spacing(2).align_y(Vertical::Center);
    let media = active_media_class(app);
    let tools = visible_tools_in_placement(app, ActionPlacement::Right);
    for tool in tools {
        let active = (tool == ToolActionId::Properties
            && app.config.ui_layout.show_properties_panel)
            || (tool == ToolActionId::Annotate && app.is_annotate_active())
            || (tool == ToolActionId::PdfTextOcr && app.pdf_tools.text_tool_active)
            || (tool == ToolActionId::PdfSearch && app.pdf_tools.search.open)
            || (tool == ToolActionId::PdfStampSign && app.is_pdf_sign_open());
        let danger = tool == ToolActionId::DeleteToTrash;
        let enabled = is_tool_supported_for_media(tool, media);
        let btn_icon = if tool == ToolActionId::Annotate {
            app.annotate_button_icon()
        } else {
            tool_icon(tool)
        };
        let btn = bar_btn(
            ui,
            btn_icon,
            active,
            danger,
            false,
            enabled.then_some(Message::RunToolAction(tool)),
        );
        if tool == ToolActionId::Annotate && enabled {
            let hovered: Element<'a, Message> = mouse_area(btn)
                .on_enter(Message::Annotate(AnnotateMessage::HoverButton(
                    AnnotatePopoverAnchor::BottomBar,
                    true,
                )))
                .on_exit(Message::Annotate(AnnotateMessage::HoverButton(
                    AnnotatePopoverAnchor::BottomBar,
                    false,
                )))
                .into();
            if app.annotate.popover_open() {
                row_el = row_el.push(hovered);
            } else {
                row_el = row_el.push(ui_tooltip(
                    ui,
                    hovered,
                    tool_label(tool),
                    TooltipPosition::Top,
                ));
            }
        } else {
            row_el = row_el.push(ui_tooltip(ui, btn, tool_label(tool), TooltipPosition::Top));
        }
    }
    row_el.into()
}

fn render_block_item<'a>(app: &'a KadrjApp, ui: &UiTheme, item: &str) -> Element<'a, Message> {
    match item {
        "zoom_controls" => build_zoom_controls(app, ui),
        "backdrop_or_pdf_modes" => build_backdrop_or_pdf_modes(app, ui),
        "right_actions" => build_right_actions(app, ui),
        "more_menu" => {
            let more_open = app.active_popover == Some(PopoverKind::More);
            let btn = bar_btn(
                ui,
                IconName::MoreHorizontal,
                more_open,
                false,
                false,
                Some(Message::OpenPopover(PopoverKind::More)),
            );
            if more_open {
                btn
            } else {
                ui_tooltip(ui, btn, t!("tip.more_actions"), TooltipPosition::Top)
            }
        }
        _ => toolbar_separator(ui, ui.tokens.scaled(18.0)),
    }
}

fn build_block<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    block: BottomBarBlockId,
) -> Element<'a, Message> {
    if block == BottomBarBlockId::Navigation {
        return build_nav_capsule(app, ui);
    }

    let items = resolved_block_items(&app.config.ui_layout, block);
    let mut inner = Row::new().spacing(4).align_y(Vertical::Center);
    for item in items {
        if item == SEPARATOR_ITEM {
            inner = inner.push(toolbar_separator(ui, ui.tokens.scaled(18.0)));
        } else {
            inner = inner.push(render_block_item(app, ui, &item));
        }
    }
    inner.into()
}

pub fn view_edit_ui_banner<'a>(ui: &UiTheme) -> Element<'a, Message> {
    let accent_soft = ui.palette.accent.to_iced_alpha(0.14);
    let accent = ui.palette.accent.to_iced();

    container(
        row![
            text(t!("bar.edit_banner").into_owned())
                .size(ui.tokens.text.caption)
                .color(ui.palette.text_primary.to_iced()),
            Space::new().width(Length::Fill),
            action_button(
                ui,
                t!("bar.edit_reset"),
                None,
                ButtonTone::Secondary,
                Some(Message::ResetBottomBarLayout),
            ),
            action_button(
                ui,
                t!("bar.edit_done"),
                Some(IconName::Check),
                ButtonTone::Primary,
                Some(Message::ToggleEditUiMode),
            ),
        ]
        .spacing(8)
        .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([6.0, 12.0]))
    .style(move |_| container::Style {
        background: Some(Background::Color(accent_soft)),
        border: Border {
            color: accent,
            width: 1.0,
            ..Border::default()
        },
        ..container::Style::default()
    })
    .into()
}

pub fn view_bottom_bar<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let blocks = &app.config.ui_layout.bottom_bar_blocks;
    let first = build_block(app, ui, blocks[0]);
    let middle = build_block(app, ui, blocks[1]);
    let last = build_block(app, ui, blocks[2]);

    let surface_bg = ui.palette.surface.to_iced();
    let strong_border = ui.palette.border_strong.to_iced();

    let force_docked = app.edit_ui_mode
        || ((app.is_editing_tool_active()
            || app.is_compress_panel_open()
            || app.is_pdf_sign_open())
            && app.config.ui_layout.edit_panel_position == EditPanelPosition::Bottom);
    if app.config.ui_layout.bottom_bar_style == BottomBarStyle::Capsule && !force_docked {
        let capsule_bg = ui.palette.overlay_surface.to_iced();
        let bar_shadow = ui_panel_shadow(
            ui,
            app.config.ui_layout.panel_shadows,
            PanelShadowKind::Capsule,
        );
        let capsule = container(
            row![
                first,
                toolbar_separator(ui, ui.tokens.scaled(18.0)),
                middle,
                toolbar_separator(ui, ui.tokens.scaled(18.0)),
                last,
            ]
            .spacing(6)
            .align_y(Vertical::Center),
        )
        .height(Length::Fixed(ui.tokens.scaled(46.0)))
        .padding(Padding::from([0.0, 12.0]))
        .align_y(Vertical::Center)
        .style(move |_| container::Style {
            background: Some(Background::Color(capsule_bg)),
            border: Border {
                color: strong_border,
                width: 1.0,
                radius: 999.0.into(),
            },
            shadow: bar_shadow,
            ..container::Style::default()
        });

        return container(capsule)
            .width(Length::Fill)
            .padding(Padding::from([0.0, 12.0]))
            .align_x(Horizontal::Center)
            .into();
    }

    let bar_row = row![
        container(first)
            .width(Length::FillPortion(1))
            .align_x(Horizontal::Left)
            .align_y(Vertical::Center),
        container(middle)
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
        container(last)
            .width(Length::FillPortion(1))
            .align_x(Horizontal::Right)
            .align_y(Vertical::Center),
    ]
    .width(Length::Fill)
    .height(Length::Fixed(ui.tokens.scaled(46.0)))
    .padding(Padding::from([0.0, 10.0]))
    .align_y(Vertical::Center);

    let bar_surface = container(bar_row)
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(surface_bg)),
            ..container::Style::default()
        });

    column![hairline_h(ui), bar_surface]
        .width(Length::Fill)
        .into()
}

fn view_fs_play_button<'a>(ui: &UiTheme, playing: bool) -> Element<'a, Message> {
    let accent = ui.palette.accent.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.16);
    let border_col = ui.palette.overlay_border.to_iced();
    let hover_bg = ui.palette.surface_hover.to_iced();
    let play_fg = if playing {
        ui.palette.accent_fg.to_iced()
    } else {
        ui.palette.overlay_text.to_iced()
    };

    button(
        row![
            icon(
                if playing {
                    IconName::Pause
                } else {
                    IconName::Play
                },
                12.0,
                play_fg,
            ),
            text(if playing {
                t!("fs.pause").into_owned()
            } else {
                t!("fs.play").into_owned()
            })
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.semibold)
            .color(play_fg),
        ]
        .spacing(6)
        .align_y(Vertical::Center),
    )
    .padding(Padding::from([5.0, 12.0]))
    .on_press(Message::ToggleSlideshow)
    .style(move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if playing {
                accent_soft
            } else if hovered {
                hover_bg
            } else {
                Color::from_rgba(0.5, 0.5, 0.5, 0.14)
            })),
            text_color: play_fg,
            border: Border {
                color: if playing { accent } else { border_col },
                width: 1.0,
                radius: 999.0.into(),
            },
            ..button::Style::default()
        }
    })
    .into()
}

fn view_fs_progress_overlay<'a>(
    ui: &UiTheme,
    playing: bool,
    elapsed: f32,
    interval_secs: u16,
) -> Element<'a, Message> {
    let accent = ui.palette.accent.to_iced();
    let progress_ratio = if playing {
        (elapsed / f32::from(interval_secs.max(1))).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let filled = (progress_ratio * 1000.0).round() as u16;
    let remaining = 1000u16.saturating_sub(filled);
    let mut track_row = Row::new().width(Length::Fill).height(Length::Fixed(2.5));
    if filled > 0 {
        track_row = track_row.push(
            container(Space::new().width(Length::Fill).height(Length::Fill))
                .width(Length::FillPortion(filled))
                .style(move |_| container::Style {
                    background: Some(Background::Color(accent)),
                    ..container::Style::default()
                }),
        );
    }
    if remaining > 0 {
        track_row = track_row.push(Space::new().width(Length::FillPortion(remaining)));
    }
    container(track_row)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding::from([0.0, 14.0]))
        .align_y(Vertical::Bottom)
        .into()
}

fn fs_nav_btn<'a>(
    ui: &UiTheme,
    icon_name: IconName,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let hover_bg = ui.palette.surface_hover.to_iced();
    let fg = if on_press.is_some() {
        ui.palette.overlay_text.to_iced()
    } else {
        ui.palette.overlay_text_muted.to_iced()
    };
    let side = ui.tokens.scaled(30.0);
    let icon_sz = ui.tokens.scaled(18.0);
    let radius = ui.tokens.radius.sm;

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
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if hovered {
                hover_bg
            } else {
                Color::TRANSPARENT
            })),
            text_color: fg,
            border: Border {
                radius: radius.into(),
                ..Border::default()
            },
            ..button::Style::default()
        }
    })
    .into()
}

fn view_fs_annotate_btn<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let enabled = active_media_class(app) != ActiveMediaClass::Empty;
    let btn = bar_btn(
        ui,
        app.annotate_button_icon(),
        app.is_annotate_active(),
        false,
        false,
        enabled.then_some(Message::RunToolAction(ToolActionId::Annotate)),
    );
    if !enabled {
        return btn;
    }
    let hovered = mouse_area(btn)
        .on_enter(Message::Annotate(AnnotateMessage::HoverButton(
            AnnotatePopoverAnchor::Fullscreen,
            true,
        )))
        .on_exit(Message::Annotate(AnnotateMessage::HoverButton(
            AnnotatePopoverAnchor::Fullscreen,
            false,
        )))
        .into();
    if app.annotate.popover_open() {
        hovered
    } else {
        ui_tooltip(
            ui,
            hovered,
            tool_label(ToolActionId::Annotate),
            TooltipPosition::Top,
        )
    }
}

fn view_fs_controls<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    interval_btn: Element<'a, Message>,
    counter_text: String,
) -> Element<'a, Message> {
    let can_prev = app.can_step_item(-1);
    let can_next = app.can_step_item(1);

    container(
        row![
            ui_tooltip(
                ui,
                fs_nav_btn(
                    ui,
                    IconName::ChevronLeft,
                    can_prev.then_some(Message::TriggerAction(ActionId::PrevItem)),
                ),
                t!("keyact.prev_item"),
                TooltipPosition::Top,
            ),
            view_fs_play_button(ui, app.slideshow_playing),
            ui_tooltip(
                ui,
                fs_nav_btn(
                    ui,
                    IconName::ChevronRight,
                    can_next.then_some(Message::TriggerAction(ActionId::NextItem)),
                ),
                t!("keyact.next_item"),
                TooltipPosition::Top,
            ),
            toolbar_separator(ui, ui.tokens.scaled(18.0)),
            interval_btn,
            text(counter_text)
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.tabular)
                .color(ui.palette.overlay_text_muted.to_iced()),
            toolbar_separator(ui, ui.tokens.scaled(18.0)),
            view_fs_annotate_btn(app, ui),
            ui_tooltip(
                ui,
                bar_btn(
                    ui,
                    IconName::FullscreenExit,
                    false,
                    false,
                    false,
                    Some(Message::ToggleFullscreen),
                ),
                t!("fs.exit"),
                TooltipPosition::Top,
            ),
        ]
        .spacing(4)
        .align_y(Vertical::Center),
    )
    .height(Length::Fixed(ui.tokens.scaled(44.0)))
    .padding(Padding::from([0.0, 12.0]))
    .align_y(Vertical::Center)
    .into()
}

pub fn view_fullscreen_capsule<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let capsule_bg = ui.palette.overlay_surface.to_iced();
    let border_col = ui.palette.overlay_border.to_iced();
    let fs_shadow = ui_panel_shadow(
        ui,
        app.config.ui_layout.panel_shadows,
        PanelShadowKind::Capsule,
    );
    let interval_secs = app.config.viewer.slideshow_interval_secs;

    let interval_open = app.active_popover == Some(PopoverKind::SlideshowInterval);
    let raw_interval_btn = mini_chip_button(
        ui,
        format!("{interval_secs} {}", t!("unit.sec")),
        Some(IconName::ChevronDown),
        interval_open,
        Message::OpenPopover(PopoverKind::SlideshowInterval),
    );
    let interval_btn = if interval_open {
        raw_interval_btn
    } else {
        ui_tooltip(
            ui,
            raw_interval_btn,
            t!("fs.interval"),
            TooltipPosition::Top,
        )
    };
    let counter_text = if app.is_multipage_active() {
        format!(
            "{} {} / {}",
            t!("sidebar.page_n"),
            app.current_page + 1,
            app.total_pages()
        )
    } else {
        let cur = app.catalog.current_index().map_or(1, |idx| idx + 1);
        format!("{cur} / {}", app.catalog.len().max(1))
    };

    let controls = view_fs_controls(app, ui, interval_btn, counter_text);

    let progress = view_fs_progress_overlay(
        ui,
        app.slideshow_playing,
        app.slideshow_elapsed,
        interval_secs,
    );

    let capsule = container(stack![controls, progress]).style(move |_| container::Style {
        background: Some(Background::Color(capsule_bg)),
        border: Border {
            color: border_col,
            width: 1.0,
            radius: 999.0.into(),
        },
        shadow: fs_shadow,
        ..container::Style::default()
    });

    container(capsule)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding {
            top: 0.0,
            right: 0.0,
            bottom: 20.0,
            left: 0.0,
        })
        .align_x(Horizontal::Center)
        .align_y(Vertical::Bottom)
        .into()
}
