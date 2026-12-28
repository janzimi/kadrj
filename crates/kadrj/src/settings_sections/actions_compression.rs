//! Actions matrix, floating toolbar, and Compression settings sections.

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{column, container, mouse_area, row, text};
use iced::{Background, Border, Color, Element, Length, Padding, mouse};
use kadrj_platform::{
    ActionPlacement, EditPanelPosition, FloatingBarOrientation, KadrjConfig, ResizerFormat,
    ResizerResizeMode,
};
use kadrj_ui::{
    ButtonTone, DropdownOption, IconName, SegmentedOption, UiTheme, action_button, dropdown, icon,
    segmented_control, setting_row_item, settings_group, text_field, toggle_switch, ui_slider,
};
use kadrj_viewer::{ToolActionId, configured_action_placement, ordered_tool_actions};
use rust_i18n::t;

use crate::app::{KadrjApp, Message};
use crate::bottom_bar::tool_icon;
use crate::overlays::tool_label;
use crate::settings_view::{SettingsTab, changed_count_for_tab, view_page_header};

use super::with_accent_bar;

fn view_action_matrix_row<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    tool: ToolActionId,
) -> Element<'a, Message> {
    let current = configured_action_placement(&app.config.ui_layout, tool);
    let is_dragging = app.matrix_drag_action == Some(tool);
    let is_danger = tool == ToolActionId::DeleteToTrash;

    let grip_color = if is_dragging {
        ui.palette.accent.to_iced()
    } else {
        ui.palette.text_muted.to_iced()
    };
    let grip_cursor = if is_dragging {
        mouse::Interaction::Grabbing
    } else {
        mouse::Interaction::Grab
    };
    let grip_icon = icon(
        IconName::GripVertical,
        ui.tokens.control.icon_sm,
        grip_color,
    );
    let grip = mouse_area(
        container(grip_icon)
            .width(Length::Fixed(ui.tokens.scaled(24.0)))
            .height(Length::Fixed(ui.tokens.control.height_sm))
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
    )
    .on_press(Message::MatrixDragStart(tool))
    .interaction(grip_cursor);

    let icon_color = if is_danger {
        ui.palette.danger.to_iced()
    } else {
        ui.palette.text_secondary.to_iced()
    };
    let icon_slot = container(icon(tool_icon(tool), ui.tokens.control.icon_md, icon_color))
        .width(Length::Fixed(ui.tokens.scaled(22.0)))
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center);

    let choices = [
        SegmentedOption::new(ActionPlacement::Right, t!("matrix.col_right")),
        SegmentedOption::new(ActionPlacement::More, t!("matrix.col_more")),
        SegmentedOption::new(ActionPlacement::Floating, t!("matrix.col_floating")),
        SegmentedOption::new(ActionPlacement::Hidden, t!("matrix.col_hidden")),
    ];
    let row_bg = if is_dragging {
        ui.palette.accent.to_iced_alpha(0.14)
    } else {
        Color::TRANSPARENT
    };

    let row_box = container(
        row![
            grip,
            icon_slot,
            text(tool_label(tool))
                .size(ui.tokens.text.body)
                .color(ui.palette.text_primary.to_iced())
                .width(Length::Fill),
            segmented_control(ui, &choices, &current, move |placement| {
                Message::SetActionPlacement(tool, placement)
            }),
        ]
        .spacing(ui.tokens.spacing.sm)
        .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([ui.tokens.spacing.sm, ui.tokens.spacing.md]))
    .style(move |_| container::Style {
        background: Some(Background::Color(row_bg)),
        ..container::Style::default()
    });

    let changed = current != tool.default_placement();
    mouse_area(with_accent_bar(ui, changed, row_box.into()))
        .on_enter(Message::MatrixDragOver(tool))
        .into()
}

fn floating_autohide_options(app: &KadrjApp) -> Vec<DropdownOption<u16>> {
    let current = app.config.ui_layout.floating_toolbar_autohide_secs;
    let mut opts = vec![
        DropdownOption::new(0u16, t!("settings.autohide_off")),
        DropdownOption::new(2u16, t!("settings.autohide_2s")),
        DropdownOption::new(3u16, t!("settings.autohide_3s")),
        DropdownOption::new(5u16, t!("settings.autohide_5s")),
        DropdownOption::new(10u16, t!("settings.autohide_10s")),
        DropdownOption::new(15u16, t!("settings.autohide_15s")),
    ];
    if !opts.iter().any(|opt| opt.value == current) {
        let label = match app.config.resolved_language() {
            kadrj_platform::ResolvedLanguage::Ru => format!("Через {current} с"),
            kadrj_platform::ResolvedLanguage::En => format!("After {current} s"),
        };
        opts.push(DropdownOption::new(current, label));
        opts.sort_by_key(|opt| opt.value);
    }
    opts
}

fn view_floating_toolbar_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let layout = &app.config.ui_layout;
    let mut rows = vec![setting_row_item(
        ui,
        Some(IconName::GripVertical),
        t!("matrix.floating_toggle"),
        Some(t!("matrix.floating_note").into_owned()),
        layout.floating_toolbar_enabled != def.ui_layout.floating_toolbar_enabled,
        toggle_switch(
            ui,
            layout.floating_toolbar_enabled,
            Some(Message::ToggleFloatingToolbar),
        ),
    )];

    if layout.floating_toolbar_enabled {
        let orient_opts = [
            SegmentedOption::new(
                FloatingBarOrientation::Horizontal,
                t!("settings.orient_horizontal"),
            ),
            SegmentedOption::new(
                FloatingBarOrientation::Vertical,
                t!("settings.orient_vertical"),
            ),
        ];
        let pos_desc = match layout.floating_toolbar_rel {
            Some((rx, ry)) => {
                format!(
                    "{}: {}% × {}%",
                    t!("settings.floating_pos_custom"),
                    rx / 10,
                    ry / 10,
                )
            }
            None => t!("settings.floating_pos_default").into_owned(),
        };
        rows.extend([
            setting_row_item(
                ui,
                Some(IconName::LayoutOrientation),
                t!("settings.floating_orient"),
                None,
                layout.floating_toolbar_orientation != def.ui_layout.floating_toolbar_orientation,
                segmented_control(
                    ui,
                    &orient_opts,
                    &layout.floating_toolbar_orientation,
                    Message::SetFloatingOrientation,
                ),
            ),
            setting_row_item(
                ui,
                None,
                t!("settings.floating_show_orient"),
                Some(t!("settings.floating_show_orient_desc").into_owned()),
                layout.floating_toolbar_show_orient != def.ui_layout.floating_toolbar_show_orient,
                toggle_switch(
                    ui,
                    layout.floating_toolbar_show_orient,
                    Some(Message::ToggleFloatingShowOrient),
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::Settings),
                t!("settings.floating_show_settings"),
                Some(t!("settings.floating_show_settings_desc").into_owned()),
                layout.floating_toolbar_show_settings
                    != def.ui_layout.floating_toolbar_show_settings,
                toggle_switch(
                    ui,
                    layout.floating_toolbar_show_settings,
                    Some(Message::ToggleFloatingShowSettings),
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::Moon),
                t!("settings.floating_autohide"),
                Some(t!("settings.floating_autohide_desc").into_owned()),
                layout.floating_toolbar_autohide_secs
                    != def.ui_layout.floating_toolbar_autohide_secs,
                dropdown(
                    ui,
                    floating_autohide_options(app),
                    Some(&layout.floating_toolbar_autohide_secs),
                    Length::Fixed(ui.tokens.scaled(190.0)),
                    Message::SetFloatingAutohideSecs,
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::Refresh),
                t!("settings.floating_pos"),
                Some(pos_desc),
                layout.floating_toolbar_rel.is_some(),
                action_button(
                    ui,
                    t!("settings.floating_pos_reset"),
                    Some(IconName::Refresh),
                    ButtonTone::Secondary,
                    layout
                        .floating_toolbar_rel
                        .map(|_| Message::ResetFloatingToolbarPosition),
                ),
            ),
        ]);
    }

    settings_group(ui, Some(t!("settings.group_floating").into_owned()), rows)
}

#[must_use]
pub fn view_actions_section<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let def = KadrjConfig::default();
    let layout = &app.config.ui_layout;

    let edit_pos_opts = [
        SegmentedOption::new(EditPanelPosition::Right, t!("settings.edit_panel_right")),
        SegmentedOption::new(EditPanelPosition::Bottom, t!("settings.edit_panel_bottom")),
        SegmentedOption::new(EditPanelPosition::Top, t!("settings.edit_panel_top")),
    ];
    let edit_panel_group = settings_group(
        ui,
        Some(t!("settings.group_edit_panel").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::Crop),
                t!("settings.edit_panel_position"),
                Some(t!("settings.edit_panel_position_desc").into_owned()),
                layout.edit_panel_position != def.ui_layout.edit_panel_position,
                segmented_control(
                    ui,
                    &edit_pos_opts,
                    &layout.edit_panel_position,
                    Message::SetEditPanelPosition,
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::Refresh),
                t!("settings.keep_edit_mode_on_switch"),
                Some(t!("settings.keep_edit_mode_on_switch_desc").into_owned()),
                layout.keep_edit_mode_on_file_switch != def.ui_layout.keep_edit_mode_on_file_switch,
                toggle_switch(
                    ui,
                    layout.keep_edit_mode_on_file_switch,
                    Some(Message::ToggleKeepEditModeOnFileSwitch),
                ),
            ),
        ],
    );

    let file_actions_group = settings_group(
        ui,
        Some(t!("settings.group_file_actions").into_owned()),
        vec![setting_row_item(
            ui,
            Some(IconName::Trash),
            t!("settings.confirm_delete"),
            Some(t!("settings.confirm_delete_desc").into_owned()),
            app.config.viewer.confirm_delete_to_trash != def.viewer.confirm_delete_to_trash,
            toggle_switch(
                ui,
                app.config.viewer.confirm_delete_to_trash,
                Some(Message::ToggleConfirmDeleteToTrash),
            ),
        )],
    );

    let rows: Vec<Element<'a, Message>> = ordered_tool_actions(layout)
        .into_iter()
        .map(|tool| view_action_matrix_row(app, ui, tool))
        .collect();

    let matrix_group = settings_group(
        ui,
        Some(t!("settings.group_actions_matrix").into_owned()),
        rows,
    );

    column![
        view_page_header(app, ui),
        edit_panel_group,
        file_actions_group,
        view_floating_toolbar_group(app, &def, ui),
        text(t!("matrix.drag_hint").into_owned())
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_muted.to_iced()),
        matrix_group,
    ]
    .spacing(ui.tokens.spacing.lg)
    .width(Length::Fill)
    .into()
}

fn view_percent_slider<'a>(
    ui: &UiTheme,
    value: u8,
    on_change: fn(u8) -> Message,
) -> Element<'a, Message> {
    row![
        container(ui_slider(ui, 1u8..=100u8, value, 1u8, on_change))
            .width(Length::Fixed(ui.tokens.scaled(160.0))),
        text(format!("{value}%"))
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.tabular)
            .color(ui.palette.text_secondary.to_iced())
            .width(Length::Fixed(ui.tokens.scaled(42.0)))
            .align_x(Horizontal::Right),
    ]
    .spacing(ui.tokens.spacing.sm)
    .align_y(Vertical::Center)
    .into()
}

fn view_compression_doc_to_images_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let resizer = &app.config.resizer;
    let export_dpi_input = row![
        text_field(
            ui,
            "200",
            &app.settings_pdf_export_dpi,
            Length::Fixed(ui.tokens.scaled(74.0)),
            ui.tokens.fonts.tabular,
            Message::SetResizerPdfExportDpi,
        ),
        text("DPI")
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_muted.to_iced()),
    ]
    .spacing(ui.tokens.spacing.xs)
    .align_y(Vertical::Center);
    settings_group(
        ui,
        Some(t!("settings.group_doc_to_images").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::Sliders),
                t!("settings.export_pdf_dpi"),
                Some(t!("settings.export_pdf_dpi_desc").into_owned()),
                resizer.pdf_export_dpi != def.resizer.pdf_export_dpi,
                export_dpi_input,
            ),
            setting_row_item(
                ui,
                Some(IconName::FolderOpen),
                t!("settings.pdf_multipage_folder"),
                Some(t!("settings.pdf_multipage_folder_desc").into_owned()),
                resizer.pdf_multipage_folder != def.resizer.pdf_multipage_folder,
                toggle_switch(
                    ui,
                    resizer.pdf_multipage_folder,
                    Some(Message::ToggleResizerPdfMultipageFolder),
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::Trash),
                t!("settings.delete_pdf_originals"),
                Some(t!("settings.delete_pdf_originals_desc").into_owned()),
                resizer.delete_pdf_originals != def.resizer.delete_pdf_originals,
                toggle_switch(
                    ui,
                    resizer.delete_pdf_originals,
                    Some(Message::ToggleResizerDeletePdfOriginals),
                ),
            ),
        ],
    )
}

fn view_compression_images_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let resizer = &app.config.resizer;
    let fmt_opts = [
        SegmentedOption::new(ResizerFormat::Jpg, "JPG"),
        SegmentedOption::new(ResizerFormat::Png, "PNG"),
        SegmentedOption::new(ResizerFormat::Webp, "WebP"),
        SegmentedOption::new(ResizerFormat::Avif, "AVIF"),
    ];
    let mode_opts = [
        SegmentedOption::new(ResizerResizeMode::Width, t!("edit.resize_by_width"))
            .with_icon(IconName::ArrowsHorizontal),
        SegmentedOption::new(ResizerResizeMode::Height, t!("edit.resize_by_height"))
            .with_icon(IconName::ArrowsVertical),
    ];
    let size_control = row![
        text_field(
            ui,
            "1024",
            &app.settings_resizer_width,
            Length::Fixed(ui.tokens.scaled(88.0)),
            ui.tokens.fonts.tabular,
            Message::SetResizerTargetWidth,
        ),
        text(t!("edit.unit_px").into_owned())
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_muted.to_iced()),
    ]
    .spacing(ui.tokens.spacing.xs)
    .align_y(Vertical::Center);

    let quality_control = view_percent_slider(ui, resizer.quality, Message::SetResizerQuality);

    let rows = vec![
        setting_row_item(
            ui,
            Some(IconName::Image),
            t!("settings.compress_format"),
            Some(t!("settings.compress_format_desc").into_owned()),
            resizer.format != def.resizer.format,
            segmented_control(ui, &fmt_opts, &resizer.format, Message::SetResizerFormat),
        ),
        setting_row_item(
            ui,
            Some(IconName::Resize),
            t!("settings.compress_resize_mode"),
            Some(t!("settings.compress_resize_mode_desc").into_owned()),
            resizer.resize_mode != def.resizer.resize_mode,
            segmented_control(
                ui,
                &mode_opts,
                &resizer.resize_mode,
                Message::SetResizerResizeMode,
            ),
        ),
        setting_row_item(
            ui,
            None,
            t!("settings.compress_target_size"),
            Some(t!("settings.compress_target_size_desc").into_owned()),
            resizer.target_width != def.resizer.target_width,
            size_control,
        ),
        setting_row_item(
            ui,
            Some(IconName::Sliders),
            t!("settings.compress_quality"),
            Some(t!("settings.compress_quality_desc").into_owned()),
            resizer.quality != def.resizer.quality,
            quality_control,
        ),
        setting_row_item(
            ui,
            None,
            t!("edit.resize_no_upscale"),
            Some(t!("settings.compress_no_upscale_desc").into_owned()),
            resizer.no_upscale != def.resizer.no_upscale,
            toggle_switch(
                ui,
                resizer.no_upscale,
                Some(Message::ToggleResizerNoUpscale),
            ),
        ),
        setting_row_item(
            ui,
            Some(IconName::Save),
            t!("compress.replace_original"),
            Some(t!("settings.compress_replace_desc").into_owned()),
            resizer.delete_originals != def.resizer.delete_originals,
            toggle_switch(
                ui,
                resizer.delete_originals,
                Some(Message::ToggleResizerDeleteOriginals),
            ),
        ),
    ];
    settings_group(
        ui,
        Some(t!("settings.group_compress_images").into_owned()),
        rows,
    )
}

fn view_compression_pdf_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let resizer = &app.config.resizer;
    let dpi_input = row![
        text_field(
            ui,
            "144",
            &app.settings_pdf_dpi,
            Length::Fixed(ui.tokens.scaled(74.0)),
            ui.tokens.fonts.tabular,
            Message::SetResizerPdfDpi,
        ),
        text("DPI")
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_muted.to_iced()),
    ]
    .spacing(ui.tokens.spacing.xs)
    .align_y(Vertical::Center);

    let quality_slider = view_percent_slider(
        ui,
        resizer.pdf_compress_quality,
        Message::SetResizerPdfQuality,
    );

    settings_group(
        ui,
        Some(t!("settings.group_compress_pdf").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::FilePdf),
                t!("settings.compress_pdf_dpi"),
                Some(t!("settings.compress_pdf_dpi_desc").into_owned()),
                resizer.pdf_compress_dpi != def.resizer.pdf_compress_dpi,
                dpi_input,
            ),
            setting_row_item(
                ui,
                Some(IconName::Sliders),
                t!("settings.compress_pdf_quality"),
                Some(t!("settings.compress_pdf_quality_desc").into_owned()),
                resizer.pdf_compress_quality != def.resizer.pdf_compress_quality,
                quality_slider,
            ),
            setting_row_item(
                ui,
                Some(IconName::Save),
                t!("settings.compress_pdf_replace"),
                Some(t!("settings.compress_pdf_replace_desc").into_owned()),
                resizer.pdf_compress_replace != def.resizer.pdf_compress_replace,
                toggle_switch(
                    ui,
                    resizer.pdf_compress_replace,
                    Some(Message::ToggleResizerPdfReplace),
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::FilePdf),
                t!("settings.enable_tiff_to_pdf"),
                Some(t!("settings.enable_tiff_to_pdf_desc").into_owned()),
                resizer.enable_tiff_to_pdf != def.resizer.enable_tiff_to_pdf,
                toggle_switch(
                    ui,
                    resizer.enable_tiff_to_pdf,
                    Some(Message::ToggleResizerEnableTiffToPdf),
                ),
            ),
        ],
    )
}

fn view_compression_images_to_pdf_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let resizer = &app.config.resizer;
    settings_group(
        ui,
        Some(t!("settings.group_images_to_pdf").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::FilePdf),
                t!("settings.images_to_pdf_enable"),
                Some(t!("settings.images_to_pdf_enable_desc").into_owned()),
                resizer.enable_images_to_pdf != def.resizer.enable_images_to_pdf,
                toggle_switch(
                    ui,
                    resizer.enable_images_to_pdf,
                    Some(Message::ToggleResizerEnableImagesToPdf),
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::Image),
                t!("settings.images_to_pdf_use_originals"),
                Some(t!("settings.images_to_pdf_use_originals_desc").into_owned()),
                resizer.images_to_pdf_use_originals != def.resizer.images_to_pdf_use_originals,
                toggle_switch(
                    ui,
                    resizer.images_to_pdf_use_originals,
                    Some(Message::ToggleResizerImagesToPdfUseOriginals),
                ),
            ),
        ],
    )
}

fn view_compression_docs_to_pdf_stub_group<'a>(ui: &UiTheme) -> Element<'a, Message> {
    let badge_bg = ui.palette.surface_sunken.to_iced();
    let badge_border = ui.palette.border.to_iced();
    let badge_radius = ui.tokens.radius.sm;
    let badge = container(
        text(t!("settings.planned_badge_v091").into_owned())
            .size(ui.tokens.text.micro)
            .font(ui.tokens.fonts.mono)
            .color(ui.palette.text_muted.to_iced()),
    )
    .padding(Padding::from([2.0, 7.0]))
    .style(move |_| container::Style {
        background: Some(Background::Color(badge_bg)),
        border: Border {
            color: badge_border,
            width: 1.0,
            radius: badge_radius.into(),
        },
        ..container::Style::default()
    });
    let control = row![badge, toggle_switch(ui, false, None)]
        .spacing(ui.tokens.spacing.sm)
        .align_y(Vertical::Center);
    settings_group(
        ui,
        Some(t!("settings.group_docs_to_pdf").into_owned()),
        vec![setting_row_item(
            ui,
            Some(IconName::FilePdf),
            t!("settings.docs_to_pdf_planned"),
            Some(t!("settings.docs_to_pdf_planned_desc").into_owned()),
            false,
            control,
        )],
    )
}

#[must_use]
pub fn view_compression_section<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let def = KadrjConfig::default();
    let changed = changed_count_for_tab(&app.config, SettingsTab::Compression);
    let reset_group = settings_group(
        ui,
        None,
        vec![setting_row_item(
            ui,
            Some(IconName::Refresh),
            t!("settings.compress_reset"),
            Some(t!("settings.compress_reset_desc").into_owned()),
            false,
            action_button(
                ui,
                t!("settings.compress_reset_btn"),
                Some(IconName::Refresh),
                ButtonTone::Secondary,
                (changed > 0).then_some(Message::ResetSettingsTab(SettingsTab::Compression)),
            ),
        )],
    );
    column![
        view_page_header(app, ui),
        view_compression_images_group(app, &def, ui),
        view_compression_images_to_pdf_group(app, &def, ui),
        view_compression_pdf_group(app, &def, ui),
        view_compression_doc_to_images_group(app, &def, ui),
        view_compression_docs_to_pdf_stub_group(ui),
        reset_group,
    ]
    .spacing(ui.tokens.spacing.lg)
    .width(Length::Fill)
    .into()
}
