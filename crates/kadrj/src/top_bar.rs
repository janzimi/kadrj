//! Three-zone custom top bar (`~36 px`): left (`☰` inline menu + QAT + tech info),
//! centered filename, right (`Pin` + flush window buttons), full-bar drag backdrop,
//! and exact Win32 hit-test metrics for Aero Snap / Windows 11 Snap Layouts.

use std::path::Path;

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Row, Space, button, column, container, mouse_area, row, stack, text};
use iced::{Background, Border, Color, Element, Length, Padding, mouse, window};
use kadrj_platform::{Win32ChromeMetrics, always_on_top_supported};
use kadrj_ui::{
    IconName, TooltipPosition, UiTheme, hairline_h, icon, toolbar_separator, ui_tooltip,
};
use kadrj_viewer::{ActionId, QatActionId, active_qat_actions};
use rust_i18n::t;

use crate::app::{KadrjApp, Message, PopoverKind};
use crate::overlays::qat_label;

const TOP_BAR_HEIGHT: f32 = 36.0;
const HAMBURGER_BTN_SIZE: f32 = 30.0;
const QAT_BTN_SIZE: f32 = 24.0;
const QAT_DROP_WIDTH: f32 = 18.0;
const PIN_BTN_WIDTH: f32 = 30.0;
const WIN_CTRL_WIDTH: f32 = 46.0;
const WIDE_CENTER_TITLE_MIN_W: f32 = 980.0;
const LINUX_RESIZE_EDGE_PX: f32 = 6.0;
const LINUX_RESIZE_TOP_EDGE_PX: f32 = 5.0;
const LINUX_RESIZE_CORNER_PX: f32 = 10.0;

fn show_custom_window_controls(app: &KadrjApp) -> bool {
    #[cfg(windows)]
    {
        let _ = app;
        true
    }
    #[cfg(not(windows))]
    {
        !app.startup_linux_decorations
    }
}

fn keep_center_title_visible(app: &KadrjApp, ui: &UiTheme) -> bool {
    !app.inline_menu_open || app.window_size.width >= ui.tokens.scaled(WIDE_CENTER_TITLE_MIN_W)
}

#[must_use]
pub fn top_bar_chrome_metrics(app: &KadrjApp, ui: &UiTheme) -> Win32ChromeMetrics {
    let top_bar_height = ui.tokens.scaled(TOP_BAR_HEIGHT);
    let custom_controls = show_custom_window_controls(app);
    let ctrl_w = ui.tokens.scaled(WIN_CTRL_WIDTH);
    let layout = &app.config.ui_layout;
    let show_pin = layout.show_top_pin && always_on_top_supported(app.backend);
    let quick_count = usize::from(show_pin)
        + usize::from(layout.show_top_theme_toggle)
        + usize::from(layout.show_top_accent_cycle);
    let quick_w = if quick_count > 0 {
        (quick_count as f32) * (ui.tokens.scaled(PIN_BTN_WIDTH) + 2.0) + 4.0
    } else {
        0.0
    };
    let controls_total_w = if custom_controls { 3.0 * ctrl_w } else { 0.0 };

    let left_interactive_w = if app.inline_menu_open {
        ui.tokens.scaled(360.0)
    } else {
        let qat_count = active_qat_actions(&app.config.ui_layout).len() as f32;
        4.0 + ui.tokens.scaled(HAMBURGER_BTN_SIZE)
            + qat_count * (ui.tokens.scaled(QAT_BTN_SIZE) + 2.0)
            + ui.tokens.scaled(QAT_DROP_WIDTH)
            + 6.0
    };

    Win32ChromeMetrics {
        top_bar_height,
        left_interactive_w,
        right_interactive_w: controls_total_w + quick_w,
        max_btn_right_offset: if custom_controls { ctrl_w } else { 0.0 },
        max_btn_width: if custom_controls { ctrl_w } else { 0.0 },
        fullscreen: app.fullscreen,
        overlay_active: app.active_popover.is_some()
            || app.settings_open
            || app.pdf_auth.prompt.is_some(),
    }
}

pub(crate) fn qat_icon(action: QatActionId) -> IconName {
    match action {
        QatActionId::Filmstrip => IconName::SidebarLeft,
        QatActionId::Print => IconName::Printer,
        QatActionId::OpenFile => IconName::FolderOpen,
        QatActionId::CopyImage => IconName::Copy,
        QatActionId::Fullscreen => IconName::Fullscreen,
        QatActionId::Properties => IconName::Info,
        QatActionId::Settings => IconName::Settings,
    }
}

fn qat_message(action: QatActionId) -> Message {
    match action {
        QatActionId::Filmstrip => Message::ToggleFilmstrip,
        QatActionId::Print => Message::RunToolAction(kadrj_viewer::ToolActionId::ContactSheet),
        QatActionId::OpenFile => Message::OpenFileDialog,
        QatActionId::CopyImage => Message::TriggerAction(ActionId::CopyImage),
        QatActionId::Fullscreen => Message::ToggleFullscreen,
        QatActionId::Properties => Message::ToggleProperties,
        QatActionId::Settings => Message::OpenSettings,
    }
}

fn bar_icon_button<'a>(
    ui: &UiTheme,
    icon_name: IconName,
    width_px: f32,
    height_px: f32,
    icon_px: f32,
    active: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let accent_fg = ui.palette.accent_fg.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.16);
    let hover_bg = ui.palette.surface_hover.to_iced();
    let fg_normal = ui.palette.text_secondary.to_iced();
    let fg_hover = ui.palette.text_primary.to_iced();
    let radius = ui.tokens.radius.sm;

    button(
        container(icon(
            icon_name,
            icon_px,
            if active { accent_fg } else { fg_normal },
        ))
        .width(Length::Fixed(width_px))
        .height(Length::Fixed(height_px))
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center),
    )
    .padding(0)
    .on_press(on_press)
    .style(move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if active {
            accent_soft
        } else if hovered {
            hover_bg
        } else {
            Color::TRANSPARENT
        };
        let label_color = if active {
            accent_fg
        } else if hovered {
            fg_hover
        } else {
            fg_normal
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: label_color,
            border: Border {
                radius: radius.into(),
                ..Border::default()
            },
            ..button::Style::default()
        }
    })
    .into()
}

fn inline_menu_button<'a>(
    ui: &UiTheme,
    label: impl Into<String>,
    active: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let hover_bg = ui.palette.surface_hover.to_iced();
    let active_bg = ui.palette.surface_pressed.to_iced();
    let text_color = ui.palette.text_primary.to_iced();
    let radius = ui.tokens.radius.sm;

    button(
        text(label.into())
            .size(ui.tokens.text.caption)
            .color(text_color),
    )
    .padding(Padding::from([4.0, 9.0]))
    .on_press(on_press)
    .style(move |_, status| {
        let bg = if active {
            active_bg
        } else if matches!(status, button::Status::Hovered | button::Status::Pressed) {
            hover_bg
        } else {
            Color::TRANSPARENT
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color,
            border: Border {
                radius: radius.into(),
                ..Border::default()
            },
            ..button::Style::default()
        }
    })
    .into()
}

fn win_control_button<'a>(
    ui: &UiTheme,
    icon_name: IconName,
    is_close: bool,
    force_hover: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let hover_fill = if is_close {
        Color::from_rgb8(0xDC, 0x26, 0x26)
    } else {
        ui.palette.surface_hover.to_iced()
    };
    let idle_text = ui.palette.text_secondary.to_iced();
    let active_text = if is_close {
        Color::WHITE
    } else {
        ui.palette.text_primary.to_iced()
    };
    let icon_color = if force_hover { active_text } else { idle_text };

    button(
        container(icon(icon_name, ui.tokens.scaled(18.0), icon_color))
            .width(Length::Fixed(ui.tokens.scaled(WIN_CTRL_WIDTH)))
            .height(Length::Fill)
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
    )
    .padding(0)
    .height(Length::Fill)
    .on_press(on_press)
    .style(move |_, status| {
        let hovered =
            force_hover || matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if hovered {
                hover_fill
            } else {
                Color::TRANSPARENT
            })),
            text_color: if hovered { active_text } else { idle_text },
            ..button::Style::default()
        }
    })
    .into()
}

fn accent_cycle_button<'a>(ui: &UiTheme) -> Element<'a, Message> {
    let dot_fill = ui.palette.accent.to_iced();
    let dot_border = ui.palette.border_strong.to_iced();
    let hover_bg = ui.palette.surface_hover.to_iced();
    let radius = ui.tokens.radius.sm;
    let dot_sz = ui.tokens.scaled(12.0);

    let dot = container(
        Space::new()
            .width(Length::Fixed(dot_sz))
            .height(Length::Fixed(dot_sz)),
    )
    .style(move |_| container::Style {
        background: Some(Background::Color(dot_fill)),
        border: Border {
            color: dot_border,
            width: 1.0,
            radius: (dot_sz / 2.0).into(),
        },
        ..container::Style::default()
    });

    button(
        container(dot)
            .width(Length::Fixed(ui.tokens.scaled(PIN_BTN_WIDTH)))
            .height(Length::Fixed(ui.tokens.scaled(26.0)))
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
    )
    .padding(0)
    .on_press(Message::CycleAccentColor)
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
    })
    .into()
}

fn build_inline_menu_zone<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    hamburger_btn: Element<'a, Message>,
) -> Element<'a, Message> {
    let file_btn = mouse_area(inline_menu_button(
        ui,
        t!("menu.file"),
        app.active_popover == Some(PopoverKind::File),
        Message::OpenTopSubmenu(PopoverKind::File),
    ))
    .on_enter(Message::TopMenuSubHover(Some(PopoverKind::File)));
    let edit_btn = mouse_area(inline_menu_button(
        ui,
        t!("menu.edit"),
        app.active_popover == Some(PopoverKind::Edit),
        Message::OpenTopSubmenu(PopoverKind::Edit),
    ))
    .on_enter(Message::TopMenuSubHover(Some(PopoverKind::Edit)));
    let settings_btn = mouse_area(inline_menu_button(
        ui,
        t!("menu.settings"),
        false,
        Message::OpenSettings,
    ))
    .on_enter(Message::TopMenuSubHover(None));
    let help_btn = mouse_area(inline_menu_button(
        ui,
        t!("menu.help"),
        app.active_popover == Some(PopoverKind::Help),
        Message::OpenTopSubmenu(PopoverKind::Help),
    ))
    .on_enter(Message::TopMenuSubHover(Some(PopoverKind::Help)));

    let menu_box = container(
        row![hamburger_btn, file_btn, edit_btn, settings_btn, help_btn]
            .spacing(2)
            .align_y(Vertical::Center),
    )
    .height(Length::Fill)
    .align_y(Vertical::Center)
    .padding(Padding {
        top: 0.0,
        right: 6.0,
        bottom: 0.0,
        left: 4.0,
    });
    let menu_hover = mouse_area(menu_box)
        .on_enter(Message::TopMenuAreaHover(true))
        .on_exit(Message::TopMenuAreaHover(false));
    if keep_center_title_visible(app, ui) {
        return container(menu_hover)
            .width(Length::FillPortion(1))
            .height(Length::Fill)
            .align_x(Horizontal::Left)
            .align_y(Vertical::Center)
            .into();
    }
    menu_hover.into()
}

fn build_left_zone<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let hamburger_sz = ui.tokens.scaled(HAMBURGER_BTN_SIZE);
    let hamburger_btn = bar_icon_button(
        ui,
        IconName::Menu,
        hamburger_sz,
        hamburger_sz,
        ui.tokens.scaled(18.0),
        app.inline_menu_open,
        Message::ToggleInlineMenu,
    );

    if app.inline_menu_open {
        return build_inline_menu_zone(app, ui, hamburger_btn);
    }

    let hamburger_tip = ui_tooltip(ui, hamburger_btn, t!("tip.menu"), TooltipPosition::Bottom);
    let mut left = Row::new().spacing(2).align_y(Vertical::Center).push(
        mouse_area(hamburger_tip)
            .on_enter(Message::TopMenuTriggerHover(true))
            .on_exit(Message::TopMenuTriggerHover(false)),
    );
    let qat_sz = ui.tokens.scaled(QAT_BTN_SIZE);
    for qat in active_qat_actions(&app.config.ui_layout) {
        let active = (qat == QatActionId::Filmstrip && app.filmstrip_visible)
            || (qat == QatActionId::Properties && app.config.ui_layout.show_properties_panel);
        let btn = bar_icon_button(
            ui,
            qat_icon(qat),
            qat_sz,
            qat_sz,
            ui.tokens.scaled(14.0),
            active,
            qat_message(qat),
        );
        left = left.push(ui_tooltip(ui, btn, qat_label(qat), TooltipPosition::Bottom));
    }

    let qat_drop_open = app.active_popover == Some(PopoverKind::Qat);
    let qat_drop_btn = bar_icon_button(
        ui,
        IconName::ChevronDown,
        ui.tokens.scaled(QAT_DROP_WIDTH),
        ui.tokens.scaled(26.0),
        ui.tokens.scaled(10.0),
        qat_drop_open,
        Message::OpenPopover(PopoverKind::Qat),
    );
    let qat_drop = if qat_drop_open {
        qat_drop_btn
    } else {
        ui_tooltip(
            ui,
            qat_drop_btn,
            t!("tip.qat_configure"),
            TooltipPosition::Bottom,
        )
    };
    left = left.push(qat_drop);

    let tech = app.header_tech_info();
    if !tech.is_empty() && app.window_size.width >= 860.0 {
        left = left.push(toolbar_separator(ui, ui.tokens.scaled(14.0)));
        left = left.push(
            text(tech)
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.tabular)
                .color(ui.palette.text_muted.to_iced()),
        );
    }

    container(left)
        .width(Length::FillPortion(1))
        .height(Length::Fill)
        .align_y(Vertical::Center)
        .padding(Padding {
            top: 0.0,
            right: 4.0,
            bottom: 0.0,
            left: 4.0,
        })
        .into()
}

fn build_right_zone<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let mut right = Row::new()
        .spacing(0)
        .align_y(Vertical::Center)
        .height(Length::Fill);

    let layout = &app.config.ui_layout;
    let show_pin = layout.show_top_pin && always_on_top_supported(app.backend);
    let mut quick_row = Row::new().spacing(2).align_y(Vertical::Center);
    let mut has_quick = false;

    if layout.show_top_accent_cycle {
        quick_row = quick_row.push(ui_tooltip(
            ui,
            accent_cycle_button(ui),
            t!("tip.cycle_accent"),
            TooltipPosition::Bottom,
        ));
        has_quick = true;
    }
    if layout.show_top_theme_toggle {
        let theme_icon = if ui.palette.variant.is_light() {
            IconName::Sun
        } else {
            IconName::Moon
        };
        let theme_btn = bar_icon_button(
            ui,
            theme_icon,
            ui.tokens.scaled(PIN_BTN_WIDTH),
            ui.tokens.scaled(26.0),
            ui.tokens.scaled(14.0),
            false,
            Message::CycleTheme,
        );
        quick_row = quick_row.push(ui_tooltip(
            ui,
            theme_btn,
            t!("tip.cycle_theme"),
            TooltipPosition::Bottom,
        ));
        has_quick = true;
    }
    if show_pin {
        let pin_btn = bar_icon_button(
            ui,
            IconName::Pin,
            ui.tokens.scaled(PIN_BTN_WIDTH),
            ui.tokens.scaled(26.0),
            ui.tokens.scaled(14.0),
            app.config.viewer.always_on_top,
            Message::ToggleAlwaysOnTop,
        );
        quick_row = quick_row.push(ui_tooltip(
            ui,
            pin_btn,
            t!("tip.pin"),
            TooltipPosition::Bottom,
        ));
        has_quick = true;
    }
    if has_quick {
        right = right.push(
            container(quick_row)
                .padding(Padding {
                    top: 0.0,
                    right: 4.0,
                    bottom: 0.0,
                    left: 0.0,
                })
                .align_y(Vertical::Center),
        );
    }

    if show_custom_window_controls(app) {
        let min_btn = win_control_button(
            ui,
            IconName::Minimize,
            false,
            false,
            Message::WindowMinimize,
        );
        let close_btn = win_control_button(ui, IconName::Close, true, false, Message::WindowClose);
        right = right
            .push(ui_tooltip(
                ui,
                min_btn,
                t!("tip.win_minimize"),
                TooltipPosition::Bottom,
            ))
            .push(win_control_button(
                ui,
                IconName::Maximize,
                false,
                app.win_max_hovered,
                Message::WindowToggleMaximize,
            ))
            .push(ui_tooltip(
                ui,
                close_btn,
                t!("tip.win_close"),
                TooltipPosition::Bottom,
            ));
    }

    let mut zone = container(right)
        .height(Length::Fill)
        .align_x(Horizontal::Right)
        .align_y(Vertical::Center);
    if keep_center_title_visible(app, ui) {
        zone = zone.width(Length::FillPortion(1));
    }
    zone.into()
}

pub fn view_top_bar<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let surface_bg = ui.palette.surface.to_iced();
    let bar_height = ui.tokens.scaled(TOP_BAR_HEIGHT);

    let bar_row = if keep_center_title_visible(app, ui) {
        let marker = if app.has_unsaved_edits() { "• " } else { "" };
        let filename = app
            .active_path
            .as_deref()
            .and_then(Path::file_name)
            .map_or_else(
                || t!("app.name").into_owned(),
                |name| name.to_string_lossy().into_owned(),
            );
        let center_title = container(
            text(format!("{marker}{filename}"))
                .size(ui.tokens.text.body)
                .font(ui.tokens.fonts.semibold)
                .color(ui.palette.text_primary.to_iced()),
        )
        .height(Length::Fill)
        .padding(Padding::from([0.0, 10.0]))
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center);

        row![
            build_left_zone(app, ui),
            center_title,
            build_right_zone(app, ui),
        ]
        .width(Length::Fill)
        .height(Length::Fixed(bar_height))
        .align_y(Vertical::Center)
    } else {
        row![
            build_left_zone(app, ui),
            Space::new().width(Length::Fill),
            build_right_zone(app, ui),
        ]
        .width(Length::Fill)
        .height(Length::Fixed(bar_height))
        .align_y(Vertical::Center)
    };

    let drag_backdrop = mouse_area(Space::new().width(Length::Fill).height(Length::Fill))
        .on_press(Message::WindowDrag)
        .on_double_click(Message::WindowToggleMaximize);

    let bar_surface = container(stack![drag_backdrop, bar_row])
        .width(Length::Fill)
        .height(Length::Fixed(bar_height))
        .style(move |_| container::Style {
            background: Some(Background::Color(surface_bg)),
            ..container::Style::default()
        });

    column![bar_surface, hairline_h(ui)]
        .width(Length::Fill)
        .into()
}

fn show_linux_resize_border(app: &KadrjApp) -> bool {
    #[cfg(windows)]
    {
        let _ = app;
        false
    }
    #[cfg(not(windows))]
    {
        !app.startup_linux_decorations && !app.fullscreen && !app.window_maximized
    }
}

fn resize_zone<'a>(
    width: Length,
    height: Length,
    direction: window::Direction,
    cursor: mouse::Interaction,
) -> Element<'a, Message> {
    mouse_area(Space::new().width(width).height(height))
        .interaction(cursor)
        .on_press(Message::WindowDragResize(direction))
        .into()
}

#[must_use]
pub fn view_window_resize_border<'a>(app: &KadrjApp) -> Option<Element<'a, Message>> {
    if !show_linux_resize_border(app) {
        return None;
    }
    let corner = Length::Fixed(LINUX_RESIZE_CORNER_PX);
    let side = Length::Fixed(LINUX_RESIZE_EDGE_PX);
    let top = Length::Fixed(LINUX_RESIZE_TOP_EDGE_PX);

    let top_row = row![
        resize_zone(
            corner,
            top,
            window::Direction::NorthWest,
            mouse::Interaction::ResizingDiagonallyDown,
        ),
        resize_zone(
            Length::Fill,
            top,
            window::Direction::North,
            mouse::Interaction::ResizingVertically,
        ),
        resize_zone(
            corner,
            top,
            window::Direction::NorthEast,
            mouse::Interaction::ResizingDiagonallyUp,
        ),
    ]
    .width(Length::Fill)
    .height(top);

    let mid_row = row![
        resize_zone(
            side,
            Length::Fill,
            window::Direction::West,
            mouse::Interaction::ResizingHorizontally,
        ),
        Space::new().width(Length::Fill).height(Length::Fill),
        resize_zone(
            side,
            Length::Fill,
            window::Direction::East,
            mouse::Interaction::ResizingHorizontally,
        ),
    ]
    .width(Length::Fill)
    .height(Length::Fill);

    let bot_row = row![
        resize_zone(
            corner,
            side,
            window::Direction::SouthWest,
            mouse::Interaction::ResizingDiagonallyUp,
        ),
        resize_zone(
            Length::Fill,
            side,
            window::Direction::South,
            mouse::Interaction::ResizingVertically,
        ),
        resize_zone(
            corner,
            side,
            window::Direction::SouthEast,
            mouse::Interaction::ResizingDiagonallyDown,
        ),
    ]
    .width(Length::Fill)
    .height(side);

    Some(
        column![top_row, mid_row, bot_row]
            .width(Length::Fill)
            .height(Length::Fill)
            .into(),
    )
}
