//! Shared `0..100%` progress state and viewport overlay for long-running background operations.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant};

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Row, Space, column, container, opaque, row, text};
use iced::{Background, Border, Element, Length, Padding};
use kadrj_platform::UiShadowLevel;
use kadrj_ui::{ButtonTone, UiTheme, action_button};
use rust_i18n::t;

use crate::app::{KadrjApp, Message};
use crate::overlays::{PanelShadowKind, ui_panel_shadow};

pub(crate) const PROGRESS_OVERLAY_DELAY: Duration = Duration::from_millis(150);
pub(crate) const PROGRESS_MIN_VISIBLE: Duration = Duration::from_millis(280);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProgressKind {
    Preview,
    Saving,
    Exporting,
    Rotating,
    Restoring,
    Deleting,
    Signing,
}

impl ProgressKind {
    pub(crate) const fn title_key(self) -> &'static str {
        match self {
            Self::Preview => "progress.applying",
            Self::Saving => "progress.saving",
            Self::Exporting => "progress.exporting",
            Self::Rotating => "progress.rotating",
            Self::Restoring => "progress.restoring",
            Self::Deleting => "progress.deleting",
            Self::Signing => "progress.signing",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ActiveProgress {
    pub(crate) started_at: Instant,
    pub(crate) percent: Arc<AtomicU8>,
    pub(crate) cancel_flag: Arc<AtomicBool>,
    pub(crate) kind: ProgressKind,
}

impl ActiveProgress {
    pub(crate) fn start(kind: ProgressKind) -> Self {
        Self {
            started_at: Instant::now(),
            percent: Arc::new(AtomicU8::new(0)),
            cancel_flag: Arc::new(AtomicBool::new(false)),
            kind,
        }
    }

    pub(crate) fn percent(&self) -> u8 {
        self.percent.load(Ordering::Relaxed)
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancel_flag.load(Ordering::Relaxed)
    }

    pub(crate) fn cancel(&self) {
        self.cancel_flag.store(true, Ordering::Relaxed);
    }

    pub(crate) fn snapshot(&self) -> ActiveProgressSnapshot {
        ActiveProgressSnapshot {
            started_at: self.started_at,
            percent: self.percent(),
            kind: self.kind,
            cancelled: self.is_cancelled(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ActiveProgressSnapshot {
    pub(crate) started_at: Instant,
    pub(crate) percent: u8,
    pub(crate) kind: ProgressKind,
    pub(crate) cancelled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProgressOverlayView {
    pub(crate) percent: u8,
    pub(crate) kind: ProgressKind,
    pub(crate) can_cancel: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ProgressHold {
    kind: ProgressKind,
    until: Instant,
}

#[derive(Debug, Default)]
pub(crate) struct ProgressOverlayTracker {
    active_started_at: Option<Instant>,
    shown_since: Option<Instant>,
    hold: Option<ProgressHold>,
    last_kind: Option<ProgressKind>,
    last_cancelled: bool,
}

impl ProgressOverlayTracker {
    pub(crate) const fn needs_poll(&self) -> bool {
        self.shown_since.is_some() || self.hold.is_some()
    }

    pub(crate) fn mark_cancelled(&mut self) {
        self.last_cancelled = true;
    }

    fn finish_shown_into_hold(&mut self, now: Instant) {
        if let Some(since) = self.shown_since.take()
            && !self.last_cancelled
            && let Some(kind) = self.last_kind
        {
            let until = since + PROGRESS_MIN_VISIBLE;
            if now < until {
                self.hold = Some(ProgressHold { kind, until });
            }
        }
    }

    pub(crate) fn sync(&mut self, active: Option<ActiveProgressSnapshot>, now: Instant) {
        if self.hold.is_some_and(|h| now >= h.until) {
            self.hold = None;
        }
        if let Some(snap) = active {
            if self.active_started_at != Some(snap.started_at) {
                if self.shown_since.is_some() && snap.cancelled {
                    self.finish_shown_into_hold(now);
                }
                self.active_started_at = Some(snap.started_at);
                self.last_kind = Some(snap.kind);
                self.last_cancelled = snap.cancelled;
            }
            if self.shown_since.is_some()
                || now.saturating_duration_since(snap.started_at) >= PROGRESS_OVERLAY_DELAY
            {
                if self.shown_since.is_none() {
                    self.shown_since = Some(now);
                }
                self.hold = None;
                self.last_kind = Some(snap.kind);
                self.last_cancelled = snap.cancelled;
            }
        } else {
            self.finish_shown_into_hold(now);
            self.active_started_at = None;
            self.last_kind = None;
            self.last_cancelled = false;
        }
    }

    fn holding_view(&self, now: Instant) -> Option<ProgressOverlayView> {
        if let Some(hold) = self.hold
            && now < hold.until
        {
            return Some(ProgressOverlayView {
                percent: 100,
                kind: hold.kind,
                can_cancel: false,
            });
        }
        if let Some(since) = self.shown_since
            && !self.last_cancelled
            && let Some(kind) = self.last_kind
            && now < since + PROGRESS_MIN_VISIBLE
        {
            return Some(ProgressOverlayView {
                percent: 100,
                kind,
                can_cancel: false,
            });
        }
        None
    }

    pub(crate) fn current_view(
        &self,
        active: Option<ActiveProgressSnapshot>,
        now: Instant,
    ) -> Option<ProgressOverlayView> {
        if let Some(snap) = active
            && self.shown_since.is_some()
            && (self.active_started_at == Some(snap.started_at) || !snap.cancelled)
        {
            return Some(ProgressOverlayView {
                percent: snap.percent.min(100),
                kind: snap.kind,
                can_cancel: !snap.cancelled,
            });
        }
        self.holding_view(now)
    }
}

impl KadrjApp {
    pub(crate) fn active_progress_source(&self) -> Option<&ActiveProgress> {
        self.edit
            .save_progress
            .as_ref()
            .or(self.rotate.save_progress.as_ref())
            .or(self.compress.undo_restore_progress.as_ref())
            .or(self.delete_page.progress.as_ref())
            .or(self.pdf_sign.save_progress.as_ref())
            .or(self.annotate.save_progress.as_ref())
            .or_else(|| {
                self.compress
                    .pdf_panel
                    .as_ref()
                    .and_then(|p| p.commit_progress.as_ref().or(p.estimate_progress.as_ref()))
            })
            .or_else(|| {
                self.compress
                    .pdf_export
                    .as_ref()
                    .and_then(|p| p.progress.as_ref())
            })
            .or_else(|| {
                self.compress.panel.as_ref().and_then(|p| {
                    p.tiff_export_progress
                        .as_ref()
                        .or(p.tiff_preview_progress.as_ref())
                })
            })
    }

    pub(crate) fn sync_progress_overlay(&mut self, now: Instant) {
        let snap = self.active_progress_source().map(ActiveProgress::snapshot);
        self.feedback.progress_tracker.sync(snap, now);
    }

    pub(crate) fn active_progress_overlay(&self) -> Option<ProgressOverlayView> {
        let snap = self.active_progress_source().map(ActiveProgress::snapshot);
        self.feedback
            .progress_tracker
            .current_view(snap, Instant::now())
    }

    pub(crate) fn is_progress_overlay_visible(&self) -> bool {
        self.active_progress_overlay().is_some()
    }

    pub(crate) fn cancel_active_progress(&mut self) {
        if let Some(prog) = self.active_progress_source() {
            prog.cancel();
            self.feedback.progress_tracker.mark_cancelled();
        }
    }
}

#[must_use]
pub(crate) fn view_progress_overlay<'a>(
    ui: &UiTheme,
    shadow_level: UiShadowLevel,
    view: ProgressOverlayView,
) -> Element<'a, Message> {
    let clamped = view.percent.min(100);
    let scrim = ui.palette.shadow_color.to_iced_alpha(0.36);
    let card_bg = ui.palette.overlay_surface.to_iced();
    let card_border = ui.palette.overlay_border.to_iced();
    let track_bg = ui.palette.surface_sunken.to_iced();
    let accent = ui.palette.accent.to_iced();
    let label_color = ui.palette.overlay_text.to_iced();
    let radius = ui.tokens.radius.md;
    let card_shadow = ui_panel_shadow(ui, shadow_level, PanelShadowKind::Capsule);

    let filled = u16::from(clamped);
    let remaining = 100u16.saturating_sub(filled);
    let mut track_row = Row::new()
        .width(Length::Fill)
        .height(Length::Fixed(ui.tokens.scaled(6.0)));
    if filled > 0 {
        track_row = track_row.push(
            container(Space::new().width(Length::Fill).height(Length::Fill))
                .width(Length::FillPortion(filled))
                .style(move |_| container::Style {
                    background: Some(Background::Color(accent)),
                    border: Border {
                        radius: 999.0.into(),
                        ..Border::default()
                    },
                    ..container::Style::default()
                }),
        );
    }
    if remaining > 0 {
        track_row = track_row.push(Space::new().width(Length::FillPortion(remaining)));
    }
    let track = container(track_row)
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(track_bg)),
            border: Border {
                radius: 999.0.into(),
                ..Border::default()
            },
            ..container::Style::default()
        });

    let header = row![
        text(t!(view.kind.title_key()).into_owned())
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.semibold)
            .wrapping(text::Wrapping::None)
            .color(label_color),
        Space::new().width(Length::Fill),
        text(format!("{clamped}%"))
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.tabular)
            .wrapping(text::Wrapping::None)
            .color(ui.palette.accent_fg.to_iced()),
    ]
    .spacing(12)
    .align_y(Vertical::Center);

    let footer = row![
        Space::new().width(Length::Fill),
        action_button(
            ui,
            t!("edit.cancel"),
            None,
            ButtonTone::Secondary,
            view.can_cancel.then_some(Message::CancelActiveProgress),
        ),
    ]
    .align_y(Vertical::Center);

    let card = container(column![header, track, footer].spacing(10))
        .width(Length::Fixed(ui.tokens.scaled(292.0)))
        .padding(Padding::from([12.0, 16.0]))
        .style(move |_| container::Style {
            background: Some(Background::Color(card_bg)),
            border: Border {
                color: card_border,
                width: 1.0,
                radius: radius.into(),
            },
            shadow: card_shadow,
            ..container::Style::default()
        });

    opaque(
        container(card)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center)
            .style(move |_| container::Style {
                background: Some(Background::Color(scrim)),
                ..container::Style::default()
            }),
    )
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{
        ActiveProgressSnapshot, PROGRESS_MIN_VISIBLE, PROGRESS_OVERLAY_DELAY, ProgressKind,
        ProgressOverlayTracker, ProgressOverlayView,
    };

    fn snap(
        started_at: Instant,
        percent: u8,
        kind: ProgressKind,
        cancelled: bool,
    ) -> ActiveProgressSnapshot {
        ActiveProgressSnapshot {
            started_at,
            percent,
            kind,
            cancelled,
        }
    }

    #[test]
    fn fast_operation_under_delay_never_shows_or_holds() {
        let mut tracker = ProgressOverlayTracker::default();
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_millis(80);
        tracker.sync(Some(snap(t0, 50, ProgressKind::Saving, false)), t1);
        assert_eq!(
            tracker.current_view(Some(snap(t0, 50, ProgressKind::Saving, false)), t1),
            None
        );
        assert!(!tracker.needs_poll());

        let t2 = t0 + Duration::from_millis(120);
        tracker.sync(None, t2);
        assert_eq!(tracker.current_view(None, t2), None);
        assert!(!tracker.needs_poll());
    }

    #[test]
    fn brief_visible_operation_holds_for_minimum_hysteresis_window() {
        let mut tracker = ProgressOverlayTracker::default();
        let t0 = Instant::now();
        let shown_at = t0 + PROGRESS_OVERLAY_DELAY + Duration::from_millis(5);
        let active = snap(t0, 65, ProgressKind::Saving, false);
        tracker.sync(Some(active), shown_at);
        assert_eq!(
            tracker.current_view(Some(active), shown_at),
            Some(ProgressOverlayView {
                percent: 65,
                kind: ProgressKind::Saving,
                can_cancel: true,
            })
        );

        let done_at = shown_at + Duration::from_millis(15);
        assert_eq!(
            tracker.current_view(None, done_at),
            Some(ProgressOverlayView {
                percent: 100,
                kind: ProgressKind::Saving,
                can_cancel: false,
            })
        );
        tracker.sync(None, done_at);
        assert!(tracker.needs_poll());
        assert_eq!(
            tracker.current_view(None, done_at + Duration::from_millis(100)),
            Some(ProgressOverlayView {
                percent: 100,
                kind: ProgressKind::Saving,
                can_cancel: false,
            })
        );

        let after_hold = shown_at + PROGRESS_MIN_VISIBLE + Duration::from_millis(1);
        tracker.sync(None, after_hold);
        assert_eq!(tracker.current_view(None, after_hold), None);
        assert!(!tracker.needs_poll());
    }

    #[test]
    fn cancelled_operation_hides_immediately_without_hysteresis() {
        let mut tracker = ProgressOverlayTracker::default();
        let t0 = Instant::now();
        let shown_at = t0 + PROGRESS_OVERLAY_DELAY + Duration::from_millis(10);
        tracker.sync(Some(snap(t0, 40, ProgressKind::Exporting, false)), shown_at);
        tracker.mark_cancelled();
        let cancel_at = shown_at + Duration::from_millis(20);
        tracker.sync(Some(snap(t0, 40, ProgressKind::Exporting, true)), cancel_at);
        assert!(
            !tracker
                .current_view(Some(snap(t0, 40, ProgressKind::Exporting, true)), cancel_at)
                .unwrap()
                .can_cancel
        );

        let exit_at = cancel_at + Duration::from_millis(15);
        tracker.sync(None, exit_at);
        assert_eq!(tracker.current_view(None, exit_at), None);
        assert!(!tracker.needs_poll());
    }

    #[test]
    fn seamless_handoff_to_next_operation_avoids_blink_and_false_100_percent() {
        let mut tracker = ProgressOverlayTracker::default();
        let t0 = Instant::now();
        let shown_at = t0 + PROGRESS_OVERLAY_DELAY + Duration::from_millis(5);
        tracker.sync(Some(snap(t0, 60, ProgressKind::Rotating, false)), shown_at);

        // Handoff inside hysteresis window (e.g. StartNext in rotate_flow).
        let t_next = shown_at + Duration::from_millis(40);
        let next_op = snap(t_next, 15, ProgressKind::Rotating, false);
        assert_eq!(
            tracker.current_view(Some(next_op), t_next),
            Some(ProgressOverlayView {
                percent: 15,
                kind: ProgressKind::Rotating,
                can_cancel: true,
            })
        );
        tracker.sync(Some(next_op), t_next + Duration::from_millis(16));
        assert_eq!(
            tracker.current_view(Some(next_op), t_next + Duration::from_millis(16)),
            Some(ProgressOverlayView {
                percent: 15,
                kind: ProgressKind::Rotating,
                can_cancel: true,
            })
        );

        // Handoff after hysteresis window with internal cancel before respawn (e.g. Preview -> Saving).
        let t_after_min = shown_at + PROGRESS_MIN_VISIBLE + Duration::from_millis(50);
        tracker.sync(
            Some(snap(t_next, 80, ProgressKind::Preview, true)),
            t_after_min,
        );
        let save_op = snap(t_after_min, 10, ProgressKind::Saving, false);
        assert_eq!(
            tracker.current_view(Some(save_op), t_after_min),
            Some(ProgressOverlayView {
                percent: 10,
                kind: ProgressKind::Saving,
                can_cancel: true,
            })
        );
        tracker.sync(Some(save_op), t_after_min + Duration::from_millis(20));
        assert_eq!(
            tracker.current_view(Some(save_op), t_after_min + Duration::from_millis(20)),
            Some(ProgressOverlayView {
                percent: 10,
                kind: ProgressKind::Saving,
                can_cancel: true,
            })
        );

        // Once the chained operation finishes after PROGRESS_MIN_VISIBLE, hide without extra hold.
        let done_at = t_after_min + Duration::from_millis(60);
        tracker.sync(None, done_at);
        assert_eq!(tracker.current_view(None, done_at), None);
        assert!(!tracker.needs_poll());
    }
}
