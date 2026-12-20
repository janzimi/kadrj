//! Docked/capsule bottom bar (3 blocks with elevated center navigation capsule)
//! and fullscreen floating slideshow capsule with auto-hide and progress bar.

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Row, Space, button, column, container, row, stack, text, tooltip};
use iced::{Background, Border, Color, Element, Length, Padding, Shadow, Vector};
use kadrj_platform::{
    ActionPlacement, BackdropMode, BottomBarBlockId, BottomBarStyle, PdfViewMode,
};
use kadrj_ui::{ButtonTone, IconName, UiTheme, action_button, hairline_h, icon, toolbar_separator};
use kadrj_viewer::{
    ActionId, SEPARATOR_ITEM, ToolActionId, actions_in_placement,
    resolved_block_items,
};
use rust_i18n::t;

use crate::app::{KadrjApp, Message, PopoverKind};
use crate::viewer_canvas::backdrop_colors;

#[must_use]
pub const fn tool_icon(tool: ToolActionId) -> IconName {
    match tool {
        ToolActionId::Properties => IconName::Info,
        ToolActionId::DeleteToTrash => IconName::Trash,
        ToolActionId::RotateLeft => IconName::RotateCcw,
        ToolActionId::RotateRight => IconName::RotateCw,
        ToolActionId::FlipHorizontal => IconName::FlipHorizontal,
        ToolActionId::CropAndHorizon => IconName::Crop,
        ToolActionId::CompressResize => IconName::Sliders,
        ToolActionId::BatchMode => IconName::FolderOpen,
        ToolActionId::ContactSheet => IconName::Printer,
        ToolActionId::PdfTextOcr => IconName::FilePdf,
        ToolActionId::PdfStampSign => IconName::Check,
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
    let accent = ui.palette.accent.to_iced();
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
        accent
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
    active: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let accent = ui.palette.accent.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.18);
    let hover_bg = ui.palette.surface_hover.to_iced();
    let normal_fg = ui.palette.text_primary.to_iced();
    let border_col = if active {
        accent
    } else {
        ui.palette.border.to_iced()
    };

    button(
        text(label.into())
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.tabular)
            .color(if active { accent } else { normal_fg }),
    )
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
            text_color: if active { accent } else { normal_fg },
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

    let tip_bg = ui.palette.overlay_surface.to_iced();
    let tip_border = ui.palette.overlay_border.to_iced();
    let tip_text = ui.palette.overlay_text.to_iced();
    tooltip(
        btn,
        container(
            text(backdrop_label(app.config.viewer.backdrop))
                .size(ui.tokens.text.micro)
                .color(tip_text),
        )
        .padding(Padding::from([4.0, 8.0]))
        .style(move |_| container::Style {
            background: Some(Background::Color(tip_bg)),
            border: Border {
                color: tip_border,
                width: 1.0,
                radius: 6.0.into(),
            },
            ..container::Style::default()
        }),
        tooltip::Position::Top,
    )
    .gap(6.0)
    .into()
}

fn build_zoom_controls<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let pct = app
        .fitter
        .zoom_percent(app.viewport_size, app.active_reserved_space());
    let has_content = app.active_handle.is_some() || app.pdf_info.is_some();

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

    row![
        bar_btn(
            ui,
            IconName::Minus,
            false,
            false,
            false,
            has_content.then_some(Message::TriggerAction(ActionId::ZoomOut)),
        ),
        zoom_pill,
        bar_btn(
            ui,
            IconName::Plus,
            false,
            false,
            false,
            has_content.then_some(Message::TriggerAction(ActionId::ZoomIn)),
        ),
    ]
    .spacing(2)
    .align_y(Vertical::Center)
    .into()
}

fn build_backdrop_or_pdf_modes<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    if app.is_pdf_active() {
        let mode = app.config.viewer.pdf_view_mode;
        let grp_bg = ui.palette.surface_sunken.to_iced();
        let grp_border = ui.palette.border.to_iced();
        let grp = row![
            bar_btn(
                ui,
                IconName::PdfSingle,
                mode == PdfViewMode::Single,
                false,
                true,
                Some(Message::SetPdfViewMode(PdfViewMode::Single)),
            ),
            bar_btn(
                ui,
                IconName::PdfContinuous,
                mode == PdfViewMode::Continuous,
                false,
                true,
                Some(Message::SetPdfViewMode(PdfViewMode::Continuous)),
            ),
            bar_btn(
                ui,
                IconName::PdfSpread,
                mode == PdfViewMode::Spread,
                false,
                true,
                Some(Message::SetPdfViewMode(PdfViewMode::Spread)),
            ),
            bar_btn(
                ui,
                IconName::PdfSpreadContinuous,
                mode == PdfViewMode::ContinuousSpread,
                false,
                true,
                Some(Message::SetPdfViewMode(PdfViewMode::ContinuousSpread)),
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
    let accent = ui.palette.accent.to_iced();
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
                    accent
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
    let can_nav = app.catalog.len() > 1 || app.total_pages() > 1;
    let can_prev = if app.is_multipage_active() {
        app.current_page > 0 || app.catalog.len() > 1
    } else {
        can_nav
    };
    let can_next = if app.is_multipage_active() {
        app.current_page + 1 < app.total_pages() || app.catalog.len() > 1
    } else {
        can_nav
    };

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
    let shadow_col = ui.palette.shadow_color.to_iced_alpha(0.24);

    let inner = row![
        nav_pill_segment(
            ui,
            IconName::ChevronLeft,
            46.0,
            false,
            can_prev.then_some(Message::TriggerAction(ActionId::PrevItem)),
        ),
        v_sep(),
        container(nav_pill_segment(
            ui,
            IconName::Fullscreen,
            50.0,
            true,
            Some(Message::ToggleFullscreen),
        ))
        .padding(Padding::from([0.0, 2.0])),
        v_sep(),
        nav_pill_segment(
            ui,
            IconName::ChevronRight,
            46.0,
            false,
            can_next.then_some(Message::TriggerAction(ActionId::NextItem)),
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
            shadow: Shadow {
                color: shadow_col,
                offset: Vector::new(0.0, 2.0),
                blur_radius: 10.0,
            },
            ..container::Style::default()
        })
        .into()
}

fn build_right_actions<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let mut row_el = Row::new().spacing(2).align_y(Vertical::Center);
    let tools = actions_in_placement(&app.config.ui_layout, ActionPlacement::Right);
    for tool in tools {
        let active = tool == ToolActionId::Properties && app.config.ui_layout.show_properties_panel;
        let danger = tool == ToolActionId::DeleteToTrash;
        let enabled = app.active_path.is_some() || tool == ToolActionId::Properties;
        row_el = row_el.push(bar_btn(
            ui,
            tool_icon(tool),
            active,
            danger,
            false,
            enabled.then_some(Message::RunToolAction(tool)),
        ));
    }
    row_el.into()
}

fn render_block_item<'a>(app: &'a KadrjApp, ui: &UiTheme, item: &str) -> Element<'a, Message> {
    match item {
        "zoom_controls" => build_zoom_controls(app, ui),
        "backdrop_or_pdf_modes" => build_backdrop_or_pdf_modes(app, ui),
        "right_actions" => build_right_actions(app, ui),
        "more_menu" => bar_btn(
            ui,
            IconName::MoreHorizontal,
            app.active_popover == Some(PopoverKind::More),
            false,
            false,
            Some(Message::OpenPopover(PopoverKind::More)),
        ),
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

    if app.config.ui_layout.bottom_bar_style == BottomBarStyle::Capsule && !app.edit_ui_mode {
        let capsule_bg = ui.palette.overlay_surface.to_iced();
        let shadow_col = ui.palette.shadow_color.to_iced_alpha(0.38);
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
            shadow: Shadow {
                color: shadow_col,
                offset: Vector::new(0.0, 8.0),
                blur_radius: 24.0,
            },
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

pub fn view_fullscreen_capsule<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let capsule_bg = ui.palette.overlay_surface.to_iced();
    let border_col = ui.palette.overlay_border.to_iced();
    let shadow_col = ui.palette.shadow_color.to_iced_alpha(0.45);
    let can_nav = app.catalog.len() > 1 || app.total_pages() > 1;
    let interval_secs = app.config.viewer.slideshow_interval_secs;

    let interval_btn = mini_chip_button(
        ui,
        format!("{interval_secs}s ▾"),
        app.active_popover == Some(PopoverKind::SlideshowInterval),
        Message::OpenPopover(PopoverKind::SlideshowInterval),
    );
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

    let controls = container(
        row![
            bar_btn(
                ui,
                IconName::ChevronLeft,
                false,
                false,
                false,
                can_nav.then_some(Message::TriggerAction(ActionId::PrevItem)),
            ),
            view_fs_play_button(ui, app.slideshow_playing),
            bar_btn(
                ui,
                IconName::ChevronRight,
                false,
                false,
                false,
                can_nav.then_some(Message::TriggerAction(ActionId::NextItem)),
            ),
            toolbar_separator(ui, ui.tokens.scaled(18.0)),
            interval_btn,
            text(counter_text)
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.mono)
                .color(ui.palette.overlay_text_muted.to_iced()),
            toolbar_separator(ui, ui.tokens.scaled(18.0)),
            bar_btn(
                ui,
                IconName::FullscreenExit,
                false,
                false,
                false,
                Some(Message::ToggleFullscreen),
            ),
        ]
        .spacing(4)
        .align_y(Vertical::Center),
    )
    .height(Length::Fixed(ui.tokens.scaled(44.0)))
    .padding(Padding::from([0.0, 12.0]))
    .align_y(Vertical::Center);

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
        shadow: Shadow {
            color: shadow_col,
            offset: Vector::new(0.0, 8.0),
            blur_radius: 24.0,
        },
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
