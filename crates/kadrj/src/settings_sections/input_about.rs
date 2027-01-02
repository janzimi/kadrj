//! Mouse & Keys (Input) and About settings sections.

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Row, Space, column, container, row, text};
use iced::{Background, Border, Element, Length, Padding};
use kadrj_platform::{FullscreenClickNav, KadrjConfig, KeymapPreset, WheelAction};
use kadrj_ui::{
    ButtonTone, DropdownOption, IconName, UiTheme, action_button, card, dropdown, icon,
    setting_row_item, settings_group,
};
use kadrj_viewer::{
    ActionId, Binding, BindingScope, InputMode, InputTrigger, MouseButton, MouseInput, PhysicalKey,
};
use rust_i18n::t;

use crate::app::{KadrjApp, Message};
use crate::settings_view::{total_changed_count, view_page_header};

const URL_GITHUB: &str = "https://github.com/janzimi/kadrj";
const URL_GITVERSE: &str = "https://gitverse.ru/1oblivka/kadrj";
const URL_LICENSES: &str = "https://github.com/janzimi/kadrj/blob/main/THIRD_PARTY_NOTICES.md";

fn wheel_options() -> Vec<DropdownOption<WheelAction>> {
    vec![
        DropdownOption::new(WheelAction::Zoom, t!("settings.wheel_zoom")),
        DropdownOption::new(WheelAction::Navigate, t!("settings.wheel_navigate")),
        DropdownOption::new(WheelAction::Scroll, t!("settings.wheel_scroll")),
    ]
}

fn view_wheel_image_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let viewer = &app.config.viewer;
    let width = Length::Fixed(ui.tokens.scaled(220.0));
    settings_group(
        ui,
        Some(t!("settings.group_wheel_image").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::Image),
                t!("settings.wheel_plain"),
                None,
                viewer.wheel_image != def.viewer.wheel_image,
                dropdown(
                    ui,
                    wheel_options(),
                    Some(&viewer.wheel_image),
                    width,
                    Message::SetWheelImage,
                ),
            ),
            setting_row_item(
                ui,
                None,
                t!("settings.wheel_ctrl"),
                None,
                viewer.ctrl_wheel_image != def.viewer.ctrl_wheel_image,
                dropdown(
                    ui,
                    wheel_options(),
                    Some(&viewer.ctrl_wheel_image),
                    width,
                    Message::SetCtrlWheelImage,
                ),
            ),
        ],
    )
}

fn view_wheel_pdf_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let viewer = &app.config.viewer;
    let width = Length::Fixed(ui.tokens.scaled(220.0));
    settings_group(
        ui,
        Some(t!("settings.group_wheel_pdf").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::FilePdf),
                t!("settings.wheel_plain"),
                None,
                viewer.wheel_pdf != def.viewer.wheel_pdf,
                dropdown(
                    ui,
                    wheel_options(),
                    Some(&viewer.wheel_pdf),
                    width,
                    Message::SetWheelPdf,
                ),
            ),
            setting_row_item(
                ui,
                None,
                t!("settings.wheel_ctrl"),
                None,
                viewer.ctrl_wheel_pdf != def.viewer.ctrl_wheel_pdf,
                dropdown(
                    ui,
                    wheel_options(),
                    Some(&viewer.ctrl_wheel_pdf),
                    width,
                    Message::SetCtrlWheelPdf,
                ),
            ),
        ],
    )
}

fn view_fullscreen_mouse_group<'a>(
    app: &'a KadrjApp,
    def: &KadrjConfig,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let viewer = &app.config.viewer;
    let opts = vec![
        DropdownOption::new(FullscreenClickNav::Off, t!("settings.fs_click_off")),
        DropdownOption::new(
            FullscreenClickNav::ScreenHalves,
            t!("settings.fs_click_halves"),
        ),
        DropdownOption::new(
            FullscreenClickNav::LeftNextRightPrev,
            t!("settings.fs_click_lr"),
        ),
        DropdownOption::new(
            FullscreenClickNav::LeftNextOnly,
            t!("settings.fs_click_left_next"),
        ),
    ];
    settings_group(
        ui,
        Some(t!("settings.group_fs_mouse").into_owned()),
        vec![setting_row_item(
            ui,
            Some(IconName::Fullscreen),
            t!("settings.fs_click_nav"),
            Some(t!("settings.fs_click_nav_desc").into_owned()),
            viewer.fullscreen_click_nav != def.viewer.fullscreen_click_nav,
            dropdown(
                ui,
                opts,
                Some(&viewer.fullscreen_click_nav),
                Length::Fixed(ui.tokens.scaled(260.0)),
                Message::SetFullscreenClickNav,
            ),
        )],
    )
}

const fn action_label_key(action: ActionId) -> &'static str {
    match action {
        ActionId::NextItem => "keyact.next_item",
        ActionId::PrevItem => "keyact.prev_item",
        ActionId::NextFile => "keyact.next_file",
        ActionId::PrevFile => "keyact.prev_file",
        ActionId::FirstItem => "keyact.first_item",
        ActionId::LastItem => "keyact.last_item",
        ActionId::ZoomIn => "keyact.zoom_in",
        ActionId::ZoomOut => "keyact.zoom_out",
        ActionId::ZoomResetFit => "keyact.zoom_reset_fit",
        ActionId::ZoomActual100 => "keyact.zoom_actual_100",
        ActionId::ZoomFitWidth => "keyact.zoom_fit_width",
        ActionId::PanDrag => "keyact.pan_drag",
        ActionId::ScrollUp => "keyact.scroll_up",
        ActionId::ScrollDown => "keyact.scroll_down",
        ActionId::ScrollLeft => "keyact.scroll_left",
        ActionId::ScrollRight => "keyact.scroll_right",
        ActionId::ContextMenu => "keyact.context_menu",
        ActionId::CycleBackdrop => "keyact.cycle_backdrop",
        ActionId::ToggleFilmstrip => "keyact.toggle_filmstrip",
        ActionId::ToggleProperties => "keyact.toggle_properties",
        ActionId::ToggleFullscreen => "keyact.toggle_fullscreen",
        ActionId::ToggleAlwaysOnTop => "keyact.toggle_always_on_top",
        ActionId::ToggleSlideshow => "keyact.toggle_slideshow",
        ActionId::ToggleAnimationPause => "keyact.toggle_animation_pause",
        ActionId::OpenFile => "keyact.open_file",
        ActionId::CopyImage => "keyact.copy_image",
        ActionId::PasteImage => "keyact.paste_image",
        ActionId::Undo => "keyact.undo",
        ActionId::Redo => "keyact.redo",
        ActionId::Save => "keyact.save",
        ActionId::SaveAs => "keyact.save_as",
        ActionId::RotateLeft => "keyact.rot_left",
        ActionId::RotateRight => "keyact.rot_right",
        ActionId::FlipHorizontal => "keyact.flip_h",
        ActionId::FlipVertical => "keyact.flip_v",
        ActionId::OpenCropHorizon => "keyact.crop",
        ActionId::ToggleAnnotate => "keyact.annotate",
        ActionId::OpenCompressResize => "keyact.compress",
        ActionId::Print => "keyact.print",
        ActionId::ToggleBatchMode => "keyact.batch",
        ActionId::PdfSearch => "keyact.pdf_search",
        ActionId::DeleteToTrash => "keyact.delete_to_trash",
        ActionId::OpenSettings => "keyact.open_settings",
        ActionId::EscapeOrExit => "keyact.escape_or_exit",
    }
}

const fn format_mouse_button(btn: MouseButton) -> &'static str {
    match btn {
        MouseButton::Left => "LMB",
        MouseButton::Right => "RMB",
        MouseButton::Middle => "MMB",
        MouseButton::Back => "Back",
        MouseButton::Forward => "Forward",
    }
}

fn format_mouse_input(input: MouseInput) -> String {
    match input {
        MouseInput::Click(btn) => format_mouse_button(btn).to_string(),
        MouseInput::DoubleClick(btn) => format!("2× {}", format_mouse_button(btn)),
        MouseInput::Drag(btn) => format!("Drag {}", format_mouse_button(btn)),
        MouseInput::WheelUp => "Wheel ↑".to_string(),
        MouseInput::WheelDown => "Wheel ↓".to_string(),
        MouseInput::WheelLeft => "Wheel ←".to_string(),
        MouseInput::WheelRight => "Wheel →".to_string(),
        MouseInput::ChordWheelUp(btn) => format!("{} + Wheel ↑", format_mouse_button(btn)),
        MouseInput::ChordWheelDown(btn) => format!("{} + Wheel ↓", format_mouse_button(btn)),
        MouseInput::SpaceLeftDrag => "Space + Drag LMB".to_string(),
    }
}

fn format_physical_key(key: PhysicalKey) -> &'static str {
    match key {
        PhysicalKey::ArrowLeft => "←",
        PhysicalKey::ArrowRight => "→",
        PhysicalKey::ArrowUp => "↑",
        PhysicalKey::ArrowDown => "↓",
        PhysicalKey::Minus => "−",
        PhysicalKey::Equal => "+",
        PhysicalKey::Comma => ",",
        PhysicalKey::Period => ".",
        PhysicalKey::NumpadAdd => "Num +",
        PhysicalKey::NumpadSubtract => "Num −",
        PhysicalKey::Numpad0 => "Num 0",
        other => {
            let raw = other.as_str();
            raw.strip_prefix("Key")
                .or_else(|| raw.strip_prefix("Digit"))
                .unwrap_or(raw)
        }
    }
}

#[must_use]
fn format_binding_display(binding: Binding) -> String {
    let mut out = String::new();
    if binding.modifiers.ctrl {
        out.push_str("Ctrl+");
    }
    if binding.modifiers.shift {
        out.push_str("Shift+");
    }
    if binding.modifiers.alt {
        out.push_str("Alt+");
    }
    match binding.trigger {
        InputTrigger::Key(key) => out.push_str(format_physical_key(key)),
        InputTrigger::Mouse(mouse) => out.push_str(&format_mouse_input(mouse)),
    }
    out
}

fn binding_badge<'a>(ui: &UiTheme, label: String) -> Element<'a, Message> {
    let bg = ui.palette.surface_sunken.to_iced();
    let border_col = ui.palette.border_strong.to_iced();
    let radius = ui.tokens.radius.xs;
    container(
        text(label)
            .size(ui.tokens.text.micro)
            .font(ui.tokens.fonts.mono)
            .color(ui.palette.text_primary.to_iced()),
    )
    .padding(Padding::from([3.0, 7.0]))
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

fn effective_action_bindings(app: &KadrjApp, action: ActionId) -> &[Binding] {
    let ordinary = app.keymap.bindings(BindingScope::Ordinary, action);
    if !ordinary.is_empty() {
        return ordinary;
    }
    if action == ActionId::ToggleSlideshow {
        return app
            .keymap
            .bindings(BindingScope::Contextual(InputMode::Fullscreen), action);
    }
    ordinary
}

fn view_keymap_row<'a>(app: &'a KadrjApp, ui: &UiTheme, action: ActionId) -> Element<'a, Message> {
    let bindings = effective_action_bindings(app, action);
    let badges: Element<'a, Message> = if bindings.is_empty() {
        text(t!("settings.keymap_unbound").into_owned())
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_muted.to_iced())
            .into()
    } else {
        let mut list = Row::new().spacing(ui.tokens.spacing.xs);
        for &binding in bindings {
            list = list.push(binding_badge(ui, format_binding_display(binding)));
        }
        list.into()
    };

    container(
        row![
            text(t!(action_label_key(action)).into_owned())
                .size(ui.tokens.text.body)
                .color(ui.palette.text_primary.to_iced())
                .width(Length::Fill),
            badges,
        ]
        .spacing(ui.tokens.spacing.md)
        .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([ui.tokens.spacing.sm, ui.tokens.spacing.lg]))
    .into()
}

#[must_use]
pub fn view_input_section<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let def = KadrjConfig::default();
    let preset_opts = vec![
        DropdownOption::new(KeymapPreset::Kadrj, t!("settings.preset_kadrj")),
        DropdownOption::new(KeymapPreset::PicView, t!("settings.preset_picview")),
    ];
    let preset_controls = row![
        dropdown(
            ui,
            preset_opts,
            Some(&app.config.keymap.preset),
            Length::Fixed(ui.tokens.scaled(190.0)),
            Message::SetKeymapPreset,
        ),
        action_button(
            ui,
            t!("settings.keymap_reset"),
            Some(IconName::Refresh),
            ButtonTone::Secondary,
            (app.config.keymap != def.keymap).then_some(Message::ResetKeymapDefaults),
        ),
    ]
    .spacing(ui.tokens.spacing.sm)
    .align_y(Vertical::Center);

    let table_header = container(
        row![
            text(t!("settings.keymap_action").into_owned())
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.semibold)
                .color(ui.palette.text_muted.to_iced())
                .width(Length::Fill),
            text(t!("settings.keymap_bindings").into_owned())
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.semibold)
                .color(ui.palette.text_muted.to_iced()),
        ]
        .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([ui.tokens.spacing.sm, ui.tokens.spacing.lg]));

    let mut keymap_rows = vec![
        setting_row_item(
            ui,
            Some(IconName::Monitor),
            t!("settings.keymap_preset"),
            Some(t!("settings.keymap_preset_desc").into_owned()),
            app.config.keymap != def.keymap,
            preset_controls,
        ),
        table_header.into(),
    ];
    for action in ActionId::all() {
        keymap_rows.push(view_keymap_row(app, ui, action));
    }

    column![
        view_page_header(app, ui),
        view_wheel_image_group(app, &def, ui),
        view_wheel_pdf_group(app, &def, ui),
        view_fullscreen_mouse_group(app, &def, ui),
        settings_group(
            ui,
            Some(t!("settings.group_keymap").into_owned()),
            keymap_rows,
        ),
    ]
    .spacing(ui.tokens.spacing.lg)
    .width(Length::Fill)
    .into()
}

fn view_about_hero<'a>(ui: &UiTheme) -> Element<'a, Message> {
    let accent = ui.palette.accent.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.16);
    let badge_side = ui.tokens.scaled(52.0);
    let badge_radius = ui.tokens.radius.lg;
    let app_badge = container(icon(IconName::Image, ui.tokens.scaled(26.0), accent))
        .width(Length::Fixed(badge_side))
        .height(Length::Fixed(badge_side))
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .style(move |_| container::Style {
            background: Some(Background::Color(accent_soft)),
            border: Border {
                color: accent,
                width: 1.0,
                radius: badge_radius.into(),
            },
            ..container::Style::default()
        });

    let version_line = format!(
        "{} {} · AGPL-3.0-only",
        t!("settings.about_version"),
        env!("CARGO_PKG_VERSION"),
    );
    let stack_line = format!(
        "{}: {}",
        t!("settings.about_stack"),
        t!("settings.about_stack_val"),
    );
    let links_row = row![
        action_button(
            ui,
            t!("settings.about_source"),
            None,
            ButtonTone::Secondary,
            Some(Message::OpenExternalUrl(URL_GITHUB)),
        ),
        action_button(
            ui,
            t!("settings.about_gitverse"),
            None,
            ButtonTone::Secondary,
            Some(Message::OpenExternalUrl(URL_GITVERSE)),
        ),
        action_button(
            ui,
            t!("settings.about_licenses"),
            None,
            ButtonTone::Secondary,
            Some(Message::OpenExternalUrl(URL_LICENSES)),
        ),
    ]
    .spacing(ui.tokens.spacing.sm);

    card(
        ui,
        row![
            app_badge,
            column![
                text(t!("app.name").into_owned())
                    .size(ui.tokens.text.title)
                    .font(ui.tokens.fonts.semibold)
                    .color(ui.palette.text_primary.to_iced()),
                text(t!("about.desc").into_owned())
                    .size(ui.tokens.text.body)
                    .color(ui.palette.text_secondary.to_iced()),
                text(version_line)
                    .size(ui.tokens.text.caption)
                    .font(ui.tokens.fonts.mono)
                    .color(ui.palette.text_muted.to_iced()),
                text(t!("about.license").into_owned())
                    .size(ui.tokens.text.caption)
                    .color(ui.palette.text_muted.to_iced()),
                text(stack_line)
                    .size(ui.tokens.text.micro)
                    .font(ui.tokens.fonts.mono)
                    .color(ui.palette.text_muted.to_iced()),
                Space::new().height(Length::Fixed(ui.tokens.spacing.xs)),
                links_row,
            ]
            .spacing(ui.tokens.spacing.xs)
            .width(Length::Fill),
        ]
        .spacing(ui.tokens.spacing.lg)
        .align_y(Vertical::Top),
    )
}

#[must_use]
pub fn view_about_section<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let cfg_path_str = KadrjConfig::config_path().display().to_string();
    let total_changed = total_changed_count(&app.config);
    let files_group = settings_group(
        ui,
        Some(t!("settings.about_group_files").into_owned()),
        vec![
            setting_row_item(
                ui,
                Some(IconName::FolderOpen),
                t!("settings.about_config_file"),
                Some(cfg_path_str),
                false,
                action_button(
                    ui,
                    t!("settings.about_open_config_dir"),
                    None,
                    ButtonTone::Secondary,
                    Some(Message::OpenConfigFolder),
                ),
            ),
            setting_row_item(
                ui,
                Some(IconName::Refresh),
                t!("settings.reset_all"),
                Some(format!(
                    "{}: {total_changed}",
                    t!("settings.reset_all_desc")
                )),
                false,
                action_button(
                    ui,
                    t!("settings.reset_all_btn"),
                    None,
                    ButtonTone::Danger,
                    Some(Message::OpenResetAllConfirm),
                ),
            ),
        ],
    );

    column![view_page_header(app, ui), view_about_hero(ui), files_group]
        .spacing(ui.tokens.spacing.lg)
        .width(Length::Fill)
        .into()
}

#[cfg(test)]
mod tests {
    use kadrj_viewer::{Binding, Modifiers, MouseButton, MouseInput, PhysicalKey};

    use super::format_binding_display;

    #[test]
    fn format_binding_display_renders_keys_modifiers_and_mouse_chords() {
        assert_eq!(
            format_binding_display(Binding::key_with(Modifiers::CTRL, PhysicalKey::KeyO)),
            "Ctrl+O"
        );
        assert_eq!(
            format_binding_display(Binding::key(PhysicalKey::ArrowRight)),
            "→"
        );
        assert_eq!(
            format_binding_display(Binding::mouse(MouseInput::ChordWheelUp(MouseButton::Right))),
            "RMB + Wheel ↑"
        );
    }
}
