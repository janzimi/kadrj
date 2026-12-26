//! Adaptive unified resize & live compression panel (`Right` sidebar, `Bottom`/`Top` bars)
//! with real-time file size estimate, live visual preview comparison, exact `W × H` controls,
//! `EditHistory` apply, atomic save, and Explorer menu preset pinning.

use std::ops::RangeInclusive;

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{
    Column, Row, Slider, Space, button, column, container, opaque, row, scrollable, slider, text,
};
use iced::{Background, Border, Color, Element, Length, Padding, Shadow};
use kadrj_platform::EditPanelPosition;
use kadrj_resizer::{MessageLocale, OutputFormat};
use kadrj_ui::{
    ButtonTone, DropdownOption, IconName, SegmentedOption, TooltipPosition, UiTheme, action_button,
    dropdown, hairline_h, hairline_v, icon, icon_button, segmented_control, text_field,
    toggle_switch, toolbar_separator, ui_tooltip,
};
use kadrj_viewer::{
    ActionId, ResizePreset, ResizePresetAxis, ResizeUnits, format_bytes_compact,
    format_delta_label, format_delta_percent,
};
use rust_i18n::t;

use crate::app::{KadrjApp, Message};
use crate::compress_flow::{CompressPanelState, resizer_locale};
use crate::overlays::{PanelShadowKind, ui_panel_shadow};
use crate::pdf_compress_panel::{
    view_pdf_compress_panel, view_tiff_mode_switcher, view_tiff_pdf_bar,
    view_tiff_pdf_sidebar_body, view_tiff_pdf_sidebar_footer, view_tiff_pdf_summary_card,
};
use crate::pdf_export_panel::view_pdf_export_panel;

const COMPRESS_SIDEBAR_WIDTH: f32 = 274.0;
const COMPRESS_BAR_INFO_WIDTH: f32 = 236.0;
const COMPRESS_BAR_STACK_WIDTH: f32 = 1080.0;
const COMPRESS_BAR_NARROW_WIDTH: f32 = 920.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SizePresetChoice {
    Original,
    Preset(ResizePreset),
    Custom,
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

fn pin_os_menu_tip() -> String {
    #[cfg(windows)]
    {
        t!("compress.pin_explorer_tip").into_owned()
    }
    #[cfg(not(windows))]
    {
        t!("compress.pin_dolphin_tip").into_owned()
    }
}

pub(crate) fn compress_slider<'a, T, F>(
    ui: &UiTheme,
    range: RangeInclusive<T>,
    value: T,
    step: T,
    on_change: F,
    on_release: Message,
) -> Element<'a, Message>
where
    T: Copy + From<u8> + PartialOrd + 'a,
    f64: From<T>,
    F: Fn(T) -> Message + 'a,
    Slider<'a, T, Message>: Into<Element<'a, Message>>,
{
    let pal = ui.palette;
    let rail_width = ui.tokens.scaled(4.0);
    let rail_radius = ui.tokens.radius.pill;
    let handle_radius = ui.tokens.scaled(7.0);
    let border_width = ui.tokens.control.border_width;
    let focus_width = ui.tokens.control.focus_ring_width;

    slider(range, value, on_change)
        .step(step)
        .on_release(on_release)
        .width(Length::Fill)
        .style(move |_theme, status| {
            let (handle_bg, handle_border_width) = match status {
                slider::Status::Active => (pal.accent, border_width),
                slider::Status::Hovered => (pal.accent_hover, focus_width),
                slider::Status::Dragged => (pal.accent_pressed, focus_width),
            };
            slider::Style {
                rail: slider::Rail {
                    backgrounds: (
                        Background::Color(pal.accent.to_iced()),
                        Background::Color(pal.surface_sunken.to_iced()),
                    ),
                    width: rail_width,
                    border: Border {
                        color: pal.border.to_iced(),
                        width: border_width,
                        radius: rail_radius.into(),
                    },
                },
                handle: slider::Handle {
                    shape: slider::HandleShape::Circle {
                        radius: handle_radius,
                    },
                    background: Background::Color(handle_bg.to_iced()),
                    border_width: handle_border_width,
                    border_color: pal.accent_text.to_iced(),
                },
            }
        })
        .into()
}

fn section_label<'a>(ui: &UiTheme, label: impl Into<String>) -> Element<'a, Message> {
    text(label.into())
        .size(ui.tokens.text.micro)
        .font(ui.tokens.fonts.semibold)
        .color(ui.palette.text_muted.to_iced())
        .into()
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

fn labeled_toggle_row<'a>(
    ui: &UiTheme,
    label: impl Into<String>,
    checked: bool,
    msg: Option<Message>,
) -> Element<'a, Message> {
    let fg = if msg.is_some() {
        ui.palette.text_primary.to_iced()
    } else {
        ui.palette.text_muted.to_iced()
    };
    row![
        text(label.into()).size(ui.tokens.text.caption).color(fg),
        Space::new().width(Length::Fill),
        toggle_switch(ui, checked, msg),
    ]
    .align_y(Vertical::Center)
    .into()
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

fn estimate_summary_text(
    panel: &CompressPanelState,
    locale: MessageLocale,
) -> (String, Option<i32>, bool) {
    if let Some(err) = &panel.estimate_error {
        return (err.clone(), None, true);
    }
    if panel.estimating {
        return (t!("compress.estimating").into_owned(), None, false);
    }
    if !panel.user_interacted {
        return (t!("compress.not_applied").into_owned(), None, false);
    }
    let Some((_, encoded)) = &panel.cached_encoded else {
        return ("—".to_string(), None, false);
    };
    let after_str = format_bytes_compact(encoded.byte_len(), locale);
    let delta_pct = panel
        .session
        .original_bytes()
        .and_then(|orig| format_delta_percent(orig, encoded.byte_len()));
    let delta_lbl = panel
        .session
        .original_bytes()
        .and_then(|orig| format_delta_label(orig, encoded.byte_len()));
    let label = match delta_lbl {
        Some(delta) => format!("~{after_str} ({delta})"),
        None => format!("~{after_str}"),
    };
    (label, delta_pct, false)
}

fn estimate_value_color(
    ui: &UiTheme,
    delta_pct: Option<i32>,
    is_error: bool,
    interacted: bool,
) -> Color {
    if is_error {
        return ui.palette.danger.to_iced();
    }
    if !interacted {
        return ui.palette.text_muted.to_iced();
    }
    match delta_pct {
        Some(pct) if pct < 0 => ui.palette.success.to_iced(),
        Some(pct) if pct > 0 => ui.palette.danger.to_iced(),
        _ => ui.palette.text_primary.to_iced(),
    }
}

pub(crate) fn compare_toggle_button<'a>(
    ui: &UiTheme,
    active: bool,
    on_press: Option<Message>,
    full_width: bool,
) -> Element<'a, Message> {
    let enabled = on_press.is_some();
    let accent_border = ui.palette.accent_border.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.18);
    let hover_bg = ui.palette.surface_hover.to_iced();
    let border_idle = ui.palette.border.to_iced();
    let fg = if !enabled {
        ui.palette.text_muted.to_iced_alpha(0.55)
    } else if active {
        ui.palette.accent_fg.to_iced()
    } else {
        ui.palette.text_primary.to_iced()
    };
    let radius = ui.tokens.radius.sm;
    let label = if full_width {
        t!("compress.compare_original").into_owned()
    } else {
        t!("compress.compare_badge").into_owned()
    };
    let label_row = row![
        icon(IconName::Image, ui.tokens.scaled(13.0), fg),
        text(label)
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
        .on_press_maybe(on_press)
        .style(move |_, status| {
            let hovered =
                enabled && matches!(status, button::Status::Hovered | button::Status::Pressed);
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
    ui_tooltip(ui, btn, t!("compress.compare_tip"), TooltipPosition::Top)
}

fn view_estimate_card<'a>(
    ui: &UiTheme,
    panel: &CompressPanelState,
    locale: MessageLocale,
) -> Element<'a, Message> {
    let bg = ui.palette.surface_sunken.to_iced();
    let border_col = ui.palette.border.to_iced();
    let radius = ui.tokens.radius.sm;
    let src_dims = panel.session.source_size();
    let out_dims = panel.session.output_dimensions();
    let dims_changed = src_dims != out_dims;
    let (est_label, delta_pct, is_error) = estimate_summary_text(panel, locale);
    let est_color = estimate_value_color(ui, delta_pct, is_error, panel.user_interacted);

    let mut rows = Column::new().spacing(5).push(
        row![
            section_label(ui, t!("edit.output_size")),
            Space::new().width(Length::Fill),
            text(format!("{} × {} px", out_dims.0, out_dims.1))
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.tabular)
                .color(if dims_changed {
                    ui.palette.accent_fg.to_iced()
                } else {
                    ui.palette.text_primary.to_iced()
                }),
        ]
        .align_y(Vertical::Center),
    );

    if let Some(orig_bytes) = panel.session.original_bytes() {
        rows = rows.push(
            row![
                section_label(ui, t!("compress.original_size")),
                Space::new().width(Length::Fill),
                text(format_bytes_compact(orig_bytes, locale))
                    .size(ui.tokens.text.caption)
                    .font(ui.tokens.fonts.tabular)
                    .color(ui.palette.text_muted.to_iced()),
            ]
            .align_y(Vertical::Center),
        );
    }

    rows = rows.push(
        row![
            section_label(ui, t!("compress.result_size")),
            Space::new().width(Length::Fill),
            text(est_label)
                .size(ui.tokens.text.caption)
                .font(if !is_error && panel.user_interacted {
                    ui.tokens.fonts.semibold
                } else {
                    ui.tokens.fonts.regular
                })
                .color(est_color),
        ]
        .align_y(Vertical::Center),
    );

    let card = container(rows)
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
        });
    let can_compare = panel.user_interacted && panel.preview_handle.is_some();
    column![
        card,
        compare_toggle_button(
            ui,
            panel.compare_original,
            can_compare.then_some(Message::CompressToggleCompareOriginal),
            true,
        ),
    ]
    .spacing(6)
    .into()
}

fn view_axis_switcher<'a>(ui: &UiTheme, active_axis: ResizePresetAxis) -> Element<'a, Message> {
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
            .on_press(Message::CompressSetPresetAxis(axis))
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

fn size_preset_options_and_active(
    panel: &CompressPanelState,
) -> (Vec<DropdownOption<SizePresetChoice>>, SizePresetChoice) {
    let (orig_w, orig_h) = panel.session.source_size();
    let (out_w, out_h) = panel.session.output_dimensions();
    let axis = panel.session.preset_axis();
    let active_side_px = match axis {
        ResizePresetAxis::Width => out_w,
        ResizePresetAxis::Height => out_h,
    };
    let (disp_w, disp_h) = panel.session.display_values();
    let active_side_mm = match axis {
        ResizePresetAxis::Width => disp_w,
        ResizePresetAxis::Height => disp_h,
    };
    let side_presets = if panel.session.units() == ResizeUnits::Millimeters {
        ResizePreset::MM_PRESETS
    } else {
        ResizePreset::PX_PRESETS
    };

    let mut opts = Vec::with_capacity(1 + ResizePreset::PERCENT_PRESETS.len() + side_presets.len());
    opts.push(DropdownOption::new(
        SizePresetChoice::Original,
        t!("compress.preset_original"),
    ));
    for &preset in ResizePreset::PERCENT_PRESETS {
        opts.push(DropdownOption::new(
            SizePresetChoice::Preset(preset),
            resize_preset_label(preset),
        ));
    }
    for &preset in side_presets {
        if panel.session.is_preset_available(preset) {
            opts.push(DropdownOption::new(
                SizePresetChoice::Preset(preset),
                resize_preset_label(preset),
            ));
        }
    }

    let selected = if !panel.session.has_size_change() {
        SizePresetChoice::Original
    } else if let Some(&matched) = side_presets.iter().find(|&&preset| {
        panel.session.is_preset_available(preset)
            && (preset.px_value() == Some(active_side_px)
                || (panel.session.units() == ResizeUnits::Millimeters
                    && preset
                        .mm_value()
                        .is_some_and(|mm| (active_side_mm - mm).abs() < 0.25)))
    }) {
        SizePresetChoice::Preset(matched)
    } else if let Some(&matched) = ResizePreset::PERCENT_PRESETS.iter().find(|&&preset| {
        preset.percent_value().is_some_and(|pct| {
            let rw = (f64::from(out_w) / f64::from(orig_w.max(1))) * 100.0;
            let rh = (f64::from(out_h) / f64::from(orig_h.max(1))) * 100.0;
            (rw - pct).abs() < 0.6 && (rh - pct).abs() < 0.6
        })
    }) {
        SizePresetChoice::Preset(matched)
    } else {
        opts.push(DropdownOption::new(
            SizePresetChoice::Custom,
            format!(
                "{} ({active_side_px} {})",
                t!("compress.preset_custom"),
                t!("edit.unit_px")
            ),
        ));
        SizePresetChoice::Custom
    };

    (opts, selected)
}

const fn size_preset_message(choice: SizePresetChoice) -> Message {
    match choice {
        SizePresetChoice::Original => Message::CompressApplyPreset(None),
        SizePresetChoice::Preset(preset) => Message::CompressApplyPreset(Some(preset)),
        SizePresetChoice::Custom => Message::CompressSliderReleased,
    }
}

fn size_slider_params(panel: &CompressPanelState) -> Option<(u32, u32, u32, u32)> {
    let (orig_w, orig_h) = panel.session.source_size();
    let (out_w, out_h) = panel.session.output_dimensions();
    let (max_side, cur_side) = match panel.session.preset_axis() {
        ResizePresetAxis::Width => (orig_w, out_w),
        ResizePresetAxis::Height => (orig_h, out_h),
    };
    let min_side = max_side.clamp(1, 16);
    if max_side <= min_side {
        return None;
    }
    let clamped = cur_side.clamp(min_side, max_side);
    let pct = ((f64::from(cur_side) / f64::from(max_side.max(1))) * 100.0)
        .round()
        .max(1.0) as u32;
    Some((min_side, max_side, clamped, pct))
}

fn view_size_section<'a>(ui: &UiTheme, panel: &CompressPanelState) -> Element<'a, Message> {
    let unit_opts = [
        SegmentedOption::new(ResizeUnits::Pixels, t!("edit.unit_px")),
        SegmentedOption::new(ResizeUnits::Millimeters, t!("edit.unit_mm")),
        SegmentedOption::new(ResizeUnits::Percent, "%"),
    ];
    let active_units = panel.session.units();
    let (preset_opts, selected_preset) = size_preset_options_and_active(panel);

    let mut col = column![
        row![
            text_field(
                ui,
                "W",
                &panel.width_text,
                Length::FillPortion(1),
                ui.tokens.fonts.tabular,
                Message::CompressWidthChanged,
            ),
            text("×")
                .size(ui.tokens.text.body)
                .color(ui.palette.text_muted.to_iced()),
            text_field(
                ui,
                "H",
                &panel.height_text,
                Length::FillPortion(1),
                ui.tokens.fonts.tabular,
                Message::CompressHeightChanged,
            ),
        ]
        .spacing(6)
        .align_y(Vertical::Center),
        view_axis_switcher(ui, panel.session.preset_axis()),
        dropdown(
            ui,
            preset_opts,
            Some(&selected_preset),
            Length::Fill,
            size_preset_message,
        ),
    ]
    .spacing(8);

    if let Some((min_side, max_side, slider_val, pct)) = size_slider_params(panel) {
        col = col.push(
            row![
                compress_slider(
                    ui,
                    min_side..=max_side,
                    slider_val,
                    1u32,
                    Message::CompressSetSizeSlider,
                    Message::CompressSliderReleased,
                ),
                text(format!("{pct}%"))
                    .size(ui.tokens.text.caption)
                    .font(ui.tokens.fonts.tabular)
                    .color(ui.palette.text_secondary.to_iced()),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
        );
    }

    let body: Element<'a, Message> = col
        .push(labeled_toggle_row(
            ui,
            t!("edit.resize_lock"),
            panel.session.lock_aspect(),
            Some(Message::CompressToggleLockAspect),
        ))
        .push(labeled_toggle_row(
            ui,
            t!("edit.resize_no_upscale"),
            panel.session.no_upscale(),
            Some(Message::CompressToggleNoUpscale),
        ))
        .into();

    section_card(
        ui,
        IconName::Resize,
        t!("edit.size"),
        Some(segmented_control(
            ui,
            &unit_opts,
            &active_units,
            Message::CompressSetUnits,
        )),
        body,
    )
}

fn view_compress_section<'a>(
    ui: &UiTheme,
    panel: &CompressPanelState,
    show_hints: bool,
) -> Element<'a, Message> {
    let fmt_opts = [
        SegmentedOption::new(OutputFormat::Jpg, "JPG"),
        SegmentedOption::new(OutputFormat::Png, "PNG"),
        SegmentedOption::new(OutputFormat::Webp, "WebP"),
        SegmentedOption::new(OutputFormat::Avif, "AVIF"),
    ];
    let active_fmt = panel.session.format();
    let quality = panel.session.quality();

    let quality_section: Element<'a, Message> = if panel.session.supports_quality() {
        column![
            row![
                section_label(ui, t!("compress.quality")),
                Space::new().width(Length::Fill),
                text(format!("{quality}%"))
                    .size(ui.tokens.text.caption)
                    .font(ui.tokens.fonts.tabular)
                    .color(ui.palette.text_primary.to_iced()),
            ]
            .align_y(Vertical::Center),
            compress_slider(
                ui,
                1u8..=100u8,
                quality,
                1u8,
                Message::CompressSetQuality,
                Message::CompressSliderReleased,
            ),
        ]
        .spacing(6)
        .into()
    } else {
        text(t!("compress.lossless_note").into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.text_muted.to_iced())
            .into()
    };

    let badge = if panel.session.is_default() && !panel.user_interacted {
        Some(
            text(t!("compress.default_badge").into_owned())
                .size(ui.tokens.text.micro)
                .color(ui.palette.accent_fg.to_iced())
                .into(),
        )
    } else {
        None
    };
    let body = column![
        segmented_control(ui, &fmt_opts, &active_fmt, Message::CompressSetFormat),
        quality_section,
        hairline_h(ui),
        view_replace_section(ui, panel, show_hints),
    ]
    .spacing(8)
    .into();

    section_card(ui, IconName::Compress, t!("nav.compression"), badge, body)
}

fn view_replace_section<'a>(
    ui: &UiTheme,
    panel: &CompressPanelState,
    show_hints: bool,
) -> Element<'a, Message> {
    if panel.session.can_replace_original() {
        let mut col = column![labeled_toggle_row(
            ui,
            t!("compress.replace_original"),
            panel.session.replace_original(),
            Some(Message::CompressToggleReplaceOriginal),
        )]
        .spacing(6);
        if show_hints && panel.session.replace_original() {
            col = col.push(
                text(t!("compress.replace_hint").into_owned())
                    .size(ui.tokens.text.micro)
                    .color(ui.palette.text_muted.to_iced()),
            );
        }
        return col.into();
    }
    let mut col = column![labeled_toggle_row(
        ui,
        t!("compress.save_next_to"),
        panel.session.save_next_to_source(),
        Some(Message::CompressToggleSaveNextTo),
    )]
    .spacing(6);
    if show_hints {
        col = col.push(
            text(t!("compress.replace_protected").into_owned())
                .size(ui.tokens.text.micro)
                .color(ui.palette.text_muted.to_iced()),
        );
    }
    col.into()
}

fn view_compress_sidebar_body<'a>(
    ui: &UiTheme,
    panel: &CompressPanelState,
    show_hints: bool,
) -> Element<'a, Message> {
    column![
        view_size_section(ui, panel),
        view_compress_section(ui, panel, show_hints),
    ]
    .spacing(10)
    .into()
}

fn save_button_label(panel: &CompressPanelState) -> String {
    if panel.committing {
        t!("compress.saving").into_owned()
    } else if panel.session.replace_original() {
        t!("compress.save_btn").into_owned()
    } else if panel.session.can_replace_original() || panel.session.save_next_to_source() {
        t!("compress.save_copy_btn").into_owned()
    } else {
        t!("file.save_as").into_owned()
    }
}

fn save_footer_button<'a>(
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

fn view_compress_sidebar_footer<'a>(
    ui: &UiTheme,
    panel: &CompressPanelState,
) -> Element<'a, Message> {
    let can_reset = (panel.user_interacted || !panel.session.is_default()) && !panel.committing;
    let can_commit = !panel.committing && panel.estimate_error.is_none();

    let footer_row = row![
        ui_tooltip(
            ui,
            icon_button(
                ui,
                IconName::Refresh,
                ButtonTone::Ghost,
                can_reset.then_some(Message::CompressReset),
            ),
            t!("edit.reset"),
            TooltipPosition::Top,
        ),
        ui_tooltip(
            ui,
            icon_button(
                ui,
                IconName::Pin,
                ButtonTone::Ghost,
                (!panel.committing).then_some(Message::CompressSaveExplorerDefaults),
            ),
            pin_os_menu_tip(),
            TooltipPosition::Top,
        ),
        save_footer_button(
            ui,
            save_button_label(panel),
            can_commit.then_some(Message::CompressCommit),
        ),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    container(footer_row)
        .width(Length::Fill)
        .padding(Padding::from([8.0, 10.0]))
        .into()
}

fn view_compress_sidebar_header<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    title_key: &'static str,
) -> Element<'a, Message> {
    container(
        row![
            icon(
                IconName::Compress,
                ui.tokens.scaled(15.0),
                ui.palette.text_secondary.to_iced(),
            ),
            text(t!(title_key).into_owned())
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.semibold)
                .color(ui.palette.text_primary.to_iced()),
            Space::new().width(Length::Fill),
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
                header_icon_btn(ui, IconName::Close, Some(Message::CompressCancel),),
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
    .align_y(Vertical::Center)
    .into()
}

fn view_compress_sidebar<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    panel: &'a CompressPanelState,
    overlay: bool,
) -> Element<'a, Message> {
    let locale = resizer_locale(app.config.resolved_language());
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
    let title_key = if panel.session.from_edit_flow() {
        "compress.save_and_compress"
    } else {
        "compress.title"
    };
    let header = view_compress_sidebar_header(app, ui, title_key);

    let is_tiff_pdf = panel.is_tiff_pdf();
    let body: Element<'a, Message> = if is_tiff_pdf {
        column![
            view_tiff_mode_switcher(ui, false),
            view_tiff_pdf_sidebar_body(ui, panel),
        ]
        .spacing(10)
        .into()
    } else {
        view_compress_sidebar_body(ui, panel, app.config.show_hints)
    };
    let summary_dock = container(if is_tiff_pdf {
        view_tiff_pdf_summary_card(ui, panel, locale)
    } else {
        view_estimate_card(ui, panel, locale)
    })
    .width(Length::Fill)
    .padding(Padding::from([8.0, 10.0]));
    let footer = if is_tiff_pdf {
        view_tiff_pdf_sidebar_footer(ui, panel)
    } else {
        view_compress_sidebar_footer(ui, panel)
    };
    let panel_box = container(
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
    .width(Length::Fixed(ui.tokens.scaled(COMPRESS_SIDEBAR_WIDTH)))
    .height(Length::Fill)
    .style(move |_| container::Style {
        background: Some(Background::Color(panel_bg)),
        shadow: drawer_shadow,
        ..container::Style::default()
    });

    let wrapped = row![hairline_v(ui), panel_box].height(Length::Fill);
    if overlay {
        opaque(wrapped)
    } else {
        wrapped.into()
    }
}

fn view_bar_size_toggles<'a>(ui: &UiTheme, panel: &'a CompressPanelState) -> Element<'a, Message> {
    row![
        text(t!("edit.resize_lock").into_owned())
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_secondary.to_iced()),
        toggle_switch(
            ui,
            panel.session.lock_aspect(),
            Some(Message::CompressToggleLockAspect),
        ),
        text(t!("edit.resize_no_upscale").into_owned())
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_secondary.to_iced()),
        toggle_switch(
            ui,
            panel.session.no_upscale(),
            Some(Message::CompressToggleNoUpscale),
        ),
    ]
    .spacing(6)
    .align_y(Vertical::Center)
    .into()
}

fn view_bar_size_group<'a>(
    ui: &UiTheme,
    panel: &'a CompressPanelState,
    at_top: bool,
    compact: bool,
) -> Element<'a, Message> {
    let unit_opts = [
        SegmentedOption::new(ResizeUnits::Pixels, t!("edit.unit_px")),
        SegmentedOption::new(ResizeUnits::Millimeters, t!("edit.unit_mm")),
        SegmentedOption::new(ResizeUnits::Percent, "%"),
    ];
    let active_units = panel.session.units();
    let field_w = Length::Fixed(ui.tokens.scaled(64.0));
    let (axis_icon, axis_tip, next_axis) = match panel.session.preset_axis() {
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
    let (preset_opts, selected_preset) = size_preset_options_and_active(panel);
    let mut preset_controls = row![
        ui_tooltip(
            ui,
            icon_button(
                ui,
                axis_icon,
                ButtonTone::Secondary,
                Some(Message::CompressSetPresetAxis(next_axis)),
            ),
            axis_tip,
            tip_pos,
        ),
        dropdown(
            ui,
            preset_opts,
            Some(&selected_preset),
            Length::Fixed(ui.tokens.scaled(124.0)),
            size_preset_message,
        ),
    ]
    .spacing(6)
    .align_y(Vertical::Center);
    if let Some((min_side, max_side, slider_val, _)) = size_slider_params(panel) {
        preset_controls = preset_controls.push(
            container(compress_slider(
                ui,
                min_side..=max_side,
                slider_val,
                1u32,
                Message::CompressSetSizeSlider,
                Message::CompressSliderReleased,
            ))
            .width(Length::Fixed(ui.tokens.scaled(108.0))),
        );
    }

    let primary = row![
        text_field(
            ui,
            "W",
            &panel.width_text,
            field_w,
            ui.tokens.fonts.tabular,
            Message::CompressWidthChanged,
        ),
        text("×")
            .size(ui.tokens.text.body)
            .color(ui.palette.text_muted.to_iced()),
        text_field(
            ui,
            "H",
            &panel.height_text,
            field_w,
            ui.tokens.fonts.tabular,
            Message::CompressHeightChanged,
        ),
        segmented_control(ui, &unit_opts, &active_units, Message::CompressSetUnits),
        toolbar_separator(ui, ui.tokens.scaled(18.0)),
        preset_controls,
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    let toggles = view_bar_size_toggles(ui, panel);
    if compact {
        return column![primary, toggles]
            .spacing(6)
            .align_x(Horizontal::Center)
            .into();
    }
    row![
        primary,
        toolbar_separator(ui, ui.tokens.scaled(18.0)),
        toggles,
    ]
    .spacing(6)
    .align_y(Vertical::Center)
    .into()
}

fn view_bar_compress_group<'a>(
    ui: &UiTheme,
    panel: &'a CompressPanelState,
) -> Element<'a, Message> {
    let fmt_opts = [
        SegmentedOption::new(OutputFormat::Jpg, "JPG"),
        SegmentedOption::new(OutputFormat::Png, "PNG"),
        SegmentedOption::new(OutputFormat::Webp, "WebP"),
        SegmentedOption::new(OutputFormat::Avif, "AVIF"),
    ];
    let active_fmt = panel.session.format();
    let quality = panel.session.quality();

    let mut line = Row::new()
        .spacing(6)
        .align_y(Vertical::Center)
        .push(segmented_control(
            ui,
            &fmt_opts,
            &active_fmt,
            Message::CompressSetFormat,
        ));
    if panel.session.supports_quality() {
        line = line
            .push(
                container(compress_slider(
                    ui,
                    1u8..=100u8,
                    quality,
                    1u8,
                    Message::CompressSetQuality,
                    Message::CompressSliderReleased,
                ))
                .width(Length::Fixed(ui.tokens.scaled(96.0))),
            )
            .push(
                text(format!("{quality}%"))
                    .size(ui.tokens.text.caption)
                    .font(ui.tokens.fonts.tabular)
                    .color(ui.palette.text_primary.to_iced()),
            );
    }
    let can_replace = panel.session.can_replace_original();
    let (toggle_label, toggle_checked, toggle_msg) = if can_replace {
        (
            t!("compress.replace_original").into_owned(),
            panel.session.replace_original(),
            Message::CompressToggleReplaceOriginal,
        )
    } else {
        (
            t!("compress.save_next_to").into_owned(),
            panel.session.save_next_to_source(),
            Message::CompressToggleSaveNextTo,
        )
    };
    line.push(toolbar_separator(ui, ui.tokens.scaled(18.0)))
        .push(
            text(toggle_label)
                .size(ui.tokens.text.caption)
                .color(ui.palette.text_secondary.to_iced()),
        )
        .push(toggle_switch(ui, toggle_checked, Some(toggle_msg)))
        .into()
}

fn view_bar_estimate_group<'a>(
    ui: &UiTheme,
    panel: &'a CompressPanelState,
    locale: MessageLocale,
) -> Element<'a, Message> {
    let bg = ui.palette.surface_sunken.to_iced();
    let border_col = ui.palette.border.to_iced();
    let radius = ui.tokens.radius.md;
    let out_dims = panel.session.output_dimensions();
    let dims_changed = panel.session.source_size() != out_dims;
    let (est_label, delta_pct, is_error) = estimate_summary_text(panel, locale);
    let est_color = estimate_value_color(ui, delta_pct, is_error, panel.user_interacted);
    let status_text = if panel.user_interacted || panel.estimating || is_error {
        est_label
    } else {
        t!("compress.default_badge").into_owned()
    };

    let top_row = row![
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
        compare_toggle_button(
            ui,
            panel.compare_original,
            (panel.user_interacted && panel.preview_handle.is_some())
                .then_some(Message::CompressToggleCompareOriginal),
            false,
        ),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    let est_widget = text(status_text)
        .size(ui.tokens.text.caption)
        .font(if panel.user_interacted && !is_error {
            ui.tokens.fonts.semibold
        } else {
            ui.tokens.fonts.regular
        })
        .wrapping(if is_error {
            text::Wrapping::WordOrGlyph
        } else {
            text::Wrapping::None
        })
        .color(est_color);

    let bottom_row: Element<'a, Message> = if is_error {
        est_widget.into()
    } else if let Some(orig_bytes) = panel.session.original_bytes() {
        row![
            text(format_bytes_compact(orig_bytes, locale))
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.tabular)
                .wrapping(text::Wrapping::None)
                .color(ui.palette.text_muted.to_iced()),
            Space::new().width(Length::Fill),
            est_widget,
        ]
        .spacing(6)
        .align_y(Vertical::Center)
        .into()
    } else {
        est_widget.into()
    };

    container(column![top_row, hairline_h(ui), bottom_row].spacing(6))
        .width(Length::Fixed(ui.tokens.scaled(COMPRESS_BAR_INFO_WIDTH)))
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

fn view_compress_bar_actions<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    panel: &'a CompressPanelState,
    tip_pos: TooltipPosition,
) -> Element<'a, Message> {
    let can_reset = (panel.user_interacted || !panel.session.is_default()) && !panel.committing;
    let can_commit = !panel.committing && panel.estimate_error.is_none();
    row![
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
                can_reset.then_some(Message::CompressReset),
            ),
            t!("edit.reset"),
            tip_pos,
        ),
        ui_tooltip(
            ui,
            icon_button(
                ui,
                IconName::Pin,
                ButtonTone::Ghost,
                (!panel.committing).then_some(Message::CompressSaveExplorerDefaults),
            ),
            pin_os_menu_tip(),
            tip_pos,
        ),
        action_button(
            ui,
            save_button_label(panel),
            Some(IconName::Save),
            ButtonTone::Primary,
            can_commit.then_some(Message::CompressCommit),
        ),
        ui_tooltip(
            ui,
            icon_button(
                ui,
                IconName::Close,
                ButtonTone::Ghost,
                Some(Message::CompressCancel),
            ),
            t!("btn.close"),
            tip_pos,
        ),
    ]
    .spacing(6)
    .align_y(Vertical::Center)
    .into()
}

fn view_compress_bar<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    panel: &'a CompressPanelState,
    at_top: bool,
) -> Element<'a, Message> {
    if panel.is_tiff_pdf() {
        return view_tiff_pdf_bar(app, ui, panel, at_top);
    }
    let locale = resizer_locale(app.config.resolved_language());
    let tip_pos = if at_top {
        TooltipPosition::Bottom
    } else {
        TooltipPosition::Top
    };
    let compact = app.window_size.width < ui.tokens.scaled(COMPRESS_BAR_STACK_WIDTH);
    let narrow = app.window_size.width < ui.tokens.scaled(COMPRESS_BAR_NARROW_WIDTH);
    let size_card = bar_group_card(ui, view_bar_size_group(ui, panel, at_top, compact));
    let compress_card = bar_group_card(ui, view_bar_compress_group(ui, panel));
    let info_card = view_bar_estimate_group(ui, panel, locale);
    let actions = view_compress_bar_actions(app, ui, panel, tip_pos);

    let content: Element<'a, Message> = if narrow {
        column![
            size_card,
            compress_card,
            row![info_card, actions]
                .spacing(8)
                .align_y(Vertical::Center),
        ]
        .spacing(6)
        .align_x(Horizontal::Center)
        .into()
    } else {
        let controls_col: Element<'a, Message> = if compact {
            column![size_card, compress_card, actions]
                .spacing(6)
                .align_x(Horizontal::Left)
                .into()
        } else {
            column![
                size_card,
                row![compress_card, actions]
                    .spacing(6)
                    .align_y(Vertical::Center),
            ]
            .spacing(6)
            .align_x(Horizontal::Left)
            .into()
        };
        row![info_card, controls_col]
            .spacing(8)
            .align_y(Vertical::Center)
            .into()
    };

    let surface_bg = ui.palette.surface.to_iced();
    let shell = container(content)
        .width(Length::Fill)
        .padding(Padding::from([7.0, 12.0]))
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .style(move |_| container::Style {
            background: Some(Background::Color(surface_bg)),
            ..container::Style::default()
        });
    if at_top {
        column![shell, hairline_h(ui)].width(Length::Fill).into()
    } else {
        column![hairline_h(ui), shell].width(Length::Fill).into()
    }
}

#[must_use]
pub fn view_compress_panel<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    overlay: bool,
) -> Option<Element<'a, Message>> {
    if let Some(pdf_export) = app.compress.pdf_export.as_ref() {
        return Some(view_pdf_export_panel(app, ui, pdf_export, overlay));
    }
    if let Some(pdf_panel) = app.compress.pdf_panel.as_ref() {
        return Some(view_pdf_compress_panel(app, ui, pdf_panel, overlay));
    }
    let panel = app.compress.panel.as_ref()?;
    let pos = app.config.ui_layout.edit_panel_position;
    if pos == EditPanelPosition::Right {
        return Some(view_compress_sidebar(app, ui, panel, overlay));
    }
    Some(view_compress_bar(
        app,
        ui,
        panel,
        pos == EditPanelPosition::Top,
    ))
}
