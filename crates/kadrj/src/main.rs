//! KadrJ desktop application shell — Arke-inspired design-system showcase.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Row, Space, button, column, container, row, scrollable, stack, text};
use iced::{Background, Border, Element, Length, Padding, Theme};
use kadrj_platform::{
    ConfigStore, DarkVariant, KadrjConfig, LanguageMode, STARTUP_WAIT, StartupConfigLoader,
    SystemPrefs, SystemTheme, ThemePreference, detect_system_prefs,
};
use kadrj_ui::{
    ACCENT_PRESETS, ButtonTone, DEFAULT_ACCENT, DropdownOption, IconName, MAX_UI_SCALE_PERCENT,
    MIN_UI_SCALE_PERCENT, SegmentedOption, Srgb, ThemePalette, ThemePreviewMode, ThemeVariant,
    ToastTone, UiTheme, UiTokens, action_button, custom_accent_swatch, dropdown, hue_strip, icon,
    modal_dialog, nav_item, numeric_stepper, segmented_control, setting_row_item, settings_group,
    split_button, text_field, theme_preview_card, toast_card, toggle_switch, ui_slider,
};
use rust_i18n::t;

rust_i18n::i18n!("locales", fallback = "en");

const SCALE_STEP: u16 = 5;
const TINT_STEP: u8 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NavSection {
    Appearance,
    Controls,
    About,
}

#[derive(Debug, Clone)]
enum Message {
    SelectSection(NavSection),
    SetTheme(ThemePreference),
    SetDarkVariant(DarkVariant),
    SetLanguage(LanguageMode),
    SelectAccentPreset(String),
    ToggleCustomAccent,
    PickCustomAccent(Srgb),
    AccentHexInput(String),
    SetTint(u8),
    StepTint(i16),
    TintInput(String),
    StepScale(i16),
    ScaleInput(String),
    ToggleNotifications,
    ShowToast(ToastTone),
    DismissToast,
    OpenDialog,
    CloseDialog,
}

struct ShowcaseApp {
    section: NavSection,
    pending_loader: Option<StartupConfigLoader>,
    store: Option<ConfigStore>,
    user_modified: bool,
    config: KadrjConfig,
    system_prefs: SystemPrefs,
    custom_accent_open: bool,
    accent_input: String,
    scale_input: String,
    tint_input: String,
    active_toast: Option<ToastTone>,
    dialog_open: bool,
}

impl ShowcaseApp {
    fn boot() -> Self {
        let mut loader = StartupConfigLoader::spawn();
        let (config, store, pending_loader) = if let Some(report) = loader.wait_for(STARTUP_WAIT) {
            let disk_config = report.config.clone();
            let store = ConfigStore::open(disk_config.clone());
            (disk_config, Some(store), None)
        } else {
            (KadrjConfig::default(), None, Some(loader))
        };

        let system_prefs = detect_system_prefs();
        apply_locale(config.language);

        let accent_input = config
            .accent_color
            .clone()
            .unwrap_or_else(|| DEFAULT_ACCENT.to_hex());
        let custom_accent_open = is_custom_hex_color(config.accent_color.as_deref());
        let scale_input = config.ui_scale_percent.to_string();
        let tint_input = config.background_tint.to_string();

        Self {
            section: NavSection::Appearance,
            pending_loader,
            store,
            user_modified: false,
            config,
            system_prefs,
            custom_accent_open,
            accent_input,
            scale_input,
            tint_input,
            active_toast: None,
            dialog_open: false,
        }
    }

    fn apply_loaded_config(&mut self, loaded: KadrjConfig) {
        apply_locale(loaded.language);
        self.custom_accent_open = is_custom_hex_color(loaded.accent_color.as_deref());
        self.accent_input = loaded
            .accent_color
            .clone()
            .unwrap_or_else(|| DEFAULT_ACCENT.to_hex());
        self.scale_input = loaded.ui_scale_percent.to_string();
        self.tint_input = loaded.background_tint.to_string();
        self.store = Some(ConfigStore::open(loaded.clone()));
        self.config = loaded;
    }

    fn sync_pending_loader(&mut self) {
        let Some(loader) = self.pending_loader.as_mut() else {
            return;
        };
        let Some(disk_config) = loader.try_poll().map(|report| report.config.clone()) else {
            return;
        };
        self.pending_loader = None;
        if self.user_modified {
            let store = ConfigStore::open(self.config.clone());
            let _ = store.schedule_save(self.config.clone());
            self.store = Some(store);
        } else {
            self.apply_loaded_config(disk_config);
        }
    }

    fn resolved_variant(&self) -> ThemeVariant {
        match self.config.theme.resolve(self.system_prefs.theme) {
            SystemTheme::Light => ThemeVariant::Light,
            SystemTheme::Dark => match self.config.dark_variant {
                DarkVariant::Dark => ThemeVariant::Dark,
                DarkVariant::Gray => ThemeVariant::Gray,
            },
        }
    }

    fn ui_theme(&self) -> UiTheme {
        let palette = ThemePalette::from_hex(
            self.resolved_variant(),
            self.config.accent_color.as_deref(),
            self.config.background_tint,
        );
        let tokens = UiTokens::new(
            self.config.ui_scale_percent,
            self.system_prefs.reduced_motion,
        );
        UiTheme::new(palette, tokens)
    }

    fn persist(&mut self) {
        self.user_modified = true;
        if self.store.is_none() {
            if let Some(mut loader) = self.pending_loader.take() {
                let _ = loader.wait_blocking();
            }
            self.store = Some(ConfigStore::open(self.config.clone()));
        }
        if let Some(store) = &self.store {
            let _ = store.schedule_save(self.config.clone());
        }
    }

    fn app_title(_state: &Self) -> String {
        t!("app.title").into_owned()
    }

    fn theme(&self) -> Theme {
        let palette = self.ui_theme().palette.to_iced_palette();
        Theme::custom("KadrJ".to_string(), palette)
    }

    fn update(&mut self, message: Message) {
        self.sync_pending_loader();
        match message {
            Message::SelectSection(sec) => self.section = sec,
            Message::SetTheme(pref) => {
                self.config.theme = pref;
                self.persist();
            }
            Message::SetDarkVariant(variant) => {
                self.config.dark_variant = variant;
                self.persist();
            }
            Message::SetLanguage(lang) => {
                self.config.language = lang;
                apply_locale(lang);
                self.persist();
            }
            Message::SelectAccentPreset(hex) => {
                self.custom_accent_open = false;
                self.accent_input.clone_from(&hex);
                self.config.accent_color = Some(hex);
                self.persist();
            }
            Message::ToggleCustomAccent => {
                self.custom_accent_open = !self.custom_accent_open;
            }
            Message::PickCustomAccent(color) => {
                let hex = color.to_hex();
                self.custom_accent_open = true;
                self.accent_input.clone_from(&hex);
                self.config.accent_color = Some(hex);
                self.persist();
            }
            Message::AccentHexInput(raw) => {
                self.accent_input = raw;
                if let Some(parsed) = Srgb::from_hex(&self.accent_input) {
                    self.config.accent_color = Some(parsed.to_hex());
                    self.persist();
                }
            }
            Message::SetTint(val) => {
                let clamped = val.min(100);
                self.config.background_tint = clamped;
                self.tint_input = clamped.to_string();
                self.persist();
            }
            Message::StepTint(delta) => {
                let next = (i16::from(self.config.background_tint) + delta).clamp(0, 100) as u8;
                self.config.background_tint = next;
                self.tint_input = next.to_string();
                self.persist();
            }
            Message::TintInput(raw) => {
                self.tint_input = raw;
                if let Ok(val) = self.tint_input.trim().parse::<u8>() {
                    self.config.background_tint = val.min(100);
                    self.persist();
                }
            }
            Message::StepScale(delta) => {
                let next = (i32::from(self.config.ui_scale_percent) + i32::from(delta)).clamp(
                    i32::from(MIN_UI_SCALE_PERCENT),
                    i32::from(MAX_UI_SCALE_PERCENT),
                ) as u16;
                self.config.ui_scale_percent = next;
                self.scale_input = next.to_string();
                self.persist();
            }
            Message::ScaleInput(raw) => {
                self.scale_input = raw;
                if let Ok(val) = self.scale_input.trim().parse::<u16>()
                    && (MIN_UI_SCALE_PERCENT..=MAX_UI_SCALE_PERCENT).contains(&val)
                {
                    self.config.ui_scale_percent = val;
                    self.persist();
                }
            }
            Message::ToggleNotifications => {
                self.config.show_notifications = !self.config.show_notifications;
                self.persist();
            }
            Message::ShowToast(tone) => self.active_toast = Some(tone),
            Message::DismissToast => self.active_toast = None,
            Message::OpenDialog => self.dialog_open = true,
            Message::CloseDialog => self.dialog_open = false,
        }
    }

    fn view_sidebar(&self, ui: &UiTheme) -> Element<'_, Message> {
        let sidebar_bg = ui.palette.sidebar_bg.to_iced();
        let nav_list = column![
            nav_item(
                ui,
                IconName::Sun,
                t!("nav.appearance"),
                self.section == NavSection::Appearance,
                Message::SelectSection(NavSection::Appearance),
            ),
            nav_item(
                ui,
                IconName::Sliders,
                t!("nav.controls"),
                self.section == NavSection::Controls,
                Message::SelectSection(NavSection::Controls),
            ),
            nav_item(
                ui,
                IconName::Info,
                t!("nav.about"),
                self.section == NavSection::About,
                Message::SelectSection(NavSection::About),
            ),
        ]
        .spacing(ui.tokens.spacing.xs)
        .width(Length::Fill);

        container(nav_list)
            .width(Length::Fixed(ui.tokens.scaled(210.0)))
            .height(Length::Fill)
            .padding(Padding::from([ui.tokens.spacing.lg, ui.tokens.spacing.sm]))
            .style(move |_| container::Style {
                background: Some(Background::Color(sidebar_bg)),
                ..container::Style::default()
            })
            .into()
    }

    fn view_accent_picker(&self, ui: &UiTheme) -> Element<'_, Message> {
        let pal = ui.palette;
        let swatch_size = ui.tokens.scaled(24.0);
        let active_hex = self
            .config
            .accent_color
            .as_deref()
            .map_or_else(|| DEFAULT_ACCENT.to_hex(), str::to_owned);
        let active_ring = ui.tokens.control.focus_ring_width;
        let normal_ring = ui.tokens.control.border_width;

        let mut swatches = Row::new()
            .spacing(ui.tokens.spacing.sm)
            .align_y(Vertical::Center);

        for preset in ACCENT_PRESETS {
            let is_active = active_hex.eq_ignore_ascii_case(preset.hex);
            let fill = preset.color.to_iced();
            let ring_color = if is_active {
                pal.text_primary.to_iced()
            } else {
                pal.border.to_iced()
            };
            let check_color = kadrj_ui::best_text_on_accent(preset.color).0.to_iced();
            let inner: Element<'_, Message> = if is_active {
                icon(IconName::Check, ui.tokens.scaled(12.0), check_color).into()
            } else {
                Space::new().into()
            };

            let swatch = button(
                container(inner)
                    .width(Length::Fixed(swatch_size))
                    .height(Length::Fixed(swatch_size))
                    .align_x(Horizontal::Center)
                    .align_y(Vertical::Center),
            )
            .padding(0)
            .on_press(Message::SelectAccentPreset(preset.hex.to_string()))
            .style(move |_, _| button::Style {
                background: Some(Background::Color(fill)),
                border: Border {
                    color: ring_color,
                    width: if is_active { active_ring } else { normal_ring },
                    radius: (swatch_size / 2.0).into(),
                },
                ..button::Style::default()
            });
            swatches = swatches.push(swatch);
        }

        let custom_selected = is_custom_hex_color(self.config.accent_color.as_deref());
        swatches = swatches.push(custom_accent_swatch(
            ui,
            self.custom_accent_open || custom_selected,
            Message::ToggleCustomAccent,
        ));

        let mut picker = column![swatches].spacing(ui.tokens.spacing.sm);

        if self.custom_accent_open {
            let hex_input = text_field(
                ui,
                "#2D72E8",
                &self.accent_input,
                Length::Fixed(ui.tokens.scaled(88.0)),
                ui.tokens.fonts.mono,
                Message::AccentHexInput,
            );
            let custom_panel = row![
                text(t!("accent.custom").into_owned())
                    .size(ui.tokens.text.caption)
                    .color(pal.text_muted.to_iced()),
                hue_strip(ui, Message::PickCustomAccent),
                hex_input,
            ]
            .spacing(ui.tokens.spacing.sm)
            .align_y(Vertical::Center);

            picker = picker.push(custom_panel);
        }

        picker.into()
    }

    fn view_theme_block(&self, ui: &UiTheme) -> Element<'_, Message> {
        let theme_cards = row![
            theme_preview_card(
                ui,
                ThemePreviewMode::Light,
                t!("theme.light"),
                self.config.theme == ThemePreference::Light,
                Message::SetTheme(ThemePreference::Light),
            ),
            theme_preview_card(
                ui,
                ThemePreviewMode::Dark,
                t!("theme.dark"),
                self.config.theme == ThemePreference::Dark,
                Message::SetTheme(ThemePreference::Dark),
            ),
            theme_preview_card(
                ui,
                ThemePreviewMode::System,
                t!("theme.system"),
                self.config.theme == ThemePreference::System,
                Message::SetTheme(ThemePreference::System),
            ),
        ]
        .spacing(ui.tokens.spacing.sm);

        let icon_slot_width = ui.tokens.scaled(22.0);
        let block = container(
            column![
                row![
                    container(icon(
                        IconName::Moon,
                        ui.tokens.control.icon_md,
                        ui.palette.text_secondary.to_iced(),
                    ))
                    .width(Length::Fixed(icon_slot_width))
                    .align_x(Horizontal::Center)
                    .align_y(Vertical::Center),
                    text(t!("row.theme").into_owned())
                        .size(ui.tokens.text.body)
                        .color(ui.palette.text_primary.to_iced()),
                ]
                .spacing(ui.tokens.spacing.md)
                .align_y(Vertical::Center),
                container(theme_cards).padding(Padding {
                    top: ui.tokens.spacing.sm,
                    right: 0.0,
                    bottom: 0.0,
                    left: icon_slot_width + ui.tokens.spacing.md,
                }),
            ]
            .spacing(ui.tokens.spacing.xs),
        )
        .width(Length::Fill)
        .padding(ui.tokens.control.row_padding);

        wrap_accent_bar(
            ui,
            self.config.theme != ThemePreference::System,
            block.into(),
        )
    }

    fn view_accent_block(&self, ui: &UiTheme) -> Element<'_, Message> {
        let icon_slot_width = ui.tokens.scaled(22.0);
        let default_hex = DEFAULT_ACCENT.to_hex();
        let is_custom_accent = self
            .config
            .accent_color
            .as_deref()
            .is_some_and(|hex| !hex.eq_ignore_ascii_case(&default_hex));

        let header = row![
            container(icon(
                IconName::Sliders,
                ui.tokens.control.icon_md,
                ui.palette.text_secondary.to_iced(),
            ))
            .width(Length::Fixed(icon_slot_width))
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
            column![
                text(t!("row.accent").into_owned())
                    .size(ui.tokens.text.body)
                    .color(ui.palette.text_primary.to_iced()),
                text(t!("row.accent_desc").into_owned())
                    .size(ui.tokens.text.caption)
                    .color(ui.palette.text_muted.to_iced()),
            ]
            .spacing(ui.tokens.spacing.xxs),
        ]
        .spacing(ui.tokens.spacing.md)
        .align_y(Vertical::Center);

        let block = container(
            column![
                header,
                container(self.view_accent_picker(ui)).padding(Padding {
                    top: ui.tokens.spacing.sm,
                    right: 0.0,
                    bottom: 0.0,
                    left: icon_slot_width + ui.tokens.spacing.md,
                }),
            ]
            .spacing(ui.tokens.spacing.xs),
        )
        .width(Length::Fill)
        .padding(ui.tokens.control.row_padding);

        wrap_accent_bar(ui, is_custom_accent, block.into())
    }

    fn view_theme_group(&self, ui: &UiTheme) -> Element<'_, Message> {
        let dark_opts = [
            SegmentedOption::new(DarkVariant::Dark, t!("variant.dark")),
            SegmentedOption::new(DarkVariant::Gray, t!("variant.gray")),
        ];

        let tint_stepper = numeric_stepper(
            ui,
            &self.tint_input,
            Some("%"),
            (self.config.background_tint > 0).then_some(Message::StepTint(-i16::from(TINT_STEP))),
            (self.config.background_tint < 100).then_some(Message::StepTint(i16::from(TINT_STEP))),
            Message::TintInput,
        );

        settings_group(
            ui,
            Some(t!("group.theme_color").into_owned()),
            vec![
                self.view_theme_block(ui),
                setting_row_item(
                    ui,
                    Some(IconName::Monitor),
                    t!("row.dark_variant"),
                    Some(t!("row.dark_variant_desc").into_owned()),
                    self.config.dark_variant != DarkVariant::Dark,
                    segmented_control(
                        ui,
                        &dark_opts,
                        &self.config.dark_variant,
                        Message::SetDarkVariant,
                    ),
                ),
                self.view_accent_block(ui),
                setting_row_item(
                    ui,
                    Some(IconName::Sun),
                    t!("row.tint"),
                    Some(t!("row.tint_desc").into_owned()),
                    self.config.background_tint > 0,
                    tint_stepper,
                ),
            ],
        )
    }

    fn view_scale_group(&self, ui: &UiTheme) -> Element<'_, Message> {
        let lang_opts = vec![
            DropdownOption::new(LanguageMode::Auto, t!("lang.auto")),
            DropdownOption::new(LanguageMode::Ru, t!("lang.ru")),
            DropdownOption::new(LanguageMode::En, t!("lang.en")),
        ];

        let scale_stepper = numeric_stepper(
            ui,
            &self.scale_input,
            Some("%"),
            (self.config.ui_scale_percent > MIN_UI_SCALE_PERCENT)
                .then_some(Message::StepScale(-(SCALE_STEP as i16))),
            (self.config.ui_scale_percent < MAX_UI_SCALE_PERCENT)
                .then_some(Message::StepScale(SCALE_STEP as i16)),
            Message::ScaleInput,
        );

        settings_group(
            ui,
            Some(t!("group.scale_lang").into_owned()),
            vec![
                setting_row_item(
                    ui,
                    Some(IconName::Settings),
                    t!("row.scale"),
                    Some(t!("row.scale_desc").into_owned()),
                    self.config.ui_scale_percent != 100,
                    scale_stepper,
                ),
                setting_row_item(
                    ui,
                    Some(IconName::Info),
                    t!("row.language"),
                    Some(t!("row.language_desc").into_owned()),
                    self.config.language != LanguageMode::Auto,
                    dropdown(
                        ui,
                        lang_opts,
                        Some(&self.config.language),
                        Length::Fixed(ui.tokens.scaled(160.0)),
                        Message::SetLanguage,
                    ),
                ),
                setting_row_item(
                    ui,
                    Some(IconName::Check),
                    t!("row.notifications"),
                    Some(t!("row.notifications_desc").into_owned()),
                    false,
                    toggle_switch(
                        ui,
                        self.config.show_notifications,
                        Some(Message::ToggleNotifications),
                    ),
                ),
            ],
        )
    }

    fn view_appearance_page(&self, ui: &UiTheme) -> Element<'_, Message> {
        column![
            text(t!("nav.appearance").into_owned())
                .size(ui.tokens.text.display)
                .font(ui.tokens.fonts.semibold)
                .color(ui.palette.text_primary.to_iced()),
            self.view_theme_group(ui),
            self.view_scale_group(ui),
        ]
        .spacing(ui.tokens.spacing.lg)
        .into()
    }

    fn view_controls_page(&self, ui: &UiTheme) -> Element<'_, Message> {
        let buttons_row = row![
            action_button(
                ui,
                t!("btn.primary"),
                Some(IconName::Check),
                ButtonTone::Primary,
                Some(Message::ShowToast(ToastTone::Success)),
            ),
            action_button(
                ui,
                t!("btn.secondary"),
                Some(IconName::Sliders),
                ButtonTone::Secondary,
                Some(Message::ShowToast(ToastTone::Info)),
            ),
            action_button(
                ui,
                t!("btn.ghost"),
                Some(IconName::Info),
                ButtonTone::Ghost,
                Some(Message::ShowToast(ToastTone::Warning)),
            ),
            action_button(
                ui,
                t!("btn.danger"),
                Some(IconName::Trash),
                ButtonTone::Danger,
                Some(Message::ShowToast(ToastTone::Danger)),
            ),
            action_button(ui, t!("btn.disabled"), None, ButtonTone::Secondary, None),
        ]
        .spacing(ui.tokens.spacing.sm);

        let overlay_row = row![
            split_button(
                ui,
                t!("btn.split"),
                Some(IconName::Image),
                ButtonTone::Primary,
                Some(Message::ShowToast(ToastTone::Success)),
                Some(Message::OpenDialog),
            ),
            action_button(
                ui,
                t!("btn.show_toast"),
                Some(IconName::Info),
                ButtonTone::Secondary,
                Some(Message::ShowToast(ToastTone::Info)),
            ),
            action_button(
                ui,
                t!("btn.open_dialog"),
                Some(IconName::Settings),
                ButtonTone::Secondary,
                Some(Message::OpenDialog),
            ),
        ]
        .spacing(ui.tokens.spacing.sm);

        let tint_slider_row = row![
            container(ui_slider(
                ui,
                0..=100u8,
                self.config.background_tint,
                1,
                Message::SetTint,
            ))
            .width(Length::Fixed(ui.tokens.scaled(180.0))),
            text(format!("{}%", self.config.background_tint))
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.tabular)
                .color(ui.palette.text_secondary.to_iced()),
        ]
        .spacing(ui.tokens.spacing.sm)
        .align_y(Vertical::Center);

        let motion_status = if self.system_prefs.reduced_motion {
            t!("status.reduced_motion_on")
        } else {
            t!("status.reduced_motion_off")
        };

        let controls_group = settings_group(
            ui,
            Some(t!("group.actions").into_owned()),
            vec![
                container(buttons_row)
                    .padding(ui.tokens.control.row_padding)
                    .into(),
                container(overlay_row)
                    .padding(ui.tokens.control.row_padding)
                    .into(),
                setting_row_item(
                    ui,
                    Some(IconName::Sliders),
                    t!("row.tint"),
                    Some(t!("row.tint_desc").into_owned()),
                    false,
                    tint_slider_row,
                ),
                container(
                    text(motion_status.into_owned())
                        .size(ui.tokens.text.caption)
                        .color(ui.palette.text_muted.to_iced()),
                )
                .padding(ui.tokens.control.row_padding)
                .into(),
            ],
        );

        column![
            text(t!("nav.controls").into_owned())
                .size(ui.tokens.text.display)
                .font(ui.tokens.fonts.semibold)
                .color(ui.palette.text_primary.to_iced()),
            controls_group,
        ]
        .spacing(ui.tokens.spacing.lg)
        .into()
    }

    fn view_about_page<'a>(ui: &UiTheme) -> Element<'a, Message> {
        let info = settings_group(
            ui,
            None,
            vec![
                setting_row_item(
                    ui,
                    Some(IconName::Image),
                    "KadrJ",
                    Some(t!("about.desc").into_owned()),
                    false,
                    text(concat!("v", env!("CARGO_PKG_VERSION")))
                        .size(ui.tokens.text.caption)
                        .font(ui.tokens.fonts.tabular)
                        .color(ui.palette.text_muted.to_iced()),
                ),
                setting_row_item(
                    ui,
                    Some(IconName::Info),
                    "AGPL-3.0",
                    Some(t!("about.license").into_owned()),
                    false,
                    Space::new(),
                ),
            ],
        );

        column![
            text(t!("nav.about").into_owned())
                .size(ui.tokens.text.display)
                .font(ui.tokens.fonts.semibold)
                .color(ui.palette.text_primary.to_iced()),
            info,
        ]
        .spacing(ui.tokens.spacing.lg)
        .into()
    }

    fn view(&self) -> Element<'_, Message> {
        let ui = self.ui_theme();
        let canvas = ui.palette.canvas.to_iced();
        let divider_color = ui.palette.divider.to_iced();

        let page_content = match self.section {
            NavSection::Appearance => self.view_appearance_page(&ui),
            NavSection::Controls => self.view_controls_page(&ui),
            NavSection::About => Self::view_about_page(&ui),
        };

        let main_pane = scrollable(
            container(container(page_content).max_width(ui.tokens.control.content_max_width))
                .width(Length::Fill)
                .padding(Padding::from([ui.tokens.spacing.xl, ui.tokens.spacing.xxl])),
        )
        .width(Length::Fill)
        .height(Length::Fill);

        let vertical_sep = container(
            Space::new()
                .width(Length::Fixed(ui.tokens.control.border_width))
                .height(Length::Fill),
        )
        .style(move |_| container::Style {
            background: Some(Background::Color(divider_color)),
            ..container::Style::default()
        });

        let shell = container(row![self.view_sidebar(&ui), vertical_sep, main_pane])
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| container::Style {
                background: Some(Background::Color(canvas)),
                ..container::Style::default()
            });

        let mut layers = stack![shell];

        if let Some(tone) = self.active_toast {
            let toast_overlay = container(toast_card(
                &ui,
                tone,
                t!("toast.title"),
                Some(t!("toast.body").into_owned()),
                Some(Message::DismissToast),
            ))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Horizontal::Right)
            .align_y(Vertical::Bottom)
            .padding(ui.tokens.spacing.lg);
            layers = layers.push(toast_overlay);
        }

        if self.dialog_open {
            let footer = row![
                action_button(
                    &ui,
                    t!("btn.close"),
                    None,
                    ButtonTone::Secondary,
                    Some(Message::CloseDialog),
                ),
                action_button(
                    &ui,
                    t!("btn.confirm"),
                    Some(IconName::Check),
                    ButtonTone::Primary,
                    Some(Message::CloseDialog),
                ),
            ]
            .spacing(ui.tokens.spacing.sm);

            let dialog = modal_dialog(
                &ui,
                t!("dialog.title"),
                text(t!("dialog.body").into_owned())
                    .size(ui.tokens.text.body)
                    .color(ui.palette.text_secondary.to_iced()),
                footer,
                Some(Message::CloseDialog),
            );
            layers = layers.push(dialog);
        }

        layers.into()
    }
}

fn wrap_accent_bar<'a, Message: 'a>(
    ui: &UiTheme,
    modified: bool,
    content: Element<'a, Message>,
) -> Element<'a, Message> {
    if !modified {
        return content;
    }
    let bar_color = ui.palette.accent.to_iced();
    let bar_width = ui.tokens.control.accent_bar_width;
    let bar_radius = bar_width / 2.0;
    let bar = container(
        Space::new()
            .width(Length::Fixed(bar_width))
            .height(Length::Fill),
    )
    .style(move |_| container::Style {
        background: Some(Background::Color(bar_color)),
        border: Border {
            radius: iced::border::Radius {
                top_left: 0.0,
                top_right: bar_radius,
                bottom_right: bar_radius,
                bottom_left: 0.0,
            },
            ..Border::default()
        },
        ..container::Style::default()
    });
    let bar_overlay = container(bar)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding::from([ui.tokens.spacing.xs, 0.0]))
        .align_x(Horizontal::Left);
    stack![content, bar_overlay].width(Length::Fill).into()
}

fn is_custom_hex_color(accent_hex: Option<&str>) -> bool {
    let Some(hex) = accent_hex else {
        return false;
    };
    !ACCENT_PRESETS
        .iter()
        .any(|preset| preset.hex.eq_ignore_ascii_case(hex))
}

fn apply_locale(mode: LanguageMode) {
    rust_i18n::set_locale(mode.resolve().code());
}

fn main() -> iced::Result {
    iced::application(ShowcaseApp::boot, ShowcaseApp::update, ShowcaseApp::view)
        .title(ShowcaseApp::app_title)
        .theme(ShowcaseApp::theme)
        .window_size(kadrj_ui::default_window_size())
        .run()
}

#[cfg(test)]
mod tests {
    use super::{LanguageMode, apply_locale};

    #[test]
    fn locale_switch_updates_rust_i18n_strings() {
        apply_locale(LanguageMode::En);
        assert!(rust_i18n::t!("app.title").contains("Design System"));

        apply_locale(LanguageMode::Ru);
        assert!(rust_i18n::t!("app.title").contains("стенд"));
    }
}