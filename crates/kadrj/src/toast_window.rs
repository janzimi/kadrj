//! Lightweight standalone toast window (`kadrj --toast <json>`) rendered via `Iced` `tiny-skia`
//! without stealing focus on Windows (`WS_EX_NOACTIVATE | WS_EX_TOPMOST`).

use std::sync::Mutex;
use std::time::{Duration, Instant};

use iced::{Element, Event, Point, Size, Subscription, Task, Theme, mouse, time, window};
use kadrj_platform::{
    DarkVariant, KadrjConfig, NativeToastPayload, NativeToastTone, NotificationConfig, SystemPrefs,
    SystemTheme, ToastCardPreset, ToastPosition, ToastSize, ToastTextSize, ToastTextStyle,
    ToastTextWrap, apply_toast_window_styles, compute_toast_window_placement, detect_system_prefs,
    open_local_path, query_monitors,
};
use kadrj_ui::{
    IconName, ThemePalette, ThemeVariant, ToastAction, ToastCardData, ToastDelta, ToastTone,
    UiTheme, UiTokens, toast_card_styled,
};

use crate::app::apply_locale;
use crate::notifications::toast_style_from_config;

const TOAST_TICK_MS: u64 = 50;

#[derive(Debug, Clone, Copy)]
enum ToastMessage {
    SyncWindow,
    Tick(Instant),
    Hover(bool),
    OpenLog,
    Dismiss,
}

struct ToastBoot {
    payload: NativeToastPayload,
    notif: NotificationConfig,
    ui: UiTheme,
    position: ToastPosition,
}

struct ToastApp {
    payload: NativeToastPayload,
    notif: NotificationConfig,
    ui: UiTheme,
    position: ToastPosition,
    styles_applied: bool,
    remaining: Duration,
    last_tick: Instant,
    hovered: bool,
}

const fn from_native_tone(tone: NativeToastTone) -> ToastTone {
    match tone {
        NativeToastTone::Info => ToastTone::Info,
        NativeToastTone::Success => ToastTone::Success,
        NativeToastTone::Warning => ToastTone::Warning,
        NativeToastTone::Danger => ToastTone::Danger,
    }
}

fn build_toast_theme(config: &KadrjConfig, system_prefs: SystemPrefs) -> UiTheme {
    let variant = match config.theme.resolve(system_prefs.theme) {
        SystemTheme::Light => ThemeVariant::Light,
        SystemTheme::Dark => match config.dark_variant {
            DarkVariant::Dark => ThemeVariant::Dark,
            DarkVariant::Gray => ThemeVariant::Gray,
        },
    };
    let palette = ThemePalette::from_hex(
        variant,
        config.accent_color.as_deref(),
        config.background_tint,
    );
    let tokens = UiTokens::new(config.ui_scale_percent, system_prefs.reduced_motion);
    UiTheme::new(palette, tokens)
}

fn char_width_px(ch: char, font_px: f32, semibold: bool) -> f32 {
    let ratio = match ch {
        ' ' | '.' | ',' | ':' | ';' | '!' | '\'' | '"' | '·' | '|' | '/' | '-' | '(' | ')'
        | '[' | ']' | 'i' | 'l' | 'I' | 't' | 'f' | 'j' | 'r' | '1' => 0.34,
        'W' | 'M' | 'Ж' | 'Ш' | 'Щ' | 'Ю' | 'Ф' | 'Ы' | 'М' | 'Д' | 'ж' | 'ш' | 'щ' | 'ю' | 'ф'
        | 'ы' | 'м' | '→' | '—' | '%' => 0.74,
        c if c.is_uppercase() => 0.62,
        _ => 0.53,
    };
    let weight_factor = if semibold { 1.04 } else { 1.0 };
    font_px * ratio * weight_factor
}

fn measure_text_px(raw: &str, font_px: f32, semibold: bool) -> f32 {
    raw.chars()
        .map(|ch| char_width_px(ch, font_px, semibold))
        .sum()
}

fn count_wrapped_lines(
    raw: &str,
    max_width_px: f32,
    font_px: f32,
    semibold: bool,
    truncate: bool,
    max_lines: usize,
) -> usize {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return 0;
    }
    if truncate {
        return 1;
    }
    let limit_px = max_width_px.max(font_px * 4.0);
    let space_px = char_width_px(' ', font_px, semibold);
    let mut total_lines: usize = 0;

    for segment in trimmed.split('\n') {
        let mut cur_line_px = 0.0_f32;
        let mut seg_lines: usize = 0;
        for word in segment.split_whitespace() {
            let word_px = measure_text_px(word, font_px, semibold);
            if seg_lines == 0 {
                seg_lines = 1;
                cur_line_px = word_px;
            } else if cur_line_px + space_px + word_px <= limit_px {
                cur_line_px += space_px + word_px;
            } else {
                seg_lines += 1;
                cur_line_px = word_px;
            }
            if cur_line_px > limit_px {
                let extra = ((cur_line_px / limit_px).ceil() as usize).saturating_sub(1);
                seg_lines += extra;
                cur_line_px -= (extra as f32) * limit_px;
            }
        }
        total_lines += seg_lines.max(1);
    }
    total_lines.clamp(1, max_lines)
}

fn estimate_toast_height(
    payload: &NativeToastPayload,
    notif: &NotificationConfig,
    ui: &UiTheme,
    width_px: f32,
) -> u32 {
    let (title_font_px, body_font_px) = match notif.text_size {
        ToastTextSize::Small => (ui.tokens.text.caption, ui.tokens.text.micro),
        ToastTextSize::Normal => (ui.tokens.text.body, ui.tokens.text.caption),
        ToastTextSize::Large => (ui.tokens.scaled(16.0), ui.tokens.text.body),
    };
    let (title_semibold, body_semibold) = match notif.text_style {
        ToastTextStyle::Standard => (true, false),
        ToastTextStyle::Bold => (true, true),
        ToastTextStyle::Calm => (false, false),
    };
    let (horiz_pad, vert_pad, icon_px) = match notif.size {
        ToastSize::Compact => (
            ui.tokens.spacing.sm * 2.0,
            ui.tokens.spacing.xs * 2.0,
            ui.tokens.control.icon_sm,
        ),
        ToastSize::Standard => (
            ui.tokens.spacing.md * 2.0,
            ui.tokens.spacing.sm * 2.0,
            ui.tokens.control.icon_md,
        ),
        ToastSize::Large => (
            ui.tokens.spacing.lg * 2.0,
            ui.tokens.spacing.md * 2.0,
            ui.tokens.control.icon_lg,
        ),
    };
    let row_gap = ui.tokens.spacing.sm;
    let close_side = ui.tokens.control.height_sm;
    let chrome_px = if notif.card_preset == ToastCardPreset::Minimal {
        horiz_pad
    } else {
        horiz_pad + icon_px + row_gap + close_side + row_gap
    };
    let delta_slot_px = payload.delta.as_ref().map_or(0.0, |delta| {
        measure_text_px(&delta.label, body_font_px, false) + 14.0 + row_gap
    });
    let action_slot_px = if payload.log_path.is_some() {
        measure_text_px(&payload.log_label, body_font_px, true) + 18.0 + row_gap
    } else {
        0.0
    };
    let usable_width =
        (width_px - chrome_px - delta_slot_px - action_slot_px).max(ui.tokens.scaled(96.0));
    let truncate = notif.text_wrap == ToastTextWrap::Truncate;
    let title_line_px = title_font_px * 1.32;
    let body_line_px = body_font_px * 1.32;

    let copy_height = if notif.card_preset == ToastCardPreset::Compact {
        let combined = match payload.body.as_deref().map(str::trim) {
            Some(detail) if !detail.is_empty() => format!("{} \u{00b7} {detail}", payload.title),
            _ => payload.title.clone(),
        };
        let lines = count_wrapped_lines(
            &combined,
            usable_width,
            title_font_px,
            title_semibold,
            truncate,
            4,
        )
        .max(1);
        title_line_px * lines as f32
    } else {
        let title_lines = count_wrapped_lines(
            &payload.title,
            usable_width,
            title_font_px,
            title_semibold,
            truncate,
            3,
        )
        .max(1);
        let body_lines = payload.body.as_deref().map_or(0, |detail| {
            count_wrapped_lines(
                detail,
                usable_width,
                body_font_px,
                body_semibold,
                truncate,
                5,
            )
        });
        let gap_px = if body_lines > 0 {
            ui.tokens.spacing.xxs
        } else {
            0.0
        };
        title_line_px * title_lines as f32 + body_line_px * body_lines as f32 + gap_px
    };

    let min_inner = if notif.card_preset == ToastCardPreset::Minimal {
        title_line_px
    } else {
        close_side
    };
    let max_height = ui.tokens.scaled(240.0);
    (copy_height.max(min_inner) + vert_pad + ui.tokens.scaled(2.0))
        .min(max_height)
        .round() as u32
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "iced::event::listen_with requires Event by value"
)]
fn listen_toast_events(
    event: Event,
    _status: iced::event::Status,
    _id: window::Id,
) -> Option<ToastMessage> {
    matches!(event, Event::Mouse(mouse::Event::CursorLeft)).then_some(ToastMessage::Hover(false))
}

impl ToastApp {
    fn boot(boot: ToastBoot) -> (Self, Task<ToastMessage>) {
        let secs = boot.payload.duration_secs.max(2);
        let app = Self {
            payload: boot.payload,
            notif: boot.notif,
            ui: boot.ui,
            position: boot.position,
            styles_applied: false,
            remaining: Duration::from_secs(u64::from(secs)),
            last_tick: Instant::now(),
            hovered: false,
        };
        (app, Task::done(ToastMessage::SyncWindow))
    }

    fn title(&self) -> String {
        let _ = &self.payload;
        "KadrJ".to_string()
    }

    fn theme(&self) -> Theme {
        let mut palette = self.ui.palette.to_iced_palette();
        palette.background = self.ui.palette.overlay_surface.to_iced();
        Theme::custom("KadrJToast".to_string(), palette)
    }

    fn subscription(&self) -> Subscription<ToastMessage> {
        let _ = self.hovered;
        Subscription::batch([
            time::every(Duration::from_millis(TOAST_TICK_MS)).map(ToastMessage::Tick),
            iced::event::listen_with(listen_toast_events),
        ])
    }

    fn update(&mut self, message: ToastMessage) -> Task<ToastMessage> {
        match message {
            ToastMessage::SyncWindow => {
                if !self.styles_applied && apply_toast_window_styles(self.position) {
                    self.styles_applied = true;
                }
                Task::none()
            }
            ToastMessage::Tick(now) => {
                if !self.styles_applied && apply_toast_window_styles(self.position) {
                    self.styles_applied = true;
                }
                let step = now.saturating_duration_since(self.last_tick);
                self.last_tick = now;
                let paused = self.hovered && self.notif.pause_on_hover;
                if !paused {
                    self.remaining = self.remaining.saturating_sub(step);
                    if self.remaining.is_zero() {
                        return iced::exit();
                    }
                }
                Task::none()
            }
            ToastMessage::Hover(hovered) => {
                self.hovered = hovered;
                self.last_tick = Instant::now();
                Task::none()
            }
            ToastMessage::OpenLog => {
                if let Some(path) = &self.payload.log_path {
                    let _ = open_local_path(path);
                }
                iced::exit()
            }
            ToastMessage::Dismiss => iced::exit(),
        }
    }

    fn view(&self) -> Element<'_, ToastMessage> {
        let mut style = toast_style_from_config(&self.notif);
        style.frameless = true;
        let delta = self.payload.delta.as_ref().map(|val| ToastDelta {
            label: val.label.clone(),
            positive_saving: val.positive_saving,
        });
        let action = self.payload.log_path.is_some().then(|| ToastAction {
            label: self.payload.log_label.clone(),
            on_press: ToastMessage::OpenLog,
        });
        let on_card_press =
            (self.notif.card_preset == ToastCardPreset::Minimal).then_some(ToastMessage::Dismiss);
        let on_hover_enter = self
            .notif
            .pause_on_hover
            .then_some(ToastMessage::Hover(true));
        let on_hover_exit = self
            .notif
            .pause_on_hover
            .then_some(ToastMessage::Hover(false));

        toast_card_styled(
            &self.ui,
            style,
            ToastCardData {
                tone: from_native_tone(self.payload.tone),
                icon: self.payload.is_deletion.then_some(IconName::Trash),
                title: self.payload.title.clone(),
                body: self.payload.body.clone(),
                delta,
                action,
                on_dismiss: Some(ToastMessage::Dismiss),
                on_card_press,
                on_hover_enter,
                on_hover_exit,
            },
        )
    }
}

pub fn run_toast_window(payload: NativeToastPayload) -> iced::Result {
    let config = KadrjConfig::load_or_create().config;
    apply_locale(config.language);
    let system_prefs = detect_system_prefs();
    let ui = build_toast_theme(&config, system_prefs);
    let style = toast_style_from_config(&config.notifications);

    let win_width = style.width_px(&ui).round().max(220.0) as u32;
    let win_height = estimate_toast_height(&payload, &config.notifications, &ui, win_width as f32);
    let monitors = query_monitors();
    let placement = compute_toast_window_placement(
        config.notifications.native_position,
        (win_width, win_height),
        &monitors,
    );
    let position = placement.map_or(window::Position::Centered, |place| {
        window::Position::Specific(Point::new(
            place.logical_pos.0 as f32,
            place.logical_pos.1 as f32,
        ))
    });

    let win_settings = window::Settings {
        size: Size::new(win_width as f32, win_height as f32),
        position,
        visible: !cfg!(windows),
        resizable: false,
        decorations: false,
        level: window::Level::AlwaysOnTop,
        exit_on_close_request: true,
        ..window::Settings::default()
    };

    let toast_position = config.notifications.native_position;
    let boot_slot = Mutex::new(Some(ToastBoot {
        payload,
        notif: config.notifications,
        ui,
        position: toast_position,
    }));

    iced::application(
        move || {
            let boot = boot_slot
                .lock()
                .expect("toast boot mutex poisoned")
                .take()
                .expect("toast boot closure runs once");
            ToastApp::boot(boot)
        },
        ToastApp::update,
        ToastApp::view,
    )
    .title(ToastApp::title)
    .theme(ToastApp::theme)
    .subscription(ToastApp::subscription)
    .window(win_settings)
    .run()
}

#[cfg(test)]
mod tests {
    use kadrj_platform::{
        NativeToastDelta, NativeToastPayload, NativeToastTone, NotificationConfig,
    };
    use kadrj_ui::{DEFAULT_ACCENT, ThemePalette, ThemeVariant, UiTheme, UiTokens};

    use super::estimate_toast_height;

    fn test_ui() -> UiTheme {
        UiTheme::new(
            ThemePalette::build(ThemeVariant::Dark, DEFAULT_ACCENT, 0),
            UiTokens::default(),
        )
    }

    #[test]
    fn estimate_toast_height_stays_compact_and_consistent_across_single_line_bodies() {
        let ui = test_ui();
        let cfg = NotificationConfig::default();
        let editing = NativeToastPayload {
            tone: NativeToastTone::Success,
            is_deletion: false,
            title: "Сохранено".to_string(),
            body: Some("photo_01.jpg".to_string()),
            delta: None,
            log_path: None,
            log_label: "Лог".to_string(),
            duration_secs: 4,
        };
        let compressed = NativeToastPayload {
            title: "Сохранено и сжато".to_string(),
            body: Some("photo_01.jpg · 4.2 МБ → 1.4 МБ".to_string()),
            delta: Some(NativeToastDelta {
                label: "−67%".to_string(),
                positive_saving: true,
            }),
            ..editing.clone()
        };
        let multi = NativeToastPayload {
            body: Some("Line 1\nLine 2\nLine 3".to_string()),
            ..editing.clone()
        };

        let edit_h = estimate_toast_height(&editing, &cfg, &ui, 340.0);
        let compress_h = estimate_toast_height(&compressed, &cfg, &ui, 340.0);
        let multi_h = estimate_toast_height(&multi, &cfg, &ui, 340.0);
        assert_eq!(edit_h, compress_h);
        assert!(edit_h <= 58);
        assert!(multi_h > edit_h);
    }
}
