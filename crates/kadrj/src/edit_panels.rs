//! Adaptive unified editing panel for crop & horizon (`Right` sidebar, `Bottom`/`Top` bars)
//! with inline horizon straightening, line-tool toggle, undo/redo, and direct Save.

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Column, Row, Space, button, column, container, opaque, row, scrollable, text};
use iced::{Background, Border, Color, Element, Length, Padding, Shadow};
use kadrj_platform::EditPanelPosition;
use kadrj_ui::{
    ButtonTone, DropdownOption, IconName, SegmentedOption, TooltipPosition, UiTheme, action_button,
    dropdown, hairline_h, hairline_v, icon, icon_button, segmented_control, text_field,
    toggle_switch, toolbar_separator, ui_slider, ui_tooltip,
};
use kadrj_viewer::{ActionId, CropPreset, CropUnits};
use rust_i18n::t;

use crate::app::{KadrjApp, Message};
use crate::edit_flow::CropHorizonTool;
use crate::overlays::{PanelShadowKind, ui_panel_shadow};

const EDIT_SIDEBAR_WIDTH: f32 = 274.0;
const EDIT_BAR_INFO_WIDTH: f32 = 210.0;
const EDIT_BAR_STACK_WIDTH: f32 = 1060.0;
const EDIT_BAR_NARROW_WIDTH: f32 = 900.0;

fn crop_preset_label(preset: CropPreset) -> String {
    match preset {
        CropPreset::Free => t!("edit.crop_free").into_owned(),
        CropPreset::Original => t!("edit.crop_original").into_owned(),
        CropPreset::Ratio1x1 => t!("edit.crop_1x1").into_owned(),
        CropPreset::Ratio4x5 => "4:5".to_string(),
        CropPreset::Ratio4x3 => t!("edit.crop_4x3").into_owned(),
        CropPreset::Ratio3x4 => "3:4".to_string(),
        CropPreset::Ratio3x2 => t!("edit.crop_3x2").into_owned(),
        CropPreset::Ratio2x3 => "2:3".to_string(),
        CropPreset::Ratio16x9 => t!("edit.crop_16x9").into_owned(),
        CropPreset::Ratio9x16 => "9:16".to_string(),
        CropPreset::A4Portrait => t!("edit.crop_a4_portrait").into_owned(),
        CropPreset::A4Landscape => t!("edit.crop_a4_landscape").into_owned(),
    }
}

fn section_label<'a>(ui: &UiTheme, label: impl Into<String>) -> Element<'a, Message> {
    text(label.into())
        .size(ui.tokens.text.micro)
        .font(ui.tokens.fonts.semibold)
        .color(ui.palette.text_muted.to_iced())
        .into()
}

fn labeled_toggle_row<'a>(
    ui: &UiTheme,
    label: impl Into<String>,
    checked: bool,
    msg: Message,
) -> Element<'a, Message> {
    row![
        text(label.into())
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_primary.to_iced()),
        Space::new().width(Length::Fill),
        toggle_switch(ui, checked, Some(msg)),
    ]
    .align_y(Vertical::Center)
    .into()
}

fn dims_metric_row<'a>(
    ui: &UiTheme,
    label: impl Into<String>,
    dims: (u32, u32),
    highlight: bool,
    primary: bool,
) -> Element<'a, Message> {
    let val_color = if highlight {
        ui.palette.accent_fg.to_iced()
    } else if primary {
        ui.palette.text_primary.to_iced()
    } else {
        ui.palette.text_muted.to_iced()
    };
    row![
        section_label(ui, label),
        Space::new().width(Length::Fill),
        text(format!("{} × {} px", dims.0, dims.1))
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.tabular)
            .color(val_color),
    ]
    .align_y(Vertical::Center)
    .into()
}

fn preset_chip<'a>(
    ui: &UiTheme,
    label: impl Into<String>,
    active: bool,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let enabled = on_press.is_some();
    let accent_border = ui.palette.accent_border.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.16);
    let hover_bg = ui.palette.surface_hover.to_iced();
    let disabled_bg = ui.palette.surface_sunken.to_iced();
    let border_idle = if enabled {
        ui.palette.border.to_iced()
    } else {
        ui.palette.border.to_iced_alpha(0.45)
    };
    let fg = if !enabled {
        ui.palette.text_muted.to_iced_alpha(0.55)
    } else if active {
        ui.palette.accent_fg.to_iced()
    } else {
        ui.palette.text_primary.to_iced()
    };
    let radius = ui.tokens.radius.sm;

    button(
        container(
            text(label.into())
                .size(ui.tokens.text.caption)
                .font(if active {
                    ui.tokens.fonts.semibold
                } else {
                    ui.tokens.fonts.regular
                })
                .color(fg),
        )
        .width(Length::Fill)
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([5.0, 6.0]))
    .on_press_maybe(on_press)
    .style(move |_, status| {
        let hovered =
            enabled && matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if !enabled {
                disabled_bg
            } else if active {
                accent_soft
            } else if hovered {
                hover_bg
            } else {
                Color::TRANSPARENT
            })),
            text_color: fg,
            border: Border {
                color: if active && enabled {
                    accent_border
                } else {
                    border_idle
                },
                width: 1.0,
                radius: radius.into(),
            },
            ..button::Style::default()
        }
    })
    .into()
}

fn edit_bar_shell<'a>(
    ui: &UiTheme,
    at_top: bool,
    content: Element<'a, Message>,
) -> Element<'a, Message> {
    let surface_bg = ui.palette.surface.to_iced();
    let body = container(content)
        .width(Length::Fill)
        .padding(Padding::from([7.0, 12.0]))
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .style(move |_| container::Style {
            background: Some(Background::Color(surface_bg)),
            ..container::Style::default()
        });
    if at_top {
        column![body, hairline_h(ui)].width(Length::Fill).into()
    } else {
        column![hairline_h(ui), body].width(Length::Fill).into()
    }
}

fn section_card<'a>(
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

fn bar_group_card<'a>(ui: &UiTheme, content: Element<'a, Message>) -> Element<'a, Message> {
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

fn header_icon_btn<'a>(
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

fn apply_header_btn<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    can_apply: bool,
    tip_pos: TooltipPosition,
) -> Element<'a, Message> {
    let bright = can_apply && app.is_apply_blink_bright();
    let accent = ui.palette.accent.to_iced();
    let accent_hover = ui.palette.accent_hover.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.18);
    let accent_border = ui.palette.accent_border.to_iced();
    let accent_text = ui.palette.accent_text.to_iced();
    let accent_fg = ui.palette.accent_fg.to_iced();
    let muted = ui.palette.text_muted.to_iced_alpha(0.45);
    let radius = ui.tokens.radius.sm;
    let side = ui.tokens.scaled(24.0);
    let icon_sz = ui.tokens.scaled(14.0);

    let icon_col = if !can_apply {
        muted
    } else if bright {
        accent_text
    } else {
        accent_fg
    };
    let bg_idle = if !can_apply {
        Color::TRANSPARENT
    } else if bright {
        accent
    } else {
        accent_soft
    };

    let btn = button(
        container(icon(IconName::Check, icon_sz, icon_col))
            .width(Length::Fixed(side))
            .height(Length::Fixed(side))
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
    )
    .padding(0)
    .on_press_maybe(can_apply.then_some(Message::EditApplyTool))
    .style(move |_, status| {
        let hovered =
            can_apply && matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if hovered {
                accent_hover
            } else {
                bg_idle
            })),
            text_color: if hovered { accent_text } else { icon_col },
            border: Border {
                color: if can_apply {
                    accent_border
                } else {
                    Color::TRANSPARENT
                },
                width: if can_apply { 1.0 } else { 0.0 },
                radius: radius.into(),
            },
            ..button::Style::default()
        }
    });
    ui_tooltip(ui, btn, t!("edit.apply_tip"), tip_pos)
}

fn save_footer_btn<'a>(
    ui: &UiTheme,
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
                icon(IconName::Save, ui.tokens.scaled(14.0), fg),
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

fn horizon_line_toggle_btn<'a>(
    ui: &UiTheme,
    active: bool,
    full_width: bool,
    tip_pos: TooltipPosition,
) -> Element<'a, Message> {
    let accent_border = ui.palette.accent_border.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.18);
    let hover_bg = ui.palette.surface_hover.to_iced();
    let border_idle = ui.palette.border.to_iced();
    let fg = if active {
        ui.palette.accent_fg.to_iced()
    } else {
        ui.palette.text_primary.to_iced()
    };
    let radius = ui.tokens.radius.sm;
    let label_row = row![
        icon(IconName::Horizon, ui.tokens.scaled(14.0), fg),
        text(t!("edit.horizon_line_btn").into_owned())
            .size(ui.tokens.text.caption)
            .font(if active {
                ui.tokens.fonts.semibold
            } else {
                ui.tokens.fonts.regular
            })
            .color(fg),
    ]
    .spacing(5)
    .align_y(Vertical::Center);

    let inner: Element<'a, Message> = if full_width {
        container(label_row)
            .width(Length::Fill)
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center)
            .into()
    } else {
        label_row.into()
    };
    let btn = button(inner)
        .width(if full_width {
            Length::Fill
        } else {
            Length::Shrink
        })
        .padding(Padding::from([5.0, 8.0]))
        .on_press(Message::EditToggleHorizonLineMode)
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
        });
    ui_tooltip(ui, btn, t!("edit.horizon_line_btn_tip"), tip_pos)
}

fn view_horizon_preview_note<'a>(ui: &UiTheme) -> Element<'a, Message> {
    let bg = ui.palette.surface_sunken.to_iced();
    let border_col = ui.palette.border.to_iced();
    let radius = ui.tokens.radius.sm;
    container(
        row![
            icon(
                IconName::Info,
                ui.tokens.scaled(14.0),
                ui.palette.text_secondary.to_iced()
            ),
            text(t!("edit.horizon_preview_note").into_owned())
                .size(ui.tokens.text.micro)
                .color(ui.palette.text_secondary.to_iced()),
        ]
        .spacing(6)
        .align_y(Vertical::Top),
    )
    .width(Length::Fill)
    .padding(Padding::from([6.0, 8.0]))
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

fn view_sidebar_crop_section<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    tool: &CropHorizonTool,
) -> Element<'a, Message> {
    let active_preset = tool.crop.preset();
    let active_units = tool.crop.units();
    let unit_opts = [
        SegmentedOption::new(CropUnits::Pixels, t!("edit.unit_px")),
        SegmentedOption::new(CropUnits::Millimeters, t!("edit.unit_mm")),
    ];
    let mut presets_grid = Column::new().spacing(6);
    for pair in CropPreset::ALL.chunks(2) {
        let mut line = Row::new().spacing(6);
        for &preset in pair {
            line = line.push(preset_chip(
                ui,
                crop_preset_label(preset),
                preset == active_preset,
                Some(Message::EditSetCropPreset(preset)),
            ));
        }
        presets_grid = presets_grid.push(line);
    }

    let body = column![
        row![
            text_field(
                ui,
                "W",
                &app.edit.width_text,
                Length::FillPortion(1),
                ui.tokens.fonts.tabular,
                Message::EditCropWidthChanged,
            ),
            text("×")
                .size(ui.tokens.text.body)
                .color(ui.palette.text_muted.to_iced()),
            text_field(
                ui,
                "H",
                &app.edit.height_text,
                Length::FillPortion(1),
                ui.tokens.fonts.tabular,
                Message::EditCropHeightChanged,
            ),
        ]
        .spacing(6)
        .align_y(Vertical::Center),
        section_label(ui, t!("edit.preset")),
        presets_grid,
    ]
    .spacing(8)
    .into();

    section_card(
        ui,
        IconName::Crop,
        t!("edit.tab_crop"),
        Some(segmented_control(
            ui,
            &unit_opts,
            &active_units,
            Message::EditSetCropUnits,
        )),
        body,
    )
}

fn view_sidebar_horizon_section<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    tool: &CropHorizonTool,
) -> Element<'a, Message> {
    let deg = tool.horizon.degrees();
    let angle_col = if tool.horizon.is_identity() {
        ui.palette.text_muted.to_iced()
    } else {
        ui.palette.accent_fg.to_iced()
    };
    let angle_badge: Element<'a, Message> = text(format!("{deg:+.1}°"))
        .size(ui.tokens.text.caption)
        .font(ui.tokens.fonts.tabular)
        .color(angle_col)
        .into();

    let mut col = column![
        row![
            icon_button(
                ui,
                IconName::Minus,
                ButtonTone::Secondary,
                (deg > -45.0).then_some(Message::EditStepHorizon(-1)),
            ),
            container(ui_slider(
                ui,
                -45.0f32..=45.0f32,
                deg,
                0.1f32,
                Message::EditSetHorizonDegrees,
            ))
            .width(Length::Fill),
            icon_button(
                ui,
                IconName::Plus,
                ButtonTone::Secondary,
                (deg < 45.0).then_some(Message::EditStepHorizon(1)),
            ),
        ]
        .spacing(6)
        .align_y(Vertical::Center),
        horizon_line_toggle_btn(ui, tool.line_mode, true, TooltipPosition::Top),
        labeled_toggle_row(
            ui,
            t!("edit.horizon_autocrop"),
            tool.horizon.auto_crop(),
            Message::EditToggleHorizonAutoCrop,
        ),
    ]
    .spacing(8);

    if tool.line_mode {
        let hint_bg = ui.palette.surface_sunken.to_iced();
        let hint_border = ui.palette.accent_border.to_iced();
        let hint_radius = ui.tokens.radius.sm;
        col = col.push(
            container(
                text(t!("edit.horizon_line_hint").into_owned())
                    .size(ui.tokens.text.micro)
                    .color(ui.palette.text_secondary.to_iced()),
            )
            .width(Length::Fill)
            .padding(Padding::from([6.0, 8.0]))
            .style(move |_| container::Style {
                background: Some(Background::Color(hint_bg)),
                border: Border {
                    color: hint_border,
                    width: 1.0,
                    radius: hint_radius.into(),
                },
                ..container::Style::default()
            }),
        );
    }
    if app.is_horizon_preview_downscaled() {
        col = col.push(view_horizon_preview_note(ui));
    }
    section_card(
        ui,
        IconName::Horizon,
        t!("edit.tab_horizon"),
        Some(angle_badge),
        col.into(),
    )
}

fn view_edit_summary_card<'a>(ui: &UiTheme, tool: &CropHorizonTool) -> Element<'a, Message> {
    let bg = ui.palette.surface_sunken.to_iced();
    let border_col = ui.palette.border.to_iced();
    let radius = ui.tokens.radius.sm;
    let rect = tool.crop.rect();
    let out_dims = (rect.width, rect.height);
    let dims_changed = out_dims != tool.orig_size;
    let mut rows = Column::new()
        .spacing(5)
        .push(dims_metric_row(
            ui,
            t!("edit.crop_original"),
            tool.orig_size,
            false,
            false,
        ))
        .push(dims_metric_row(
            ui,
            t!("edit.output_size"),
            out_dims,
            dims_changed,
            true,
        ));
    if !tool.horizon.is_identity() {
        rows = rows.push(
            row![
                section_label(ui, t!("edit.angle")),
                Space::new().width(Length::Fill),
                text(format!("{:+.1}°", tool.horizon.degrees()))
                    .size(ui.tokens.text.caption)
                    .font(ui.tokens.fonts.tabular)
                    .color(ui.palette.accent_fg.to_iced()),
            ]
            .align_y(Vertical::Center),
        );
    }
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

fn view_crop_horizon_sidebar_footer<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    tool: &CropHorizonTool,
) -> Element<'a, Message> {
    let has_pending = !tool.crop.is_full_frame() || !tool.horizon.is_identity();
    let busy = app.is_saving();
    let can_reset = (has_pending
        || tool.line_mode
        || !tool.horizon.auto_crop()
        || tool.crop.preset() != CropPreset::Free)
        && !busy;
    let can_save = (has_pending || app.has_unsaved_edits() || app.active_path.is_none()) && !busy;

    let footer_row = row![
        ui_tooltip(
            ui,
            icon_button(
                ui,
                IconName::Refresh,
                ButtonTone::Ghost,
                can_reset.then_some(Message::EditResetTool),
            ),
            t!("edit.reset"),
            TooltipPosition::Top,
        ),
        save_footer_btn(
            ui,
            t!("file.save"),
            can_save.then_some(Message::TriggerAction(ActionId::Save)),
        ),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    container(footer_row)
        .width(Length::Fill)
        .padding(Padding::from([8.0, 10.0]))
        .into()
}

fn view_crop_horizon_sidebar<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    tool: &CropHorizonTool,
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
    let can_apply = (!tool.crop.is_full_frame() || !tool.horizon.is_identity()) && !app.is_saving();

    let header = container(
        row![
            icon(
                IconName::Crop,
                ui.tokens.scaled(15.0),
                ui.palette.text_secondary.to_iced()
            ),
            text(t!("action.crop").into_owned())
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.semibold)
                .color(ui.palette.text_primary.to_iced()),
            Space::new().width(Length::Fill),
            apply_header_btn(app, ui, can_apply, TooltipPosition::Bottom),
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
                header_icon_btn(ui, IconName::Close, Some(Message::EditCancelTool)),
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
    .align_y(Vertical::Center);

    let body = column![
        view_sidebar_crop_section(app, ui, tool),
        view_sidebar_horizon_section(app, ui, tool),
    ]
    .spacing(10);
    let summary_dock = container(view_edit_summary_card(ui, tool))
        .width(Length::Fill)
        .padding(Padding::from([8.0, 10.0]));
    let footer = view_crop_horizon_sidebar_footer(app, ui, tool);

    container(
        column![
            header,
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
    .width(Length::Fixed(ui.tokens.scaled(EDIT_SIDEBAR_WIDTH)))
    .height(Length::Fill)
    .style(move |_| container::Style {
        background: Some(Background::Color(panel_bg)),
        shadow: drawer_shadow,
        ..container::Style::default()
    })
    .into()
}

fn view_bar_horizon_group<'a>(
    ui: &UiTheme,
    tool: &CropHorizonTool,
    tip_pos: TooltipPosition,
) -> Element<'a, Message> {
    let deg = tool.horizon.degrees();
    row![
        icon_button(
            ui,
            IconName::Minus,
            ButtonTone::Secondary,
            (deg > -45.0).then_some(Message::EditStepHorizon(-1)),
        ),
        container(ui_slider(
            ui,
            -45.0f32..=45.0f32,
            deg,
            0.1f32,
            Message::EditSetHorizonDegrees,
        ))
        .width(Length::Fixed(ui.tokens.scaled(124.0))),
        icon_button(
            ui,
            IconName::Plus,
            ButtonTone::Secondary,
            (deg < 45.0).then_some(Message::EditStepHorizon(1)),
        ),
        text(format!("{deg:+.1}°"))
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.tabular)
            .color(ui.palette.text_primary.to_iced())
            .width(Length::Fixed(ui.tokens.scaled(44.0)))
            .align_x(Horizontal::Right),
        horizon_line_toggle_btn(ui, tool.line_mode, false, tip_pos),
        text(t!("edit.horizon_autocrop").into_owned())
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_secondary.to_iced()),
        toggle_switch(
            ui,
            tool.horizon.auto_crop(),
            Some(Message::EditToggleHorizonAutoCrop),
        ),
    ]
    .spacing(6)
    .align_y(Vertical::Center)
    .into()
}

fn view_bar_crop_group<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    tool: &CropHorizonTool,
) -> Element<'a, Message> {
    let preset_opts: Vec<DropdownOption<CropPreset>> = CropPreset::ALL
        .iter()
        .map(|&preset| DropdownOption::new(preset, crop_preset_label(preset)))
        .collect();
    let unit_opts = [
        SegmentedOption::new(CropUnits::Pixels, t!("edit.unit_px")),
        SegmentedOption::new(CropUnits::Millimeters, t!("edit.unit_mm")),
    ];
    let field_w = Length::Fixed(ui.tokens.scaled(62.0));
    let active_preset = tool.crop.preset();
    let active_units = tool.crop.units();

    row![
        text_field(
            ui,
            "W",
            &app.edit.width_text,
            field_w,
            ui.tokens.fonts.tabular,
            Message::EditCropWidthChanged,
        ),
        text("×")
            .size(ui.tokens.text.body)
            .color(ui.palette.text_muted.to_iced()),
        text_field(
            ui,
            "H",
            &app.edit.height_text,
            field_w,
            ui.tokens.fonts.tabular,
            Message::EditCropHeightChanged,
        ),
        segmented_control(ui, &unit_opts, &active_units, Message::EditSetCropUnits),
        toolbar_separator(ui, ui.tokens.scaled(18.0)),
        dropdown(
            ui,
            preset_opts,
            Some(&active_preset),
            Length::Fixed(ui.tokens.scaled(132.0)),
            Message::EditSetCropPreset,
        ),
    ]
    .spacing(6)
    .align_y(Vertical::Center)
    .into()
}

fn view_bar_summary_group<'a>(ui: &UiTheme, tool: &CropHorizonTool) -> Element<'a, Message> {
    let bg = ui.palette.surface_sunken.to_iced();
    let border_col = ui.palette.border.to_iced();
    let radius = ui.tokens.radius.md;
    let rect = tool.crop.rect();
    let out_dims = (rect.width, rect.height);
    let dims_changed = out_dims != tool.orig_size;
    let angle_col = if tool.horizon.is_identity() {
        ui.palette.text_muted.to_iced()
    } else {
        ui.palette.accent_fg.to_iced()
    };
    let top_row = row![
        section_label(ui, t!("edit.crop_original")),
        Space::new().width(Length::Fill),
        text(format!("{} × {} px", tool.orig_size.0, tool.orig_size.1))
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.tabular)
            .wrapping(text::Wrapping::None)
            .color(ui.palette.text_muted.to_iced()),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    let bottom_row = row![
        text(format!("{} × {} px", out_dims.0, out_dims.1))
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.tabular)
            .wrapping(text::Wrapping::None)
            .color(if dims_changed {
                ui.palette.accent_fg.to_iced()
            } else {
                ui.palette.text_primary.to_iced()
            }),
        Space::new().width(Length::Fill),
        text(format!("{:+.1}°", tool.horizon.degrees()))
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.tabular)
            .wrapping(text::Wrapping::None)
            .color(angle_col),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    container(column![top_row, hairline_h(ui), bottom_row].spacing(6))
        .width(Length::Fixed(ui.tokens.scaled(EDIT_BAR_INFO_WIDTH)))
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

fn view_bar_actions<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    tool: &CropHorizonTool,
    tip_pos: TooltipPosition,
) -> Element<'a, Message> {
    let has_pending = !tool.crop.is_full_frame() || !tool.horizon.is_identity();
    let busy = app.is_saving();
    let can_reset = (has_pending
        || tool.line_mode
        || !tool.horizon.auto_crop()
        || tool.crop.preset() != CropPreset::Free)
        && !busy;
    let can_apply = has_pending && !busy;
    let can_save = (has_pending || app.has_unsaved_edits() || app.active_path.is_none()) && !busy;

    row![
        apply_header_btn(app, ui, can_apply, tip_pos),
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
                IconName::Redo,
                ButtonTone::Ghost,
                app.can_redo_active()
                    .then_some(Message::TriggerAction(ActionId::Redo)),
            ),
            t!("keyact.redo"),
            tip_pos,
        ),
        ui_tooltip(
            ui,
            icon_button(
                ui,
                IconName::Refresh,
                ButtonTone::Ghost,
                can_reset.then_some(Message::EditResetTool),
            ),
            t!("edit.reset"),
            tip_pos,
        ),
        action_button(
            ui,
            t!("file.save"),
            Some(IconName::Save),
            ButtonTone::Primary,
            can_save.then_some(Message::TriggerAction(ActionId::Save)),
        ),
        ui_tooltip(
            ui,
            icon_button(
                ui,
                IconName::Close,
                ButtonTone::Ghost,
                Some(Message::EditCancelTool),
            ),
            t!("btn.close"),
            tip_pos,
        ),
    ]
    .spacing(6)
    .align_y(Vertical::Center)
    .into()
}

fn view_crop_horizon_bar<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    tool: &CropHorizonTool,
    at_top: bool,
) -> Element<'a, Message> {
    let tip_pos = if at_top {
        TooltipPosition::Bottom
    } else {
        TooltipPosition::Top
    };
    let crop_card = bar_group_card(ui, view_bar_crop_group(app, ui, tool));
    let horizon_card = bar_group_card(ui, view_bar_horizon_group(ui, tool, tip_pos));
    let summary_card = view_bar_summary_group(ui, tool);
    let actions = view_bar_actions(app, ui, tool, tip_pos);

    let compact = app.window_size.width < ui.tokens.scaled(EDIT_BAR_STACK_WIDTH);
    let narrow = app.window_size.width < ui.tokens.scaled(EDIT_BAR_NARROW_WIDTH);
    let content: Element<'a, Message> = if narrow {
        column![
            crop_card,
            horizon_card,
            row![summary_card, actions]
                .spacing(8)
                .align_y(Vertical::Center),
        ]
        .spacing(6)
        .align_x(Horizontal::Center)
        .into()
    } else {
        let controls_col: Element<'a, Message> = if compact {
            column![crop_card, horizon_card, actions]
                .spacing(6)
                .align_x(Horizontal::Left)
                .into()
        } else {
            column![
                crop_card,
                row![horizon_card, actions]
                    .spacing(6)
                    .align_y(Vertical::Center),
            ]
            .spacing(6)
            .align_x(Horizontal::Left)
            .into()
        };
        row![summary_card, controls_col]
            .spacing(8)
            .align_y(Vertical::Center)
            .into()
    };

    edit_bar_shell(ui, at_top, content)
}

#[must_use]
pub fn view_active_edit_panel<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    overlay: bool,
) -> Option<Element<'a, Message>> {
    let tool = app.edit.active_tool.as_ref()?;
    let pos = app.config.ui_layout.edit_panel_position;
    if pos == EditPanelPosition::Right {
        let panel = row![
            hairline_v(ui),
            view_crop_horizon_sidebar(app, ui, tool, overlay)
        ]
        .height(Length::Fill);
        return Some(if overlay { opaque(panel) } else { panel.into() });
    }
    let at_top = pos == EditPanelPosition::Top;
    Some(view_crop_horizon_bar(app, ui, tool, at_top))
}
