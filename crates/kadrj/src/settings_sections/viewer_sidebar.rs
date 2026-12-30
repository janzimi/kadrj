//! Viewer and Sidebar settings sections.

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Column, Row, Space, button, column, container, row, text};
use iced::{Background, Border, Color, Element, Length, Padding};
use kadrj_platform::viewer_config::PdfHighlightColor;
use kadrj_platform::{
    DEFAULT_TITLE_TEMPLATE, EdgeNavIconStyle, EdgeNavMode, FilmstripThumbSize, ImageDefaultZoom,
    KadrjConfig, MAX_EDGE_NAV_SIZE_PX, MAX_SIDEBAR_WIDTH_PX, MIN_EDGE_NAV_SIZE_PX,
    MIN_SIDEBAR_WIDTH_PX, PdfDefaultZoom, PdfModeSwitcherStyle, PdfReadingMode, PdfTextSelectMode,
    PdfViewMode, SidebarDefaultTab, SidebarDocAutoOpen, always_on_top_supported,
};
use kadrj_ui::{
    ButtonTone, DropdownOption, IconName, SegmentedOption, TooltipPosition, UiTheme, action_button,
    dropdown, icon, segmented_control, setting_row_item, settings_group, text_field, toggle_switch,
    ui_slider, ui_tooltip,
};
use kadrj_viewer::{
    QatActionId, TitleContext, TitleToken, active_qat_actions, format_title, has_token,
};
use rust_i18n::t;

use crate::app::{KadrjApp, Message};
use crate::settings_view::view_page_header;

use super::with_accent_bar;

fn toggle_chip<'a>(
    ui: &UiTheme,
    label: impl Into<String>,
    active: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let accent_border = ui.palette.accent_border.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.16);
    let hover_bg = ui.palette.surface_hover.to_iced();
    let border_idle = ui.palette.border_strong.to_iced();
    let fg = if active {
        ui.palette.accent_fg.to_iced()
    } else {
        ui.palette.text_secondary.to_iced()
    };
    let radius = ui.tokens.radius.sm;

    let mut content = Row::new().spacing(4).align_y(Vertical::Center);
    if active {
        content = content.push(icon(IconName::Check, ui.tokens.scaled(12.0), fg));
    }
    content = content.push(text(label.into()).size(ui.tokens.text.caption).color(fg));

    button(content)
        .padding(Padding::from([4.0, 9.0]))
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
                    color: if active { accent_border } else { border_idle },
                    width: 1.0,
                    radius: radius.into(),
                },
                ..button::Style::default()
            }
        })
        .into()
}

fn qat_chip_label(qat: QatActionId) -> String {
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

fn token_chip_label(token: TitleToken) -> String {
    let key = match token {
        TitleToken::Filename => "token.filename",
        TitleToken::Counter => "token.counter",
        TitleToken::Index => "token.index",
        TitleToken::Total => "token.total",
        TitleToken::Resolution => "token.resolution",
        TitleToken::Aspect => "token.aspect",
        TitleToken::Size => "token.size",
        TitleToken::Zoom => "token.zoom",
        TitleToken::Page => "token.page",
        TitleToken::Folder => "token.folder",
        TitleToken::Format => "token.format",
    };
    t!(key).into_owned()
}

fn view_qat_block<'a>(app: &'a KadrjApp, def: &KadrjConfig, ui: &UiTheme) -> Element<'a, Message> {
    let active = active_qat_actions(&app.config.ui_layout);
    let mut rows = Column::new().spacing(ui.tokens.spacing.xs);
    for chunk in QatActionId::ALL.chunks(4) {
        let mut line = Row::new().spacing(ui.tokens.spacing.xs);
        for &qat in chunk {
            line = line.push(toggle_chip(
                ui,
                qat_chip_label(qat),
                active.contains(&qat),
                Message::ToggleQat(qat),
            ));
        }
        rows = rows.push(line);
    }

    let block = container(
        column![
            text(t!("qat.title").into_owned())
                .size(ui.tokens.text.body)
                .color(ui.palette.text_primary.to_iced()),
            text(t!("settings.qat_desc").into_owned())
                .size(ui.tokens.text.caption)
                .color(ui.palette.text_muted.to_iced()),
            rows,
        ]
        .spacing(ui.tokens.spacing.sm),
    )
    .width(Length::Fill)
    .padding(ui.tokens.control.row_padding);

    with_accent_bar(
        ui,
        app.config.ui_layout.qat_actions != def.ui_layout.qat_actions,
        block.into(),
    )
}

fn view_title_builder_block<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let tpl = &app.config.viewer.title_template;
    let mut chips = Column::new().spacing(ui.tokens.spacing.xs);
    for chunk in TitleToken::ALL.chunks(4) {
        let mut line = Row::new().spacing(ui.tokens.spacing.xs);
        for &token in chunk {
            line = line.push(toggle_chip(
                ui,
                token_chip_label(token),
                has_token(tpl, token),
                Message::ToggleTitleToken(token),
            ));
        }
        chips = chips.push(line);
    }

    let sample_ctx = TitleContext {
        filename: "ozero_zakat.jpg".to_string(),
        index: Some(2),
        total: Some(15),
        dimensions: Some((3840, 2160)),
        size_bytes: Some(1_572_864),
        zoom_percent: Some(67),
        page: Some((1, 5)),
        folder_name: Some("Photos".to_string()),
        format_label: Some("JPG".to_string()),
    };
    let preview_str = format_title(tpl, &sample_ctx, app.size_units());
    let preview_bg = ui.palette.surface_sunken.to_iced();
    let preview_border = ui.palette.border.to_iced();
    let preview_radius = ui.tokens.radius.sm;

    let input_row = row![
        text_field(
            ui,
            DEFAULT_TITLE_TEMPLATE,
            tpl,
            Length::Fill,
            ui.tokens.fonts.mono,
            Message::SetTitleTemplate,
        ),
        action_button(
            ui,
            t!("settings.title_reset"),
            Some(IconName::Refresh),
            ButtonTone::Secondary,
            (tpl != DEFAULT_TITLE_TEMPLATE).then_some(Message::ResetTitleTemplate),
        ),
    ]
    .spacing(ui.tokens.spacing.sm)
    .align_y(Vertical::Center);

    let preview_box = container(
        row![
            text(format!("{}:", t!("settings.title_preview")))
                .size(ui.tokens.text.caption)
                .color(ui.palette.text_muted.to_iced()),
            text(preview_str)
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.tabular)
                .color(ui.palette.text_primary.to_iced()),
        ]
        .spacing(ui.tokens.spacing.sm)
        .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([6.0, 10.0]))
    .style(move |_| container::Style {
        background: Some(Background::Color(preview_bg)),
        border: Border {
            color: preview_border,
            width: 1.0,
            radius: preview_radius.into(),
        },
        ..container::Style::default()
    });

    let block = container(
        column![
            text(t!("settings.title_template").into_owned())
                .size(ui.tokens.text.body)
                .color(ui.palette.text_primary.to_iced()),
            text(t!("settings.title_template_desc").into_owned())
                .size(ui.tokens.text.caption)
                .color(ui.palette.text_muted.to_iced()),
            chips,
            input_row,
            preview_box,
        ]
        .spacing(ui.tokens.spacing.sm),
    )
    .width(Length::Fill)
    .padding(ui.tokens.control.row_padding);

    with_accent_bar(
        ui,
        app.config.viewer.title_template != def.viewer.title_template,
        block.into(),
    )
}

fn view_top_right_buttons_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let layout = &app.config.ui_layout;
    let mut rows = Vec::new();

    if always_on_top_supported(app.backend) {
        #[cfg(windows)]
        let pin_desc = t!("settings.top_pin_desc_win").into_owned();
        #[cfg(not(windows))]
        let pin_desc = t!("settings.top_pin_desc").into_owned();
        rows.push(setting_row_item(
            ui,
            Some(IconName::Pin),
            t!("settings.top_pin"),
            Some(pin_desc),
            layout.show_top_pin != def.ui_layout.show_top_pin,
            toggle_switch(ui, layout.show_top_pin, Some(Message::ToggleTopPin)),
        ));
    }

    rows.push(setting_row_item(
        ui,
        Some(IconName::Sun),
        t!("settings.top_theme"),
        Some(t!("settings.top_theme_desc").into_owned()),
        layout.show_top_theme_toggle != def.ui_layout.show_top_theme_toggle,
        toggle_switch(
            ui,
            layout.show_top_theme_toggle,
            Some(Message::ToggleTopThemeToggle),
        ),
    ));
    rows.push(setting_row_item(
        ui,
        Some(IconName::Sliders),
        t!("settings.top_accent"),
        Some(t!("settings.top_accent_desc").into_owned()),
        layout.show_top_accent_cycle != def.ui_layout.show_top_accent_cycle,
        toggle_switch(
            ui,
            layout.show_top_accent_cycle,
            Some(Message::ToggleTopAccentCycle),
        ),
    ));

    settings_group(ui, Some(t!("settings.group_top_right").into_owned()), rows)
}

fn view_edge_nav_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let viewer = &app.config.viewer;
    let mode_opts = vec![
        DropdownOption::new(EdgeNavMode::Off, t!("settings.edge_nav_off")),
        DropdownOption::new(EdgeNavMode::Hover, t!("settings.edge_nav_hover")),
        DropdownOption::new(EdgeNavMode::Always, t!("settings.edge_nav_always")),
        DropdownOption::new(
            EdgeNavMode::FullscreenOnly,
            t!("settings.edge_nav_fullscreen"),
        ),
    ];
    let style_opts = [
        SegmentedOption::new(EdgeNavIconStyle::Chevron, t!("settings.edge_style_chevron"))
            .with_icon(IconName::ChevronRight),
        SegmentedOption::new(EdgeNavIconStyle::Arrow, t!("settings.edge_style_arrow"))
            .with_icon(IconName::ArrowRight),
        SegmentedOption::new(
            EdgeNavIconStyle::Triangle,
            t!("settings.edge_style_triangle"),
        )
        .with_icon(IconName::TriangleRight),
        SegmentedOption::new(
            EdgeNavIconStyle::DoubleChevron,
            t!("settings.edge_style_double"),
        )
        .with_icon(IconName::ChevronsRight),
    ];
    let size_px = viewer.edge_nav_size_px;
    let size_control = row![
        container(ui_slider(
            ui,
            MIN_EDGE_NAV_SIZE_PX..=MAX_EDGE_NAV_SIZE_PX,
            size_px,
            4u16,
            Message::SetEdgeNavSize,
        ))
        .width(Length::Fixed(ui.tokens.scaled(160.0))),
        text(format!("{size_px} px"))
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.tabular)
            .color(ui.palette.text_secondary.to_iced())
            .width(Length::Fixed(ui.tokens.scaled(48.0)))
            .align_x(Horizontal::Right),
    ]
    .spacing(ui.tokens.spacing.sm)
    .align_y(Vertical::Center);

    settings_group(
        ui,
        Some(t!("settings.group_edge_nav").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::ChevronRight),
                t!("settings.edge_nav_mode"),
                Some(t!("settings.edge_nav_mode_desc").into_owned()),
                viewer.edge_nav_mode != def.viewer.edge_nav_mode,
                dropdown(
                    ui,
                    mode_opts,
                    Some(&viewer.edge_nav_mode),
                    Length::Fixed(ui.tokens.scaled(220.0)),
                    Message::SetEdgeNavMode,
                ),
            ),
            setting_row_item(
                ui,
                None,
                t!("settings.edge_nav_backdrop"),
                Some(t!("settings.edge_nav_backdrop_desc").into_owned()),
                viewer.edge_nav_backdrop != def.viewer.edge_nav_backdrop,
                toggle_switch(
                    ui,
                    viewer.edge_nav_backdrop,
                    Some(Message::ToggleEdgeNavBackdrop),
                ),
            ),
            setting_row_item(
                ui,
                None,
                t!("settings.edge_nav_shadow"),
                Some(t!("settings.edge_nav_shadow_desc").into_owned()),
                viewer.edge_nav_shadow != def.viewer.edge_nav_shadow,
                toggle_switch(
                    ui,
                    viewer.edge_nav_shadow,
                    Some(Message::ToggleEdgeNavShadow),
                ),
            ),
            setting_row_item(
                ui,
                None,
                t!("settings.edge_nav_style"),
                Some(t!("settings.edge_nav_style_desc").into_owned()),
                viewer.edge_nav_icon_style != def.viewer.edge_nav_icon_style,
                segmented_control(
                    ui,
                    &style_opts,
                    &viewer.edge_nav_icon_style,
                    Message::SetEdgeNavIconStyle,
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::ZoomIn),
                t!("settings.edge_nav_size"),
                Some(t!("settings.edge_nav_size_desc").into_owned()),
                size_px != def.viewer.edge_nav_size_px,
                size_control,
            ),
        ],
    )
}

fn view_default_zoom_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let viewer = &app.config.viewer;
    let img_opts = vec![
        DropdownOption::new(
            ImageDefaultZoom::FitDownscaleOnly,
            t!("settings.img_zoom_fit_downscale"),
        ),
        DropdownOption::new(
            ImageDefaultZoom::FitStretch,
            t!("settings.img_zoom_fit_stretch"),
        ),
        DropdownOption::new(
            ImageDefaultZoom::FitWidth,
            t!("settings.img_zoom_fit_width"),
        ),
        DropdownOption::new(ImageDefaultZoom::Actual100, t!("settings.img_zoom_actual")),
    ];
    let pdf_opts = vec![
        DropdownOption::new(PdfDefaultZoom::FitWindow, t!("settings.pdf_zoom_fit")),
        DropdownOption::new(PdfDefaultZoom::FitWidth, t!("settings.pdf_zoom_fit_width")),
        DropdownOption::new(PdfDefaultZoom::Actual100, t!("settings.pdf_zoom_actual")),
    ];
    let width = Length::Fixed(ui.tokens.scaled(260.0));
    settings_group(
        ui,
        Some(t!("settings.group_default_zoom").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::Image),
                t!("settings.default_image_zoom"),
                Some(t!("settings.default_image_zoom_desc").into_owned()),
                viewer.default_image_zoom != def.viewer.default_image_zoom,
                dropdown(
                    ui,
                    img_opts,
                    Some(&viewer.default_image_zoom),
                    width,
                    Message::SetDefaultImageZoom,
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::FilePdf),
                t!("settings.default_pdf_zoom"),
                Some(t!("settings.default_pdf_zoom_desc").into_owned()),
                viewer.default_pdf_zoom != def.viewer.default_pdf_zoom,
                dropdown(
                    ui,
                    pdf_opts,
                    Some(&viewer.default_pdf_zoom),
                    width,
                    Message::SetDefaultPdfZoom,
                ),
            ),
        ],
    )
}

fn pdf_reading_and_text_rows<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> [Element<'a, Message>; 2] {
    let reading_opts = [
        SegmentedOption::new(PdfReadingMode::Paper, t!("pdf.reading_paper")),
        SegmentedOption::new(PdfReadingMode::Sepia, t!("pdf.reading_sepia")),
        SegmentedOption::new(PdfReadingMode::Night, t!("pdf.reading_night")),
    ];
    let text_opts = [
        SegmentedOption::new(PdfTextSelectMode::AutoOnHover, t!("settings.pdf_text_auto")),
        SegmentedOption::new(
            PdfTextSelectMode::ToggleTool,
            t!("settings.pdf_text_toggle"),
        ),
    ];
    [
        setting_row_item(
            ui,
            Some(IconName::Moon),
            t!("settings.pdf_reading_mode"),
            Some(t!("settings.pdf_reading_mode_desc").into_owned()),
            app.config.viewer.pdf_reading_mode != def.viewer.pdf_reading_mode,
            segmented_control(
                ui,
                &reading_opts,
                &app.config.viewer.pdf_reading_mode,
                Message::SetPdfReadingMode,
            ),
        ),
        setting_row_item(
            ui,
            Some(IconName::Type),
            t!("settings.pdf_text_select_mode"),
            Some(t!("settings.pdf_text_select_mode_desc").into_owned()),
            app.config.viewer.pdf_text_select_mode != def.viewer.pdf_text_select_mode,
            segmented_control(
                ui,
                &text_opts,
                &app.config.viewer.pdf_text_select_mode,
                Message::SetPdfTextSelectMode,
            ),
        ),
    ]
}

fn pdf_highlight_color_preview(ui: &UiTheme, preset: PdfHighlightColor) -> Color {
    match preset {
        PdfHighlightColor::Auto => ui.palette.accent.to_iced(),
        PdfHighlightColor::Subtle => Color::from_rgba(0.56, 0.60, 0.66, 0.72),
        PdfHighlightColor::Sky => Color::from_rgb(0.45, 0.68, 0.92),
        PdfHighlightColor::Mint => Color::from_rgb(0.42, 0.76, 0.62),
        PdfHighlightColor::Sand => Color::from_rgb(0.84, 0.72, 0.42),
        PdfHighlightColor::Peach => Color::from_rgb(0.90, 0.58, 0.48),
        PdfHighlightColor::Lavender => Color::from_rgb(0.68, 0.58, 0.88),
    }
}

const fn pdf_highlight_color_label_key(preset: PdfHighlightColor) -> &'static str {
    match preset {
        PdfHighlightColor::Auto => "pdf.color_auto",
        PdfHighlightColor::Subtle => "pdf.color_subtle",
        PdfHighlightColor::Sky => "pdf.color_sky",
        PdfHighlightColor::Mint => "pdf.color_mint",
        PdfHighlightColor::Sand => "pdf.color_sand",
        PdfHighlightColor::Peach => "pdf.color_peach",
        PdfHighlightColor::Lavender => "pdf.color_lavender",
    }
}

fn pdf_color_swatches<'a>(
    ui: &UiTheme,
    selected: PdfHighlightColor,
    on_pick: fn(PdfHighlightColor) -> Message,
) -> Element<'a, Message> {
    let side = ui.tokens.scaled(22.0);
    let border_active = ui.palette.text_primary.to_iced();
    let border_idle = ui.palette.border_strong.to_iced();
    let check_col = if ui.palette.variant.is_light() {
        Color::from_rgb8(0x16, 0x18, 0x1D)
    } else {
        Color::WHITE
    };
    let mut swatches = Row::new().spacing(6).align_y(Vertical::Center);
    for &preset in PdfHighlightColor::ALL {
        let active = preset == selected;
        let fill = pdf_highlight_color_preview(ui, preset);
        let inner: Element<'a, Message> = if active {
            icon(IconName::Check, ui.tokens.scaled(12.0), check_col).into()
        } else {
            Space::new().into()
        };
        let btn = button(
            container(inner)
                .width(Length::Fixed(side))
                .height(Length::Fixed(side))
                .align_x(Horizontal::Center)
                .align_y(Vertical::Center),
        )
        .padding(0)
        .on_press(on_pick(preset))
        .style(move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: Some(Background::Color(fill)),
                border: Border {
                    color: if active || hovered {
                        border_active
                    } else {
                        border_idle
                    },
                    width: if active { 2.0 } else { 1.0 },
                    radius: (side * 0.5).into(),
                },
                ..button::Style::default()
            }
        });
        swatches = swatches.push(ui_tooltip(
            ui,
            btn,
            t!(pdf_highlight_color_label_key(preset)),
            TooltipPosition::Top,
        ));
    }
    swatches.into()
}

fn view_pdf_settings_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let pdf_opts = vec![
        DropdownOption::new(PdfViewMode::Single, t!("pdf.single")),
        DropdownOption::new(PdfViewMode::Continuous, t!("pdf.continuous")),
        DropdownOption::new(PdfViewMode::Spread, t!("pdf.spread")),
        DropdownOption::new(PdfViewMode::ContinuousSpread, t!("pdf.continuous_spread")),
    ];
    let switcher_opts = vec![
        DropdownOption::new(
            PdfModeSwitcherStyle::DropdownHover,
            t!("settings.pdf_switcher_hover"),
        ),
        DropdownOption::new(
            PdfModeSwitcherStyle::DropdownClick,
            t!("settings.pdf_switcher_click"),
        ),
        DropdownOption::new(
            PdfModeSwitcherStyle::Expanded,
            t!("settings.pdf_switcher_expanded"),
        ),
    ];
    let [reading_row, text_row] = pdf_reading_and_text_rows(app, def, ui);

    settings_group(
        ui,
        Some(t!("settings.group_pdf").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::FilePdf),
                t!("settings.pdf_mode"),
                Some(t!("settings.pdf_mode_desc").into_owned()),
                app.config.viewer.pdf_view_mode != def.viewer.pdf_view_mode,
                dropdown(
                    ui,
                    pdf_opts,
                    Some(&app.config.viewer.pdf_view_mode),
                    Length::Fixed(ui.tokens.scaled(220.0)),
                    Message::SetPdfViewMode,
                ),
            ),
            reading_row,
            text_row,
            setting_row_item(
                ui,
                None,
                t!("settings.pdf_selection_color"),
                Some(t!("settings.pdf_selection_color_desc").into_owned()),
                app.config.viewer.pdf_selection_color != def.viewer.pdf_selection_color,
                pdf_color_swatches(
                    ui,
                    app.config.viewer.pdf_selection_color,
                    Message::SetPdfSelectionColor,
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::LayoutOrientation),
                t!("settings.pdf_mode_switcher"),
                Some(t!("settings.pdf_mode_switcher_desc").into_owned()),
                app.config.viewer.pdf_mode_switcher_style != def.viewer.pdf_mode_switcher_style,
                dropdown(
                    ui,
                    switcher_opts,
                    Some(&app.config.viewer.pdf_mode_switcher_style),
                    Length::Fixed(ui.tokens.scaled(220.0)),
                    Message::SetPdfModeSwitcherStyle,
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::PdfSpread),
                t!("pdf.cover_separate"),
                Some(t!("settings.pdf_cover_desc").into_owned()),
                app.config.viewer.pdf_cover_separate != def.viewer.pdf_cover_separate,
                toggle_switch(
                    ui,
                    app.config.viewer.pdf_cover_separate,
                    Some(Message::TogglePdfCoverSeparate),
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::FilePdf),
                t!("settings.pdf_highlight_page"),
                Some(t!("settings.pdf_highlight_page_desc").into_owned()),
                app.config.viewer.pdf_highlight_current_page
                    != def.viewer.pdf_highlight_current_page,
                toggle_switch(
                    ui,
                    app.config.viewer.pdf_highlight_current_page,
                    Some(Message::TogglePdfHighlightCurrentPage),
                ),
            ),
            setting_row_item(
                ui,
                None,
                t!("settings.pdf_current_page_color"),
                Some(t!("settings.pdf_current_page_color_desc").into_owned()),
                app.config.viewer.pdf_current_page_color != def.viewer.pdf_current_page_color,
                pdf_color_swatches(
                    ui,
                    app.config.viewer.pdf_current_page_color,
                    Message::SetPdfCurrentPageColor,
                ),
            ),
        ],
    )
}

#[must_use]
pub fn view_viewer_section<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let def = KadrjConfig::default();
    let header_group = settings_group(
        ui,
        Some(t!("settings.group_header").into_owned()),
        vec![
            view_qat_block(app, &def, ui),
            view_title_builder_block(app, &def, ui),
        ],
    );

    column![
        view_page_header(app, ui),
        view_default_zoom_group(app, &def, ui),
        header_group,
        view_top_right_buttons_group(app, &def, ui),
        view_edge_nav_group(app, &def, ui),
        view_pdf_settings_group(app, &def, ui),
    ]
    .spacing(ui.tokens.spacing.lg)
    .width(Length::Fill)
    .into()
}

fn view_sidebar_behavior_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let layout = &app.config.ui_layout;
    let tab_opts = [
        SegmentedOption::new(SidebarDefaultTab::Pages, t!("settings.sidebar_tab_pages")),
        SegmentedOption::new(SidebarDefaultTab::Files, t!("settings.sidebar_tab_files")),
    ];
    let mut rows = vec![setting_row_item(
        ui,
        Some(IconName::SidebarLeft),
        t!("settings.sidebar_single_open"),
        Some(t!("settings.sidebar_single_open_desc").into_owned()),
        layout.show_left_filmstrip != def.ui_layout.show_left_filmstrip,
        toggle_switch(
            ui,
            layout.show_left_filmstrip,
            Some(Message::ToggleShowLeftFilmstrip),
        ),
    )];

    if !layout.show_left_filmstrip {
        let doc_auto_opts = vec![
            DropdownOption::new(SidebarDocAutoOpen::Off, t!("settings.sidebar_doc_off")),
            DropdownOption::new(
                SidebarDocAutoOpen::MultipageOnly,
                t!("settings.sidebar_doc_multipage"),
            ),
            DropdownOption::new(
                SidebarDocAutoOpen::AllDocuments,
                t!("settings.sidebar_doc_all"),
            ),
        ];
        rows.push(setting_row_item(
            ui,
            Some(IconName::FilePdf),
            t!("settings.sidebar_doc_auto"),
            Some(t!("settings.sidebar_doc_auto_desc").into_owned()),
            layout.sidebar_doc_auto_open != def.ui_layout.sidebar_doc_auto_open,
            dropdown(
                ui,
                doc_auto_opts,
                Some(&layout.sidebar_doc_auto_open),
                Length::Fixed(ui.tokens.scaled(260.0)),
                Message::SetSidebarDocAutoOpen,
            ),
        ));
    }

    rows.extend([
        setting_row_item(
            ui,
            Some(IconName::Crop),
            t!("settings.sidebar_auto_open_on_edit"),
            Some(t!("settings.sidebar_auto_open_on_edit_desc").into_owned()),
            layout.sidebar_auto_open_on_edit != def.ui_layout.sidebar_auto_open_on_edit,
            toggle_switch(
                ui,
                layout.sidebar_auto_open_on_edit,
                Some(Message::ToggleSidebarAutoOpenOnEdit),
            ),
        ),
        setting_row_item(
            ui,
            None,
            t!("settings.sidebar_multipage_tab"),
            Some(t!("settings.sidebar_multipage_tab_desc").into_owned()),
            layout.sidebar_multipage_tab != def.ui_layout.sidebar_multipage_tab,
            segmented_control(
                ui,
                &tab_opts,
                &layout.sidebar_multipage_tab,
                Message::SetSidebarMultipageTab,
            ),
        ),
        setting_row_item(
            ui,
            Some(IconName::Refresh),
            t!("settings.sidebar_auto_scroll"),
            Some(t!("settings.sidebar_auto_scroll_desc").into_owned()),
            layout.sidebar_auto_scroll != def.ui_layout.sidebar_auto_scroll,
            toggle_switch(
                ui,
                layout.sidebar_auto_scroll,
                Some(Message::ToggleSidebarAutoScroll),
            ),
        ),
        setting_row_item(
            ui,
            Some(IconName::Info),
            t!("settings.sidebar_props_open"),
            Some(t!("settings.sidebar_props_open_desc").into_owned()),
            layout.show_properties_panel != def.ui_layout.show_properties_panel,
            toggle_switch(
                ui,
                layout.show_properties_panel,
                Some(Message::ToggleProperties),
            ),
        ),
    ]);

    settings_group(
        ui,
        Some(t!("settings.group_sidebar_behavior").into_owned()),
        rows,
    )
}

fn view_sidebar_appearance_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let layout = &app.config.ui_layout;
    let width_px = layout.sidebar_width_px;
    let width_control = row![
        container(ui_slider(
            ui,
            MIN_SIDEBAR_WIDTH_PX..=MAX_SIDEBAR_WIDTH_PX,
            width_px,
            4u16,
            Message::SetSidebarWidth,
        ))
        .width(Length::Fixed(ui.tokens.scaled(160.0))),
        text(format!("{width_px} px"))
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.tabular)
            .color(ui.palette.text_secondary.to_iced())
            .width(Length::Fixed(ui.tokens.scaled(48.0)))
            .align_x(Horizontal::Right),
    ]
    .spacing(ui.tokens.spacing.sm)
    .align_y(Vertical::Center);

    let size_opts = [
        SegmentedOption::new(FilmstripThumbSize::Compact, t!("settings.thumb_compact")),
        SegmentedOption::new(FilmstripThumbSize::Standard, t!("settings.thumb_standard")),
        SegmentedOption::new(FilmstripThumbSize::Large, t!("settings.thumb_large")),
    ];

    settings_group(
        ui,
        Some(t!("settings.group_sidebar_appearance").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::Sliders),
                t!("settings.sidebar_width"),
                Some(t!("settings.sidebar_width_desc").into_owned()),
                width_px != def.ui_layout.sidebar_width_px,
                width_control,
            ),
            setting_row_item(
                ui,
                Some(IconName::Image),
                t!("settings.sidebar_thumb_size"),
                Some(t!("settings.sidebar_thumb_size_desc").into_owned()),
                layout.sidebar_thumb_size != def.ui_layout.sidebar_thumb_size,
                segmented_control(
                    ui,
                    &size_opts,
                    &layout.sidebar_thumb_size,
                    Message::SetSidebarThumbSize,
                ),
            ),
            setting_row_item(
                ui,
                None,
                t!("settings.sidebar_show_labels"),
                Some(t!("settings.sidebar_show_labels_desc").into_owned()),
                layout.sidebar_show_labels != def.ui_layout.sidebar_show_labels,
                toggle_switch(
                    ui,
                    layout.sidebar_show_labels,
                    Some(Message::ToggleSidebarShowLabels),
                ),
            ),
        ],
    )
}

#[must_use]
pub fn view_sidebar_section<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let def = KadrjConfig::default();
    column![
        view_page_header(app, ui),
        view_sidebar_behavior_group(app, &def, ui),
        view_sidebar_appearance_group(app, &def, ui),
    ]
    .spacing(ui.tokens.spacing.lg)
    .width(Length::Fill)
    .into()
}
