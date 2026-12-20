//! Popover menus (`File`, `QAT`, `Zoom`, `More`, `Context`, `Help`, `SlideshowInterval`),
//! compact floating editing bar inside viewport, and the Right Block / Floating Bar matrix modal.

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{
    Column, Row, Space, button, column, container, mouse_area, opaque, row, scrollable, slider,
    text,
};
use iced::{Background, Border, Color, Element, Length, Padding, Shadow, Vector};
use kadrj_platform::{ActionPlacement, BottomBarStyle, FloatingBarOrientation};
use kadrj_ui::{
    ButtonTone, IconName, UiTheme, action_button, divider, icon, icon_button, toggle_switch,
};
use kadrj_viewer::{
    ActionId, QatActionId, ReservedSpace, ToolActionId, ZoomMode, actions_in_placement,
    active_qat_actions, configured_action_placement, ordered_tool_actions,
};
use rust_i18n::t;

use crate::app::{KadrjApp, Message, PopoverKind};
use crate::bottom_bar::tool_icon;

const SLIDESHOW_INTERVALS: &[u16] = &[2, 3, 5, 10, 15, 30];

fn tool_label(tool: ToolActionId) -> String {
    let key = match tool {
        ToolActionId::Properties => "action.props",
        ToolActionId::DeleteToTrash => "action.delete",
        ToolActionId::RotateLeft => "action.rot_left",
        ToolActionId::RotateRight => "action.rot_right",
        ToolActionId::FlipHorizontal => "action.flip_h",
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

fn qat_label(qat: QatActionId) -> String {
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

    let mut content = Row::new().spacing(8).align_y(Vertical::Center);
    if checked {
        content = content.push(icon(IconName::Check, 13.0, accent));
    }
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
    items: Vec<Element<'a, Message>>,
    align_x: Horizontal,
    align_y: Vertical,
    pad: Padding,
) -> Element<'a, Message> {
    let bg = ui.palette.surface_raised.to_iced();
    let border_col = ui.palette.border_strong.to_iced();
    let shadow_col = ui.palette.shadow_color.to_iced_alpha(0.42);

    let panel = container(
        Column::with_children(items)
            .spacing(2)
            .width(Length::Fixed(244.0)),
    )
    .padding(6.0)
    .style(move |_| container::Style {
        background: Some(Background::Color(bg)),
        border: Border {
            color: border_col,
            width: 1.0,
            radius: 9.0.into(),
        },
        shadow: Shadow {
            color: shadow_col,
            offset: Vector::new(0.0, 8.0),
            blur_radius: 24.0,
        },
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

fn view_zoom_popover<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let mode = app.fitter.mode();
    let pct = app
        .fitter
        .zoom_percent(app.viewport_size, ReservedSpace::default());

    let mut items = vec![
        pop_item(
            ui,
            t!("zoom.fit"),
            Some("0"),
            mode == ZoomMode::FitWindow,
            Some(Message::TriggerAction(ActionId::ZoomResetFit)),
        ),
        pop_item(
            ui,
            t!("zoom.fit_width"),
            None,
            mode == ZoomMode::FitWidth,
            Some(Message::TriggerAction(ActionId::ZoomFitWidth)),
        ),
        pop_item(
            ui,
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
            t!("pdf.cover_separate"),
            None,
            app.config.viewer.pdf_cover_separate,
            Some(Message::TogglePdfCoverSeparate),
        ));
    }

    popover_shell(
        ui,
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

fn view_more_popover<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let mut items: Vec<Element<'a, Message>> =
        actions_in_placement(&app.config.ui_layout, ActionPlacement::More)
            .into_iter()
            .map(|tool| {
                pop_item(
                    ui,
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
        style_label,
        None,
        false,
        Some(Message::SetBottomBarStyle(next_style)),
    ));
    items.push(pop_item(
        ui,
        t!("bar.configure_right"),
        None,
        false,
        Some(Message::OpenMatrixModal),
    ));

    popover_shell(
        ui,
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

fn view_file_popover<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let has_file = app.active_path.is_some();
    popover_shell(
        ui,
        vec![
            pop_item(
                ui,
                t!("file.open"),
                Some("Ctrl+O"),
                false,
                Some(Message::OpenFileDialog),
            ),
            pop_item(
                ui,
                t!("file.copy_image"),
                Some("Ctrl+C"),
                false,
                app.active_rgba
                    .is_some()
                    .then_some(Message::TriggerAction(ActionId::CopyImage)),
            ),
            pop_item(
                ui,
                t!("file.copy_path"),
                None,
                false,
                has_file.then_some(Message::CopyFilePath),
            ),
            pop_item(
                ui,
                t!("file.paste_image"),
                Some("Ctrl+V"),
                false,
                Some(Message::TriggerAction(ActionId::PasteImage)),
            ),
            divider(ui),
            pop_item(
                ui,
                t!("file.print"),
                Some("Ctrl+P"),
                false,
                has_file.then_some(Message::RunToolAction(ToolActionId::ContactSheet)),
            ),
            pop_item(
                ui,
                t!("file.open_folder"),
                None,
                false,
                has_file.then_some(Message::OpenContainingFolder),
            ),
            divider(ui),
            pop_item(
                ui,
                t!("file.fullscreen"),
                Some("F11"),
                app.fullscreen,
                Some(Message::ToggleFullscreen),
            ),
        ],
        Horizontal::Left,
        Vertical::Top,
        Padding::from([40.0, 10.0]),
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
        vec![
            pop_item(
                ui,
                t!("file.copy_image"),
                Some("Ctrl+C"),
                false,
                app.active_rgba
                    .is_some()
                    .then_some(Message::TriggerAction(ActionId::CopyImage)),
            ),
            pop_item(
                ui,
                t!("file.copy_path"),
                None,
                false,
                has_file.then_some(Message::CopyFilePath),
            ),
            pop_item(
                ui,
                t!("file.open_folder"),
                None,
                false,
                has_file.then_some(Message::OpenContainingFolder),
            ),
            divider(ui),
            pop_item(
                ui,
                t!("action.props"),
                Some("Ctrl+I"),
                app.config.ui_layout.show_properties_panel,
                Some(Message::ToggleProperties),
            ),
            pop_item(
                ui,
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
                        qat_label(qat),
                        None,
                        active.contains(&qat),
                        Some(Message::ToggleQat(qat)),
                    )
                })
                .collect();
            popover_shell(
                ui,
                items,
                Horizontal::Left,
                Vertical::Top,
                Padding::from([40.0, 44.0]),
            )
        }
        PopoverKind::Zoom => view_zoom_popover(app, ui),
        PopoverKind::More => view_more_popover(app, ui),
        PopoverKind::Context => view_context_popover(app, ui),
        PopoverKind::Help => popover_shell(
            ui,
            vec![
                pop_item(ui, "KadrJ v0.1.0 (AGPL-3.0)", None, false, None),
                pop_item(ui, t!("about.desc"), None, false, None),
            ],
            Horizontal::Left,
            Vertical::Top,
            Padding::from([40.0, 220.0]),
        ),
        PopoverKind::SlideshowInterval => {
            let current = app.config.viewer.slideshow_interval_secs;
            let items = SLIDESHOW_INTERVALS
                .iter()
                .map(|&secs| {
                    pop_item(
                        ui,
                        format!("{secs} s"),
                        None,
                        current == secs,
                        Some(Message::SetSlideshowInterval(secs)),
                    )
                })
                .collect();
            popover_shell(
                ui,
                items,
                Horizontal::Center,
                Vertical::Bottom,
                Padding {
                    top: 0.0,
                    right: 0.0,
                    bottom: 72.0,
                    left: 0.0,
                },
            )
        }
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

pub fn view_floating_toolbar<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Option<Element<'a, Message>> {
    if !app.config.ui_layout.floating_toolbar_enabled || app.fullscreen {
        return None;
    }
    let tools = actions_in_placement(&app.config.ui_layout, ActionPlacement::Floating);
    if tools.is_empty() {
        return None;
    }

    let vertical =
        app.config.ui_layout.floating_toolbar_orientation == FloatingBarOrientation::Vertical;
    let bg = ui.palette.overlay_surface.to_iced();
    let border_col = ui.palette.overlay_border.to_iced();
    let shadow_col = ui.palette.shadow_color.to_iced_alpha(0.38);

    let grip = container(icon(
        IconName::GripVertical,
        ui.tokens.scaled(14.0),
        ui.palette.overlay_text_muted.to_iced(),
    ))
    .width(Length::Fixed(ui.tokens.scaled(22.0)))
    .height(Length::Fixed(ui.tokens.scaled(22.0)))
    .align_x(Horizontal::Center)
    .align_y(Vertical::Center);

    let mut items: Vec<Element<'a, Message>> = vec![grip.into(), float_sep(ui, vertical)];
    for tool in tools {
        let enabled = app.active_path.is_some() || tool == ToolActionId::Properties;
        items.push(float_icon_btn(
            ui,
            tool_icon(tool),
            tool == ToolActionId::DeleteToTrash,
            enabled.then_some(Message::RunToolAction(tool)),
        ));
    }
    items.push(float_sep(ui, vertical));
    items.push(float_icon_btn(
        ui,
        IconName::LayoutOrientation,
        false,
        Some(Message::ToggleFloatingOrientation),
    ));
    items.push(float_icon_btn(
        ui,
        IconName::Settings,
        false,
        Some(Message::OpenMatrixModal),
    ));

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
    let bar = container(bar_content)
        .padding(pad)
        .style(move |_| container::Style {
            background: Some(Background::Color(bg)),
            border: Border {
                color: border_col,
                width: 1.0,
                radius: 10.0.into(),
            },
            shadow: Shadow {
                color: shadow_col,
                offset: Vector::new(0.0, 8.0),
                blur_radius: 24.0,
            },
            ..container::Style::default()
        });

    let align_y = if vertical {
        Vertical::Center
    } else {
        Vertical::Top
    };

    Some(
        container(opaque(bar))
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(Padding::from([14.0, 16.0]))
            .align_x(Horizontal::Right)
            .align_y(align_y)
            .into(),
    )
}

fn placement_chip<'a>(
    ui: &UiTheme,
    label: impl Into<String>,
    selected: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let accent = ui.palette.accent.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.18);
    let border_col = if selected {
        accent
    } else {
        ui.palette.border.to_iced()
    };
    let text_col = if selected {
        ui.palette.accent_fg.to_iced()
    } else {
        ui.palette.text_secondary.to_iced()
    };

    button(
        text(label.into())
            .size(ui.tokens.text.micro)
            .color(text_col),
    )
    .padding(Padding::from([3.0, 8.0]))
    .on_press(on_press)
    .style(move |_, _| button::Style {
        background: Some(Background::Color(if selected {
            accent_soft
        } else {
            Color::TRANSPARENT
        })),
        text_color: text_col,
        border: Border {
            color: border_col,
            width: 1.0,
            radius: 5.0.into(),
        },
        ..button::Style::default()
    })
    .into()
}

fn order_btn<'a>(
    ui: &UiTheme,
    glyph: &'static str,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let hover_bg = ui.palette.surface_hover.to_iced();
    let fg = if on_press.is_some() {
        ui.palette.text_secondary.to_iced()
    } else {
        ui.palette.text_muted.to_iced()
    };
    button(text(glyph).size(ui.tokens.text.micro).color(fg))
        .padding(Padding::from([2.0, 5.0]))
        .on_press_maybe(on_press)
        .style(move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: Some(Background::Color(if hovered {
                    hover_bg
                } else {
                    Color::TRANSPARENT
                })),
                border: Border {
                    radius: 4.0.into(),
                    ..Border::default()
                },
                ..button::Style::default()
            }
        })
        .into()
}

fn view_matrix_floating_controls<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let orient_label =
        if app.config.ui_layout.floating_toolbar_orientation == FloatingBarOrientation::Vertical {
            "↕"
        } else {
            "↔"
        };

    column![
        row![
            text(t!("matrix.floating_toggle").into_owned())
                .size(ui.tokens.text.body)
                .color(ui.palette.text_primary.to_iced()),
            Space::new().width(Length::Fill),
            toggle_switch(
                ui,
                app.config.ui_layout.floating_toolbar_enabled,
                Some(Message::ToggleFloatingToolbar),
            ),
            action_button(
                ui,
                orient_label,
                None,
                ButtonTone::Secondary,
                Some(Message::ToggleFloatingOrientation),
            ),
        ]
        .spacing(8)
        .align_y(Vertical::Center),
        text(t!("matrix.floating_note").into_owned())
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_muted.to_iced()),
        divider(ui),
    ]
    .spacing(8)
    .into()
}

fn view_matrix_tool_row<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    tool: ToolActionId,
    idx: usize,
    total: usize,
) -> Element<'a, Message> {
    let current = configured_action_placement(&app.config.ui_layout, tool);
    let choices = row![
        placement_chip(
            ui,
            t!("matrix.col_right"),
            current == ActionPlacement::Right,
            Message::SetActionPlacement(tool, ActionPlacement::Right),
        ),
        placement_chip(
            ui,
            t!("matrix.col_more"),
            current == ActionPlacement::More,
            Message::SetActionPlacement(tool, ActionPlacement::More),
        ),
        placement_chip(
            ui,
            t!("matrix.col_floating"),
            current == ActionPlacement::Floating,
            Message::SetActionPlacement(tool, ActionPlacement::Floating),
        ),
        placement_chip(
            ui,
            t!("matrix.col_hidden"),
            current == ActionPlacement::Hidden,
            Message::SetActionPlacement(tool, ActionPlacement::Hidden),
        ),
    ]
    .spacing(4);

    row![
        order_btn(
            ui,
            "↑",
            (idx > 0).then_some(Message::MoveToolActionOrder(tool, -1)),
        ),
        order_btn(
            ui,
            "↓",
            (idx + 1 < total).then_some(Message::MoveToolActionOrder(tool, 1)),
        ),
        text(tool_label(tool))
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_primary.to_iced())
            .width(Length::Fill),
        choices,
    ]
    .spacing(6)
    .align_y(Vertical::Center)
    .into()
}

pub fn view_matrix_modal<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let ordered = ordered_tool_actions(&app.config.ui_layout);
    let total = ordered.len();

    let mut rows = Column::new()
        .spacing(8)
        .push(view_matrix_floating_controls(app, ui));
    for (idx, tool) in ordered.into_iter().enumerate() {
        rows = rows.push(view_matrix_tool_row(app, ui, tool, idx, total));
    }

    let header = row![
        text(t!("matrix.title").into_owned())
            .size(ui.tokens.text.section)
            .font(ui.tokens.fonts.semibold)
            .color(ui.palette.text_primary.to_iced()),
        Space::new().width(Length::Fill),
        icon_button(
            ui,
            IconName::Close,
            ButtonTone::Ghost,
            Some(Message::CloseMatrixModal),
        ),
    ]
    .align_y(Vertical::Center);

    let footer = row![
        action_button(
            ui,
            t!("bar.edit_reset"),
            None,
            ButtonTone::Secondary,
            Some(Message::ResetActionMatrix),
        ),
        Space::new().width(Length::Fill),
        action_button(
            ui,
            t!("bar.edit_done"),
            Some(IconName::Check),
            ButtonTone::Primary,
            Some(Message::CloseMatrixModal),
        ),
    ]
    .spacing(8)
    .align_y(Vertical::Center);

    let bg = ui.palette.surface.to_iced();
    let border_col = ui.palette.border_strong.to_iced();
    let radius = ui.tokens.radius.lg;
    let shadow_col = ui
        .palette
        .shadow_color
        .to_iced_alpha(ui.palette.dialog_shadow_alpha);
    let scrim = ui
        .palette
        .shadow_color
        .to_iced_alpha(ui.palette.scrim_alpha);

    let dialog_box = container(
        column![
            header,
            divider(ui),
            scrollable(rows).height(Length::Fixed(360.0)),
            divider(ui),
            footer,
        ]
        .spacing(12)
        .width(Length::Fill),
    )
    .max_width(ui.tokens.scaled(680.0))
    .width(Length::Fill)
    .padding(18.0)
    .style(move |_| container::Style {
        background: Some(Background::Color(bg)),
        border: Border {
            color: border_col,
            width: 1.0,
            radius: radius.into(),
        },
        shadow: Shadow {
            color: shadow_col,
            offset: Vector::new(0.0, 12.0),
            blur_radius: 28.0,
        },
        ..container::Style::default()
    });

    opaque(
        container(dialog_box)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center)
            .padding(20.0)
            .style(move |_| container::Style {
                background: Some(Background::Color(scrim)),
                ..container::Style::default()
            }),
    )
}
