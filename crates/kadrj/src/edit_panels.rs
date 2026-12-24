//! Compact bottom toolbars for active editing modes (crop, horizon, resize).

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Row, Space, container, opaque, row, text};
use iced::{Background, Border, Element, Length, Padding};
use kadrj_ui::{
    ButtonTone, DropdownOption, IconName, SegmentedOption, UiTheme, action_button, dropdown,
    icon_button, segmented_control, text_field, toggle_switch, toolbar_separator, ui_slider,
};
use kadrj_viewer::{
    CropPreset, CropSession, CropUnits, HorizonSession, ResizePreset, ResizeSession, ResizeUnits,
};
use rust_i18n::t;

use crate::app::{KadrjApp, Message};
use crate::edit_flow::ActiveEditTool;
use crate::overlays::{PanelShadowKind, ui_panel_shadow};

fn crop_preset_label(preset: CropPreset) -> String {
    let key = match preset {
        CropPreset::Free => "edit.crop_free",
        CropPreset::Original => "edit.crop_original",
        CropPreset::Ratio1x1 => "edit.crop_1x1",
        CropPreset::Ratio4x3 => "edit.crop_4x3",
        CropPreset::Ratio3x2 => "edit.crop_3x2",
        CropPreset::Ratio16x9 => "edit.crop_16x9",
        CropPreset::A4Portrait => "edit.crop_a4_portrait",
        CropPreset::A4Landscape => "edit.crop_a4_landscape",
    };
    t!(key).into_owned()
}

fn edit_panel_shell<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    content: Element<'a, Message>,
) -> Element<'a, Message> {
    let bg = ui.palette.overlay_surface.to_iced();
    let border_col = ui.palette.overlay_border.to_iced();
    let shadow = ui_panel_shadow(
        ui,
        app.config.ui_layout.panel_shadows,
        PanelShadowKind::Capsule,
    );
    let radius = ui.tokens.radius.lg;

    let panel = container(content)
        .padding(Padding::from([8.0, 12.0]))
        .style(move |_| container::Style {
            background: Some(Background::Color(bg)),
            border: Border {
                color: border_col,
                width: 1.0,
                radius: radius.into(),
            },
            shadow,
            ..container::Style::default()
        });

    container(opaque(panel))
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding {
            top: 0.0,
            right: 12.0,
            bottom: 16.0,
            left: 12.0,
        })
        .align_x(Horizontal::Center)
        .align_y(Vertical::Bottom)
        .into()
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

fn view_crop_panel<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    session: &CropSession,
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

    let content = row![
        view_crop_horizon_tabs(ui, false),
        toolbar_separator(ui, ui.tokens.scaled(20.0)),
        dropdown(
            ui,
            preset_opts,
            Some(&active_preset),
            Length::Fixed(ui.tokens.scaled(148.0)),
            Message::EditSetCropPreset,
        ),
        toolbar_separator(ui, ui.tokens.scaled(20.0)),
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
            .color(ui.palette.overlay_text_muted.to_iced()),
        text_field(
            ui,
            "H",
            &app.edit.height_text,
            field_w,
            ui.tokens.fonts.tabular,
            Message::EditCropHeightChanged,
        ),
        segmented_control(ui, &unit_opts, &active_units, Message::EditSetCropUnits),
        toolbar_separator(ui, ui.tokens.scaled(20.0)),
        action_button(
            ui,
            t!("edit.reset"),
            Some(IconName::Refresh),
            ButtonTone::Ghost,
            (!session.is_full_frame()).then_some(Message::EditResetTool),
        ),
        Space::new().width(Length::Fixed(4.0)),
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
            Some(Message::EditApplyTool),
        ),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    edit_panel_shell(app, ui, content.into())
}

fn view_horizon_panel<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    session: HorizonSession,
) -> Element<'a, Message> {
    let deg = session.degrees();
    let content = row![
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
            .color(ui.palette.overlay_text.to_iced())
            .width(Length::Fixed(ui.tokens.scaled(46.0)))
            .align_x(Horizontal::Right),
        toolbar_separator(ui, ui.tokens.scaled(20.0)),
        text(t!("edit.horizon_autocrop").into_owned())
            .size(ui.tokens.text.caption)
            .color(ui.palette.overlay_text_muted.to_iced()),
        toggle_switch(
            ui,
            session.auto_crop(),
            Some(Message::EditToggleHorizonAutoCrop)
        ),
        toolbar_separator(ui, ui.tokens.scaled(20.0)),
        action_button(
            ui,
            t!("edit.reset"),
            Some(IconName::Refresh),
            ButtonTone::Ghost,
            (!session.is_identity()).then_some(Message::EditResetTool),
        ),
        Space::new().width(Length::Fixed(4.0)),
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
            Some(Message::EditApplyTool),
        ),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    edit_panel_shell(app, ui, content.into())
}

const fn resize_preset_label(preset: ResizePreset) -> &'static str {
    match preset {
        ResizePreset::Width1024 => "1024",
        ResizePreset::Width1600 => "1600",
        ResizePreset::Width1920 => "1920",
        ResizePreset::Percent50 => "50%",
    }
}

fn view_resize_panel<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    session: &ResizeSession,
) -> Element<'a, Message> {
    let unit_opts = [
        SegmentedOption::new(ResizeUnits::Pixels, t!("edit.unit_px")),
        SegmentedOption::new(ResizeUnits::Millimeters, t!("edit.unit_mm")),
        SegmentedOption::new(ResizeUnits::Percent, "%"),
    ];
    let field_w = Length::Fixed(ui.tokens.scaled(68.0));
    let active_units = session.units();
    let (eff_w, eff_h) = session.effective_dimensions();

    let mut presets_row = Row::new().spacing(4).align_y(Vertical::Center);
    for &preset in ResizePreset::ALL {
        presets_row = presets_row.push(action_button(
            ui,
            resize_preset_label(preset),
            None,
            ButtonTone::Ghost,
            Some(Message::EditApplyResizePreset(preset)),
        ));
    }

    let content = row![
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
            .color(ui.palette.overlay_text_muted.to_iced()),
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
        toolbar_separator(ui, ui.tokens.scaled(20.0)),
        text(t!("edit.resize_lock").into_owned())
            .size(ui.tokens.text.caption)
            .color(ui.palette.overlay_text_muted.to_iced()),
        toggle_switch(
            ui,
            session.lock_aspect(),
            Some(Message::EditToggleResizeLockAspect)
        ),
        text(t!("edit.resize_no_upscale").into_owned())
            .size(ui.tokens.text.caption)
            .color(ui.palette.overlay_text_muted.to_iced()),
        toggle_switch(
            ui,
            session.no_upscale(),
            Some(Message::EditToggleResizeNoUpscale)
        ),
        toolbar_separator(ui, ui.tokens.scaled(20.0)),
        text(format!("{eff_w}×{eff_h}"))
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.tabular)
            .color(ui.palette.overlay_text_muted.to_iced()),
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
            (!session.is_unchanged()).then_some(Message::EditApplyTool),
        ),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    edit_panel_shell(app, ui, content.into())
}

#[must_use]
pub fn view_active_edit_panel<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Option<Element<'a, Message>> {
    let tool = app.edit.active_tool.as_ref()?;
    match tool {
        ActiveEditTool::Crop(session) => Some(view_crop_panel(app, ui, session)),
        ActiveEditTool::Horizon { session, .. } => Some(view_horizon_panel(app, ui, *session)),
        ActiveEditTool::Resize(session) => Some(view_resize_panel(app, ui, session)),
    }
}
