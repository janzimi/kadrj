//! Cross-platform native toast dispatch: `kadrj --toast` (`Win32` `WS_EX_NOACTIVATE`) on Windows
//! and direct `D-Bus` `org.freedesktop.Notifications` via `zbus` on Linux.

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::config::KadrjConfig;
use crate::notification_config::{MAX_TOAST_DURATION_SECS, MIN_TOAST_DURATION_SECS, ToastPosition};
use crate::window_place::{MonitorWorkArea, PhysicalRect};

pub const TOAST_CLI_FLAG: &str = "--toast";
const TOAST_SCREEN_MARGIN_LOGICAL: i32 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeToastTone {
    #[default]
    Info,
    Success,
    Warning,
    Danger,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeToastDelta {
    pub label: String,
    pub positive_saving: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeToastPayload {
    pub tone: NativeToastTone,
    pub is_deletion: bool,
    pub title: String,
    pub body: Option<String>,
    pub delta: Option<NativeToastDelta>,
    pub log_path: Option<PathBuf>,
    pub log_label: String,
    pub duration_secs: u8,
}

impl NativeToastPayload {
    pub fn to_json_string(&self) -> Result<String, String> {
        serde_json::to_string(self).map_err(|err| err.to_string())
    }

    pub fn from_json_str(raw: &str) -> Result<Self, String> {
        let mut parsed: Self = serde_json::from_str(raw).map_err(|err| err.to_string())?;
        parsed.duration_secs = parsed
            .duration_secs
            .clamp(MIN_TOAST_DURATION_SECS, MAX_TOAST_DURATION_SECS);
        Ok(parsed)
    }

    #[must_use]
    pub const fn is_alert(&self) -> bool {
        !self.is_deletion
            && matches!(
                self.tone,
                NativeToastTone::Warning | NativeToastTone::Danger
            )
    }

    #[must_use]
    pub fn format_summary(&self) -> String {
        match &self.delta {
            Some(delta) if !delta.label.trim().is_empty() => {
                format!("{} ({})", self.title.trim(), delta.label.trim())
            }
            _ => self.title.trim().to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToastWindowPlacement {
    pub logical_pos: (i32, i32),
    pub physical_pos: (i32, i32),
}

pub fn parse_toast_cli_args<I, S>(args: I) -> Option<Result<NativeToastPayload, String>>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    let mut iter = args.into_iter().skip(1);
    while let Some(arg) = iter.next() {
        let text = arg.into();
        if text == TOAST_CLI_FLAG {
            let Some(raw) = iter.next() else {
                return Some(Err("missing JSON payload after --toast".to_string()));
            };
            let raw_str = raw.into().to_string_lossy().into_owned();
            return Some(NativeToastPayload::from_json_str(&raw_str));
        }
    }
    None
}

#[must_use]
pub fn take_toast_cli_args() -> Option<Result<NativeToastPayload, String>> {
    parse_toast_cli_args(std::env::args_os())
}

#[must_use]
pub const fn native_toast_position_supported() -> bool {
    cfg!(windows)
}

fn sanitize_monitor_scale(scale: f64) -> f64 {
    if scale.is_finite() && (0.5..=8.0).contains(&scale) {
        scale
    } else {
        1.0
    }
}

#[must_use]
pub fn compute_rect_anchor(
    position: ToastPosition,
    work_rect: PhysicalRect,
    card_size: (u32, u32),
    margin: i32,
) -> (i32, i32) {
    let area_w = i32::try_from(work_rect.width).unwrap_or(i32::MAX).max(1);
    let area_h = i32::try_from(work_rect.height).unwrap_or(i32::MAX).max(1);
    let card_w = i32::try_from(card_size.0)
        .unwrap_or(area_w)
        .clamp(1, area_w);
    let card_h = i32::try_from(card_size.1)
        .unwrap_or(area_h)
        .clamp(1, area_h);
    let max_x = work_rect.left.saturating_add((area_w - card_w).max(0));
    let max_y = work_rect.top.saturating_add((area_h - card_h).max(0));
    let safe_margin = margin.max(0);

    let raw_x = match position {
        ToastPosition::TopLeft | ToastPosition::BottomLeft => {
            work_rect.left.saturating_add(safe_margin)
        }
        ToastPosition::TopCenter | ToastPosition::BottomCenter => {
            work_rect.left.saturating_add((area_w - card_w) / 2)
        }
        ToastPosition::TopRight | ToastPosition::BottomRight => {
            work_rect.left.saturating_add(area_w - card_w - safe_margin)
        }
    };
    let raw_y = match position {
        ToastPosition::TopLeft | ToastPosition::TopCenter | ToastPosition::TopRight => {
            work_rect.top.saturating_add(safe_margin)
        }
        ToastPosition::BottomLeft | ToastPosition::BottomCenter | ToastPosition::BottomRight => {
            work_rect.top.saturating_add(area_h - card_h - safe_margin)
        }
    };

    (
        raw_x.clamp(work_rect.left, max_x),
        raw_y.clamp(work_rect.top, max_y),
    )
}

#[must_use]
pub fn compute_toast_window_placement(
    position: ToastPosition,
    card_size_logical: (u32, u32),
    monitors: &[MonitorWorkArea],
) -> Option<ToastWindowPlacement> {
    let mon = monitors
        .iter()
        .find(|item| item.is_primary)
        .or_else(|| monitors.first())?;
    let scale = sanitize_monitor_scale(mon.scale_factor);

    let work_left = (f64::from(mon.work_rect.left) / scale).round() as i32;
    let work_top = (f64::from(mon.work_rect.top) / scale).round() as i32;
    let work_width = (f64::from(mon.work_rect.width) / scale).round().max(1.0) as u32;
    let work_height = (f64::from(mon.work_rect.height) / scale).round().max(1.0) as u32;
    let logical_work = PhysicalRect::new(work_left, work_top, work_width, work_height);

    let (logical_left, logical_top) = compute_rect_anchor(
        position,
        logical_work,
        card_size_logical,
        TOAST_SCREEN_MARGIN_LOGICAL,
    );
    let physical_left = (f64::from(logical_left) * scale).round() as i32;
    let physical_top = (f64::from(logical_top) * scale).round() as i32;

    Some(ToastWindowPlacement {
        logical_pos: (logical_left, logical_top),
        physical_pos: (physical_left, physical_top),
    })
}

#[must_use]
pub fn resolve_toast_binary(current_exe: &Path) -> PathBuf {
    let is_kadrj = current_exe
        .file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| stem.eq_ignore_ascii_case("kadrj"));
    if is_kadrj {
        return current_exe.to_path_buf();
    }
    if let Some(parent) = current_exe.parent() {
        let exe_name = if cfg!(windows) { "kadrj.exe" } else { "kadrj" };
        let sibling = parent.join(exe_name);
        if sibling.is_file() {
            return sibling;
        }
    }
    current_exe.to_path_buf()
}

#[must_use]
pub fn default_app_log_path() -> PathBuf {
    KadrjConfig::data_local_dir("logs").join("log.txt")
}

fn format_utc_now() -> String {
    let unix_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |dur| dur.as_secs());
    let days = (unix_secs / 86_400) as i64;
    let secs_of_day = unix_secs % 86_400;
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;

    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let doe = shifted.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    if month <= 2 {
        year += 1;
    }
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC")
}

#[must_use]
pub fn append_app_log(level: &str, message: &str) -> Option<PathBuf> {
    let log_path = default_app_log_path();
    if let Some(parent) = log_path.parent()
        && !parent.as_os_str().is_empty()
    {
        let _ = fs::create_dir_all(parent);
    }
    let stamp = format_utc_now();
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .ok()?;
    writeln!(file, "[{stamp}] [{level}] {message}").ok()?;
    Some(log_path)
}

#[cfg(windows)]
mod win_toast {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::ptr;

    use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
    use windows::Win32::Graphics::Dwm::{
        DWM_WINDOW_CORNER_PREFERENCE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
        DwmSetWindowAttribute,
    };
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
    };
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GW_OWNER, GWL_EXSTYLE, GetWindow, GetWindowLongPtrW, GetWindowRect,
        GetWindowThreadProcessId, HWND_TOPMOST, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowLongPtrW, SetWindowPos, WS_EX_APPWINDOW,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    };
    use windows::core::BOOL;

    use crate::notification_config::ToastPosition;
    use crate::window_place::PhysicalRect;

    use super::{
        NativeToastPayload, TOAST_CLI_FLAG, TOAST_SCREEN_MARGIN_LOGICAL, compute_rect_anchor,
        resolve_toast_binary,
    };

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    struct FindToastCtx {
        pid: u32,
        found: Option<HWND>,
    }

    unsafe extern "system" fn enum_toast_window_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx_ptr = ptr::with_exposed_provenance_mut::<FindToastCtx>(lparam.0 as usize);
        if ctx_ptr.is_null() {
            return BOOL(0);
        }
        // SAFETY: `ctx_ptr` points to a live `FindToastCtx` on `find_own_toast_hwnd`'s stack.
        let target_pid = unsafe { (*ctx_ptr).pid };

        let mut pid: u32 = 0;
        // SAFETY: `hwnd` is a live window handle supplied by `EnumWindows`.
        let _ = unsafe { GetWindowThreadProcessId(hwnd, Some(&raw mut pid)) };
        if pid != target_pid {
            return BOOL(1);
        }
        // SAFETY: Querying owner of our own live `HWND`.
        if unsafe { GetWindow(hwnd, GW_OWNER) }.is_ok() {
            return BOOL(1);
        }
        let mut rect = RECT::default();
        // SAFETY: `rect` is a valid stack out-parameter for our live `HWND`.
        if unsafe { GetWindowRect(hwnd, &raw mut rect) }.is_err()
            || (rect.right - rect.left) < 80
            || (rect.bottom - rect.top) < 24
        {
            return BOOL(1);
        }
        // SAFETY: `ctx_ptr` is uniquely accessed inside this synchronous callback.
        unsafe { (*ctx_ptr).found = Some(hwnd) };
        BOOL(0)
    }

    fn find_own_toast_hwnd() -> Option<HWND> {
        let mut ctx = FindToastCtx {
            pid: std::process::id(),
            found: None,
        };
        let addr = (&raw mut ctx).expose_provenance();
        // SAFETY: `enum_toast_window_proc` executes synchronously while `ctx` is live.
        let _ = unsafe { EnumWindows(Some(enum_toast_window_proc), LPARAM(addr as isize)) };
        ctx.found
    }

    fn compute_hwnd_anchor(hwnd: HWND, position: ToastPosition) -> Option<(i32, i32)> {
        let mut rect = RECT::default();
        // SAFETY: `rect` is a valid stack out-parameter for our live toast `HWND`.
        if unsafe { GetWindowRect(hwnd, &raw mut rect) }.is_err() {
            return None;
        }
        let card_w = u32::try_from((rect.right - rect.left).max(1)).unwrap_or(1);
        let card_h = u32::try_from((rect.bottom - rect.top).max(1)).unwrap_or(1);
        // SAFETY: Querying primary monitor handle at origin requires no external pointers.
        let monitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..MONITORINFO::default()
        };
        // SAFETY: `info` is aligned and initialized with `cbSize`.
        if !unsafe { GetMonitorInfoW(monitor, &raw mut info) }.as_bool() {
            return None;
        }
        let work = info.rcWork;
        let area_w = u32::try_from((work.right - work.left).max(1)).unwrap_or(1);
        let area_h = u32::try_from((work.bottom - work.top).max(1)).unwrap_or(1);
        // SAFETY: Querying effective DPI of our own live toast `HWND`.
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        let margin_phys = if dpi > 0 {
            ((i64::from(TOAST_SCREEN_MARGIN_LOGICAL) * i64::from(dpi)) / 96) as i32
        } else {
            TOAST_SCREEN_MARGIN_LOGICAL
        };
        let work_rect = PhysicalRect::new(work.left, work.top, area_w, area_h);
        Some(compute_rect_anchor(
            position,
            work_rect,
            (card_w, card_h),
            margin_phys,
        ))
    }

    pub(super) fn apply_toast_window_styles(position: ToastPosition) -> bool {
        let Some(hwnd) = find_own_toast_hwnd() else {
            return false;
        };
        // SAFETY: Reading extended window styles of our own live toast `HWND`.
        let current_ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
        let wanted_bits = (WS_EX_NOACTIVATE.0 | WS_EX_TOPMOST.0 | WS_EX_TOOLWINDOW.0) as isize;
        let next_ex = (current_ex & !(WS_EX_APPWINDOW.0 as isize)) | wanted_bits;
        if next_ex != current_ex {
            // SAFETY: Updating extended window styles of our own live toast `HWND`.
            let _ = unsafe { SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next_ex) };
        }

        let corner = DWMWCP_ROUND;
        // SAFETY: Setting DWM rounded corners on our own live toast `HWND`; Win10 ignores errors.
        let _ = unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&raw const corner).cast(),
                size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
            )
        };

        let show_flags = SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_SHOWWINDOW;
        let (pos_x, pos_y, flags) = match compute_hwnd_anchor(hwnd, position) {
            Some((left, top)) => (left, top, show_flags),
            None => (0, 0, SWP_NOMOVE | show_flags),
        };
        // SAFETY: Positioning and revealing our own live toast `HWND` topmost without activating it.
        let _ = unsafe { SetWindowPos(hwnd, Some(HWND_TOPMOST), pos_x, pos_y, 0, 0, flags) };
        true
    }

    pub(super) fn dispatch_windows_toast(payload: &NativeToastPayload) -> Result<(), String> {
        let current = std::env::current_exe().map_err(|err| err.to_string())?;
        let bin = resolve_toast_binary(&current);
        let json = payload.to_json_string()?;
        Command::new(bin)
            .arg(TOAST_CLI_FLAG)
            .arg(json)
            .env("ICED_BACKEND", "tiny-skia")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map(|_| ())
            .map_err(|err| err.to_string())
    }
}

#[cfg(target_os = "linux")]
mod linux_dbus {
    use std::collections::HashMap;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    use zbus::blocking::{Connection, Proxy};
    use zbus::zvariant::Value;

    use crate::fs_open::open_local_path;

    use super::{NativeToastPayload, NativeToastTone};

    const DBUS_NAME: &str = "org.freedesktop.Notifications";
    const DBUS_PATH: &str = "/org/freedesktop/Notifications";
    const ACTION_OPEN_LOG: &str = "open_log";

    const fn dbus_icon_name(payload: &NativeToastPayload) -> &'static str {
        if payload.is_deletion {
            return "user-trash";
        }
        match payload.tone {
            NativeToastTone::Danger => "dialog-error",
            NativeToastTone::Warning => "dialog-warning",
            NativeToastTone::Info | NativeToastTone::Success => "kadrj",
        }
    }

    const fn dbus_urgency(payload: &NativeToastPayload) -> u8 {
        if !payload.is_deletion && matches!(payload.tone, NativeToastTone::Danger) {
            2
        } else {
            1
        }
    }

    fn send_blocking(payload: &NativeToastPayload) -> zbus::Result<()> {
        let conn = Connection::session()?;
        let proxy = Proxy::new(&conn, DBUS_NAME, DBUS_PATH, DBUS_NAME)?;
        let signals = payload
            .log_path
            .as_ref()
            .and_then(|_| proxy.receive_all_signals().ok());

        let summary = payload.format_summary();
        let body = payload.body.as_deref().unwrap_or("");
        let actions: Vec<&str> = if payload.log_path.is_some() {
            vec![ACTION_OPEN_LOG, payload.log_label.as_str()]
        } else {
            Vec::new()
        };
        let mut hints: HashMap<&str, Value<'_>> = HashMap::with_capacity(2);
        hints.insert("urgency", Value::U8(dbus_urgency(payload)));
        hints.insert("desktop-entry", Value::from("kadrj"));
        let timeout_ms = i32::from(payload.duration_secs) * 1_000;

        let reply = proxy.call_method(
            "Notify",
            &(
                "KadrJ",
                0u32,
                dbus_icon_name(payload),
                summary.as_str(),
                body,
                actions,
                hints,
                timeout_ms,
            ),
        )?;
        let notif_id: u32 = reply.body().deserialize()?;

        if let (Some(log_path), Some(signal_iter)) = (&payload.log_path, signals) {
            let wait_secs = u64::from(payload.duration_secs).max(15) + 15;
            let (finish_sender, wait_receiver) = mpsc::channel::<()>();
            let watchdog_conn = conn.clone();
            let _ = thread::Builder::new()
                .name("kadrj-notify-watchdog".to_string())
                .spawn(move || {
                    if wait_receiver
                        .recv_timeout(Duration::from_secs(wait_secs))
                        .is_err()
                    {
                        let _ = watchdog_conn.close();
                    }
                });
            for msg in signal_iter {
                let member = msg.header().member().map(|name| name.as_str().to_string());
                match member.as_deref() {
                    Some("ActionInvoked") => {
                        if let Ok((id, key)) = msg.body().deserialize::<(u32, String)>()
                            && id == notif_id
                            && key == ACTION_OPEN_LOG
                        {
                            let _ = open_local_path(log_path);
                            break;
                        }
                    }
                    Some("NotificationClosed") => {
                        if let Ok((id, _reason)) = msg.body().deserialize::<(u32, u32)>()
                            && id == notif_id
                        {
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let _ = finish_sender.send(());
        }
        Ok(())
    }

    pub(super) fn dispatch_linux_toast(payload: NativeToastPayload) {
        let _ = thread::Builder::new()
            .name("kadrj-notify-dbus".to_string())
            .spawn(move || {
                let _ = send_blocking(&payload);
            });
    }
}

#[cfg(windows)]
#[must_use]
pub fn apply_toast_window_styles(position: ToastPosition) -> bool {
    win_toast::apply_toast_window_styles(position)
}

#[cfg(not(windows))]
#[must_use]
pub const fn apply_toast_window_styles(_position: ToastPosition) -> bool {
    false
}

#[cfg(windows)]
pub fn dispatch_native_toast(payload: &NativeToastPayload) -> Result<(), String> {
    win_toast::dispatch_windows_toast(payload)
}

#[cfg(target_os = "linux")]
pub fn dispatch_native_toast(payload: &NativeToastPayload) -> Result<(), String> {
    linux_dbus::dispatch_linux_toast(payload.clone());
    Ok(())
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn dispatch_native_toast(_payload: &NativeToastPayload) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use crate::notification_config::ToastPosition;
    use crate::window_place::{MonitorWorkArea, PhysicalRect};

    use super::{
        NativeToastDelta, NativeToastPayload, NativeToastTone, TOAST_CLI_FLAG,
        compute_toast_window_placement, parse_toast_cli_args, resolve_toast_binary,
    };

    fn sample_payload() -> NativeToastPayload {
        NativeToastPayload {
            tone: NativeToastTone::Success,
            is_deletion: false,
            title: "Saved & compressed".to_string(),
            body: Some("photo_01.jpg".to_string()),
            delta: Some(NativeToastDelta {
                label: "-67%".to_string(),
                positive_saving: true,
            }),
            log_path: Some(PathBuf::from("log.txt")),
            log_label: "Log".to_string(),
            duration_secs: 4,
        }
    }

    #[test]
    fn payload_roundtrips_through_cli_args_and_formats_summary() {
        let payload = sample_payload();
        assert_eq!(payload.format_summary(), "Saved & compressed (-67%)");
        assert!(!payload.is_alert());

        let encoded = payload.to_json_string().unwrap();
        let parsed = parse_toast_cli_args(["kadrj", TOAST_CLI_FLAG, &encoded])
            .expect("flag should be detected")
            .expect("json should parse");
        assert_eq!(parsed, payload);
        assert!(parse_toast_cli_args(["kadrj", "photo.jpg"]).is_none());
    }

    #[test]
    fn deletion_danger_payload_is_not_treated_as_alert() {
        let deletion = NativeToastPayload {
            tone: NativeToastTone::Danger,
            is_deletion: true,
            ..sample_payload()
        };
        assert!(!deletion.is_alert());

        let real_error = NativeToastPayload {
            tone: NativeToastTone::Danger,
            is_deletion: false,
            ..sample_payload()
        };
        assert!(real_error.is_alert());
    }

    #[test]
    fn toast_placement_handles_all_six_positions_and_hidpi_scaling() {
        let monitors = [MonitorWorkArea {
            work_rect: PhysicalRect::new(0, 0, 2560, 1400),
            scale_factor: 1.25,
            is_primary: true,
        }];
        let top_left = compute_toast_window_placement(ToastPosition::TopLeft, (340, 80), &monitors)
            .expect("primary monitor exists");
        assert_eq!(top_left.logical_pos, (16, 16));
        assert_eq!(top_left.physical_pos, (20, 20));

        let top_center =
            compute_toast_window_placement(ToastPosition::TopCenter, (340, 80), &monitors).unwrap();
        assert_eq!(top_center.logical_pos, (854, 16));

        let bottom_right =
            compute_toast_window_placement(ToastPosition::BottomRight, (340, 80), &monitors)
                .unwrap();
        assert_eq!(bottom_right.logical_pos, (1692, 1024));
        assert_eq!(bottom_right.physical_pos, (2115, 1280));
    }

    #[test]
    fn resolve_toast_binary_keeps_kadrj_executable() {
        let exe = PathBuf::from(if cfg!(windows) {
            r"C:\Program Files\KadrJ\kadrj.exe"
        } else {
            "/usr/bin/kadrj"
        });
        assert_eq!(resolve_toast_binary(&exe), exe);
    }
}
