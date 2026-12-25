//! Adaptive editing panels for crop, horizon, and resize (`Right` sidebar, `Bottom`/`Top` bars).

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Column, Row, Space, button, column, container, opaque, row, scrollable, text};
use iced::{Background, Border, Color, Element, Length, Padding, Shadow};
use kadrj_platform::EditPanelPosition;
use kadrj_ui::{
    ButtonTone, DropdownOption, IconName, SegmentedOption, TooltipPosition, UiTheme, action_button,
    dropdown, hairline_h, hairline_v, icon, icon_button, segmented_control, text_field,
    toggle_switch, toolbar_separator, ui_slider, ui_tooltip,
};
use kadrj_viewer::{
    CropPreset, CropSession, CropUnits, HorizonSession, ResizePreset, ResizePresetAxis,
    ResizeSession, ResizeUnits,
};
use rust_i18n::t;

use crate::app::{KadrjApp, Message};
use crate::edit_flow::ActiveEditTool;
use crate::overlays::{PanelShadowKind, ui_panel_shadow};

const EDIT_SIDEBAR_WIDTH: f32 = 274.0;
const COMPACT_BAR_BREAKPOINT: f32 = 980.0;

#[derive(Clone, Copy)]
struct SidebarChrome {
    overlay: bool,
    can_apply: bool,
    can_reset: bool,
}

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

fn resize_preset_label(preset: ResizePreset) -> String {
    if let Some(px) = preset.px_value() {
        return format!("{px} {}", t!("edit.unit_px"));
    }
    if let Some(mm) = preset.mm_value() {
        return format!("{} {}", mm.round() as u32, t!("edit.unit_mm"));
    }
    if let Some(pct) = preset.percent_value() {
        return format!("{}%", pct.round() as u32);
    }
    String::new()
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

fn output_dims_block<'a>(
    ui: &UiTheme,
    out_dims: (u32, u32),
    orig_dims: Option<(u32, u32)>,
) -> Element<'a, Message> {
    let changed = orig_dims.is_some_and(|orig| orig != out_dims);
    let out_row = dims_metric_row(ui, t!("edit.output_size"), out_dims, changed, true);
    if let Some(orig) = orig_dims {
        let orig_row = dims_metric_row(ui, t!("edit.crop_original"), orig, false, false);
        return column![orig_row, out_row].spacing(5).into();
    }
    out_row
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

fn edit_sidebar_shell<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    chrome: SidebarChrome,
    header_left: Element<'a, Message>,
    body: Element<'a, Message>,
) -> Element<'a, Message> {
    let panel_bg = ui.palette.surface.to_iced();
    let drawer_shadow = if chrome.overlay {
        ui_panel_shadow(
            ui,
            app.config.ui_layout.panel_shadows,
            PanelShadowKind::SideDrawer,
        )
    } else {
        Shadow::default()
    };

    let header = container(
        row![
            header_left,
            Space::new().width(Length::Fill),
            ui_tooltip(
                ui,
                icon_button(
                    ui,
                    IconName::Close,
                    ButtonTone::Ghost,
                    Some(Message::EditCancelTool),
                ),
                t!("edit.cancel"),
                TooltipPosition::Bottom,
            ),
        ]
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

    let footer = container(
        row![
            ui_tooltip(
                ui,
                icon_button(
                    ui,
                    IconName::Refresh,
                    ButtonTone::Ghost,
                    chrome.can_reset.then_some(Message::EditResetTool),
                ),
                t!("edit.reset"),
                TooltipPosition::Top,
            ),
            Space::new().width(Length::Fill),
            action_button(
                ui,
                t!("edit.cancel"),
                None,
                ButtonTone::Secondary,
                Some(Message::EditCancelTool),
            ),
            action_button(
                ui,
                t!("edit.apply"),
                Some(IconName::Check),
                ButtonTone::Primary,
                chrome.can_apply.then_some(Message::EditApplyTool),
            ),
        ]
        .spacing(6)
        .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([8.0, 10.0]));

    let panel_body = container(
        column![
            header,
            hairline_h(ui),
            scrollable(container(body).padding(12.0)).height(Length::Fill),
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
    });

    let panel = row![hairline_v(ui), panel_body].height(Length::Fill);
    if chrome.overlay {
        opaque(panel)
    } else {
        panel.into()
    }
}

fn view_crop_horizon_tabs<'a>(ui: &UiTheme, horizon_active: bool) -> Element<'a, Message> {
    row![
        action_button(
            ui,
            t!("edit.tab_crop"),
            Some(IconName::Crop),
            if horizon_active {
                ButtonTone::Ghost
            } else {
                ButtonTone::Secondary
            },
            horizon_active.then_some(Message::EditSwitchToCrop),
        ),
        action_button(
            ui,
            t!("edit.tab_horizon"),
            Some(IconName::Horizon),
            if horizon_active {
                ButtonTone::Secondary
            } else {
                ButtonTone::Ghost
            },
            (!horizon_active).then_some(Message::EditSwitchToHorizon),
        ),
    ]
    .spacing(4)
    .align_y(Vertical::Center)
    .into()
}

fn view_bar_action_buttons<'a>(
    ui: &UiTheme,
    can_apply: bool,
    can_reset: bool,
) -> Element<'a, Message> {
    row![
        action_button(
            ui,
            t!("edit.reset"),
            Some(IconName::Refresh),
            ButtonTone::Ghost,
            can_reset.then_some(Message::EditResetTool),
        ),
        Space::new().width(Length::Fixed(2.0)),
        action_button(
            ui,
            t!("edit.cancel"),
            None,
            ButtonTone::Secondary,
            Some(Message::EditCancelTool),
        ),
        action_button(
            ui,
            t!("edit.apply"),
            Some(IconName::Check),
            ButtonTone::Primary,
            can_apply.then_some(Message::EditApplyTool),
        ),
    ]
    .spacing(6)
    .align_y(Vertical::Center)
    .into()
}

fn view_crop_sidebar<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    session: &CropSession,
    overlay: bool,
) -> Element<'a, Message> {
    let active_preset = session.preset();
    let active_units = session.units();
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
    let rect = session.rect();
    let body = column![
        section_label(ui, t!("edit.preset")),
        presets_grid,
        hairline_h(ui),
        row![
            section_label(ui, t!("edit.size")),
            Space::new().width(Length::Fill),
            segmented_control(ui, &unit_opts, &active_units, Message::EditSetCropUnits),
        ]
        .align_y(Vertical::Center),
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
        output_dims_block(ui, (rect.width, rect.height), Some(session.frame_size())),
    ]
    .spacing(10);

    let changed = !session.is_full_frame();
    edit_sidebar_shell(
        app,
        ui,
        SidebarChrome {
            overlay,
            can_apply: changed,
            can_reset: changed,
        },
        view_crop_horizon_tabs(ui, false),
        body.into(),
    )
}

fn view_crop_bar<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    session: &CropSession,
    at_top: bool,
) -> Element<'a, Message> {
    let preset_opts: Vec<DropdownOption<CropPreset>> = CropPreset::ALL
        .iter()
        .map(|&preset| DropdownOption::new(preset, crop_preset_label(preset)))
        .collect();
    let unit_opts = [
        SegmentedOption::new(CropUnits::Pixels, t!("edit.unit_px")),
        SegmentedOption::new(CropUnits::Millimeters, t!("edit.unit_mm")),
    ];
    let field_w = Length::Fixed(ui.tokens.scaled(68.0));
    let active_preset = session.preset();
    let active_units = session.units();
    let changed = !session.is_full_frame();

    let left_group = row![
        view_crop_horizon_tabs(ui, false),
        toolbar_separator(ui, ui.tokens.scaled(20.0)),
        dropdown(
            ui,
            preset_opts,
            Some(&active_preset),
            Length::Fixed(ui.tokens.scaled(148.0)),
            Message::EditSetCropPreset,
        ),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    let size_group = row![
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
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    let actions = view_bar_action_buttons(ui, changed, changed);
    let content: Element<'a, Message> =
        if app.window_size.width < ui.tokens.scaled(COMPACT_BAR_BREAKPOINT) {
            column![
                row![left_group, size_group]
                    .spacing(10)
                    .align_y(Vertical::Center),
                actions,
            ]
            .spacing(6)
            .align_x(Horizontal::Center)
            .into()
        } else {
            row![
                left_group,
                toolbar_separator(ui, ui.tokens.scaled(20.0)),
                size_group,
                toolbar_separator(ui, ui.tokens.scaled(20.0)),
                actions,
            ]
            .spacing(6)
            .align_y(Vertical::Center)
            .into()
        };

    edit_bar_shell(ui, at_top, content)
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

fn view_horizon_sidebar<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    session: HorizonSession,
    orig_size: (u32, u32),
    overlay: bool,
) -> Element<'a, Message> {
    let deg = session.degrees();
    let changed = !session.is_identity();
    let angle_col = if changed {
        ui.palette.accent_fg.to_iced()
    } else {
        ui.palette.text_primary.to_iced()
    };
    let hint_bg = ui.palette.surface_sunken.to_iced();
    let hint_border = ui.palette.border.to_iced();
    let hint_radius = ui.tokens.radius.sm;

    let mut body = column![
        row![
            section_label(ui, t!("edit.angle")),
            Space::new().width(Length::Fill),
            text(format!("{deg:+.1}°"))
                .size(ui.tokens.text.body)
                .font(ui.tokens.fonts.tabular)
                .color(angle_col),
        ]
        .align_y(Vertical::Center),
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
        hairline_h(ui),
        labeled_toggle_row(
            ui,
            t!("edit.horizon_autocrop"),
            session.auto_crop(),
            Message::EditToggleHorizonAutoCrop,
        ),
        output_dims_block(ui, session.output_dimensions(orig_size), Some(orig_size)),
    ]
    .spacing(10);

    if app.is_horizon_preview_downscaled() {
        body = body.push(view_horizon_preview_note(ui));
    }

    edit_sidebar_shell(
        app,
        ui,
        SidebarChrome {
            overlay,
            can_apply: changed,
            can_reset: changed,
        },
        view_crop_horizon_tabs(ui, true),
        body.into(),
    )
}

fn view_horizon_bar<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    session: HorizonSession,
    orig_size: (u32, u32),
    at_top: bool,
) -> Element<'a, Message> {
    let deg = session.degrees();
    let changed = !session.is_identity();
    let (out_w, out_h) = session.output_dimensions(orig_size);

    let slider_group = row![
        view_crop_horizon_tabs(ui, true),
        toolbar_separator(ui, ui.tokens.scaled(20.0)),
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
        .width(Length::Fixed(ui.tokens.scaled(160.0))),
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
            .width(Length::Fixed(ui.tokens.scaled(46.0)))
            .align_x(Horizontal::Right),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    let options_group = row![
        text(t!("edit.horizon_autocrop").into_owned())
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_secondary.to_iced()),
        toggle_switch(
            ui,
            session.auto_crop(),
            Some(Message::EditToggleHorizonAutoCrop)
        ),
        text(format!("{out_w}×{out_h}"))
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.tabular)
            .color(ui.palette.text_muted.to_iced()),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    let actions = view_bar_action_buttons(ui, changed, changed);
    let content: Element<'a, Message> =
        if app.window_size.width < ui.tokens.scaled(COMPACT_BAR_BREAKPOINT) {
            column![
                slider_group,
                row![
                    options_group,
                    toolbar_separator(ui, ui.tokens.scaled(18.0)),
                    actions
                ]
                .spacing(8)
                .align_y(Vertical::Center),
            ]
            .spacing(6)
            .align_x(Horizontal::Center)
            .into()
        } else {
            row![
                slider_group,
                toolbar_separator(ui, ui.tokens.scaled(20.0)),
                options_group,
                toolbar_separator(ui, ui.tokens.scaled(20.0)),
                actions,
            ]
            .spacing(6)
            .align_y(Vertical::Center)
            .into()
        };

    edit_bar_shell(ui, at_top, content)
}

fn view_resize_axis_switcher<'a>(
    ui: &UiTheme,
    active_axis: ResizePresetAxis,
) -> Element<'a, Message> {
    let track_bg = ui.palette.surface_sunken.to_iced();
    let track_border = ui.palette.border.to_iced();
    let radius = ui.tokens.radius.md;

    let tab =
        |axis: ResizePresetAxis, icon_name: IconName, label: String| -> Element<'a, Message> {
            let selected = axis == active_axis;
            let active_bg = ui.palette.surface_raised.to_iced();
            let hover_bg = ui.palette.surface_hover.to_iced();
            let fg = if selected {
                ui.palette.text_primary.to_iced()
            } else {
                ui.palette.text_secondary.to_iced()
            };
            let tab_radius = ui.tokens.radius.sm;
            let content = row![
                icon(icon_name, ui.tokens.scaled(13.0), fg),
                text(label)
                    .size(ui.tokens.text.caption)
                    .font(if selected {
                        ui.tokens.fonts.semibold
                    } else {
                        ui.tokens.fonts.regular
                    })
                    .color(fg),
            ]
            .spacing(5)
            .align_y(Vertical::Center);

            button(
                container(content)
                    .width(Length::Fill)
                    .align_x(Horizontal::Center)
                    .align_y(Vertical::Center),
            )
            .width(Length::FillPortion(1))
            .padding(Padding::from([4.0, 6.0]))
            .on_press(Message::EditSetResizePresetAxis(axis))
            .style(move |_, status| {
                let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
                button::Style {
                    background: Some(Background::Color(if selected {
                        active_bg
                    } else if hovered {
                        hover_bg
                    } else {
                        Color::TRANSPARENT
                    })),
                    text_color: fg,
                    border: Border {
                        radius: tab_radius.into(),
                        ..Border::default()
                    },
                    ..button::Style::default()
                }
            })
            .into()
        };

    container(
        row![
            tab(
                ResizePresetAxis::Width,
                IconName::ArrowsHorizontal,
                t!("edit.resize_by_width").into_owned(),
            ),
            tab(
                ResizePresetAxis::Height,
                IconName::ArrowsVertical,
                t!("edit.resize_by_height").into_owned(),
            ),
        ]
        .spacing(2)
        .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .padding(2.0)
    .style(move |_| container::Style {
        background: Some(Background::Color(track_bg)),
        border: Border {
            color: track_border,
            width: 1.0,
            radius: radius.into(),
        },
        ..container::Style::default()
    })
    .into()
}

fn view_resize_presets_block<'a>(ui: &UiTheme, session: &ResizeSession) -> Element<'a, Message> {
    let mut pct_row = Row::new().spacing(6);
    for &preset in ResizePreset::PERCENT_PRESETS {
        pct_row = pct_row.push(preset_chip(
            ui,
            resize_preset_label(preset),
            false,
            Some(Message::EditApplyResizePreset(preset)),
        ));
    }

    let side_presets = if session.units() == ResizeUnits::Millimeters {
        ResizePreset::MM_PRESETS
    } else {
        ResizePreset::PX_PRESETS
    };
    let mut grid = Column::new().spacing(6);
    for pair in side_presets.chunks(2) {
        let mut line = Row::new().spacing(6);
        for &preset in pair {
            let msg = session
                .is_preset_available(preset)
                .then_some(Message::EditApplyResizePreset(preset));
            line = line.push(preset_chip(ui, resize_preset_label(preset), false, msg));
        }
        grid = grid.push(line);
    }

    column![
        pct_row,
        hairline_h(ui),
        view_resize_axis_switcher(ui, session.preset_axis()),
        grid,
    ]
    .spacing(8)
    .into()
}

fn view_resize_sidebar<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    session: &ResizeSession,
    overlay: bool,
) -> Element<'a, Message> {
    let unit_opts = [
        SegmentedOption::new(ResizeUnits::Pixels, t!("edit.unit_px")),
        SegmentedOption::new(ResizeUnits::Millimeters, t!("edit.unit_mm")),
        SegmentedOption::new(ResizeUnits::Percent, "%"),
    ];
    let active_units = session.units();
    let changed = !session.is_unchanged();
    let header_left = row![
        icon(
            IconName::Resize,
            ui.tokens.scaled(15.0),
            ui.palette.text_secondary.to_iced(),
        ),
        text(t!("action.resize").into_owned())
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.semibold)
            .color(ui.palette.text_primary.to_iced()),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    let body = column![
        row![
            section_label(ui, t!("edit.size")),
            Space::new().width(Length::Fill),
            segmented_control(ui, &unit_opts, &active_units, Message::EditSetResizeUnits),
        ]
        .align_y(Vertical::Center),
        row![
            text_field(
                ui,
                "W",
                &app.edit.width_text,
                Length::FillPortion(1),
                ui.tokens.fonts.tabular,
                Message::EditResizeWidthChanged,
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
                Message::EditResizeHeightChanged,
            ),
        ]
        .spacing(6)
        .align_y(Vertical::Center),
        section_label(ui, t!("edit.resize_presets")),
        view_resize_presets_block(ui, session),
        hairline_h(ui),
        labeled_toggle_row(
            ui,
            t!("edit.resize_lock"),
            session.lock_aspect(),
            Message::EditToggleResizeLockAspect,
        ),
        labeled_toggle_row(
            ui,
            t!("edit.resize_no_upscale"),
            session.no_upscale(),
            Message::EditToggleResizeNoUpscale,
        ),
        hairline_h(ui),
        output_dims_block(
            ui,
            session.effective_dimensions(),
            Some(session.source_size()),
        ),
    ]
    .spacing(10);

    edit_sidebar_shell(
        app,
        ui,
        SidebarChrome {
            overlay,
            can_apply: changed,
            can_reset: changed,
        },
        header_left.into(),
        body.into(),
    )
}

fn view_resize_bar_presets<'a>(
    ui: &UiTheme,
    session: &ResizeSession,
    at_top: bool,
) -> Element<'a, Message> {
    let (axis_icon, axis_tip, next_axis) = match session.preset_axis() {
        ResizePresetAxis::Width => (
            IconName::ArrowsHorizontal,
            t!("edit.resize_by_width").into_owned(),
            ResizePresetAxis::Height,
        ),
        ResizePresetAxis::Height => (
            IconName::ArrowsVertical,
            t!("edit.resize_by_height").into_owned(),
            ResizePresetAxis::Width,
        ),
    };
    let tip_pos = if at_top {
        TooltipPosition::Bottom
    } else {
        TooltipPosition::Top
    };
    let axis_btn = ui_tooltip(
        ui,
        icon_button(
            ui,
            axis_icon,
            ButtonTone::Secondary,
            Some(Message::EditSetResizePresetAxis(next_axis)),
        ),
        axis_tip,
        tip_pos,
    );
    let quick = if session.units() == ResizeUnits::Millimeters {
        ResizePreset::BAR_QUICK_MM
    } else {
        ResizePreset::BAR_QUICK_PX
    };
    let mut presets_row = Row::new()
        .spacing(4)
        .align_y(Vertical::Center)
        .push(axis_btn);
    for &preset in quick {
        let msg = session
            .is_preset_available(preset)
            .then_some(Message::EditApplyResizePreset(preset));
        presets_row = presets_row.push(action_button(
            ui,
            resize_preset_label(preset),
            None,
            ButtonTone::Ghost,
            msg,
        ));
    }
    presets_row.into()
}

fn view_resize_bar<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    session: &ResizeSession,
    at_top: bool,
) -> Element<'a, Message> {
    let unit_opts = [
        SegmentedOption::new(ResizeUnits::Pixels, t!("edit.unit_px")),
        SegmentedOption::new(ResizeUnits::Millimeters, t!("edit.unit_mm")),
        SegmentedOption::new(ResizeUnits::Percent, "%"),
    ];
    let field_w = Length::Fixed(ui.tokens.scaled(68.0));
    let active_units = session.units();
    let (eff_w, eff_h) = session.effective_dimensions();
    let changed = !session.is_unchanged();

    let presets_row = view_resize_bar_presets(ui, session, at_top);

    let size_group = row![
        text_field(
            ui,
            "W",
            &app.edit.width_text,
            field_w,
            ui.tokens.fonts.tabular,
            Message::EditResizeWidthChanged,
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
            Message::EditResizeHeightChanged,
        ),
        segmented_control(ui, &unit_opts, &active_units, Message::EditSetResizeUnits),
        toolbar_separator(ui, ui.tokens.scaled(20.0)),
        presets_row,
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    let toggles_group = row![
        text(t!("edit.resize_lock").into_owned())
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_secondary.to_iced()),
        toggle_switch(
            ui,
            session.lock_aspect(),
            Some(Message::EditToggleResizeLockAspect)
        ),
        text(t!("edit.resize_no_upscale").into_owned())
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_secondary.to_iced()),
        toggle_switch(
            ui,
            session.no_upscale(),
            Some(Message::EditToggleResizeNoUpscale)
        ),
        toolbar_separator(ui, ui.tokens.scaled(20.0)),
        text(format!("{eff_w}×{eff_h}"))
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.tabular)
            .color(ui.palette.text_muted.to_iced()),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    let actions = view_bar_action_buttons(ui, changed, changed);
    let content: Element<'a, Message> =
        if app.window_size.width < ui.tokens.scaled(COMPACT_BAR_BREAKPOINT) {
            column![
                size_group,
                row![toggles_group, actions]
                    .spacing(8)
                    .align_y(Vertical::Center),
            ]
            .spacing(6)
            .align_x(Horizontal::Center)
            .into()
        } else {
            row![
                size_group,
                toolbar_separator(ui, ui.tokens.scaled(20.0)),
                toggles_group,
                actions,
            ]
            .spacing(6)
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
        return match tool {
            ActiveEditTool::Crop(session) => Some(view_crop_sidebar(app, ui, session, overlay)),
            ActiveEditTool::Horizon {
                session, orig_size, ..
            } => Some(view_horizon_sidebar(app, ui, *session, *orig_size, overlay)),
            ActiveEditTool::Resize(session) => Some(view_resize_sidebar(app, ui, session, overlay)),
        };
    }
    let at_top = pos == EditPanelPosition::Top;
    match tool {
        ActiveEditTool::Crop(session) => Some(view_crop_bar(app, ui, session, at_top)),
        ActiveEditTool::Horizon {
            session, orig_size, ..
        } => Some(view_horizon_bar(app, ui, *session, *orig_size, at_top)),
        ActiveEditTool::Resize(session) => Some(view_resize_bar(app, ui, session, at_top)),
    }
}
