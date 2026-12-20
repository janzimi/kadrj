//! Multi-monitor and multi-DPI window placement math with anti-shrinkage and `Wayland` fallback.

use serde::{Deserialize, Serialize};

pub const MIN_VISIBLE_LOGICAL_WIDTH: u32 = 240;
pub const MIN_VISIBLE_LOGICAL_HEIGHT: u32 = 120;
pub const MIN_WINDOW_LOGICAL_WIDTH: u32 = 320;
pub const MIN_WINDOW_LOGICAL_HEIGHT: u32 = 240;
pub const DEFAULT_WINDOW_LOGICAL_WIDTH: u32 = 1024;
pub const DEFAULT_WINDOW_LOGICAL_HEIGHT: u32 = 680;
const MIN_TITLEBAR_VISIBLE_LOGICAL: u32 = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayBackend {
    Standard,
    Wayland,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhysicalRect {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
}

impl PhysicalRect {
    #[must_use]
    pub const fn new(left: i32, top: i32, width: u32, height: u32) -> Self {
        Self {
            left,
            top,
            width,
            height,
        }
    }

    #[must_use]
    pub fn right(self) -> i64 {
        i64::from(self.left) + i64::from(self.width)
    }

    #[must_use]
    pub fn bottom(self) -> i64 {
        i64::from(self.top) + i64::from(self.height)
    }

    #[must_use]
    pub fn center(self) -> (i64, i64) {
        (
            i64::from(self.left) + i64::from(self.width) / 2,
            i64::from(self.top) + i64::from(self.height) / 2,
        )
    }

    #[must_use]
    pub fn intersection_size(self, other: Self) -> (u32, u32) {
        let overlap_left = i64::from(self.left).max(i64::from(other.left));
        let overlap_top = i64::from(self.top).max(i64::from(other.top));
        let overlap_right = self.right().min(other.right());
        let overlap_bottom = self.bottom().min(other.bottom());

        let overlap_width = (overlap_right - overlap_left).max(0);
        let overlap_height = (overlap_bottom - overlap_top).max(0);

        (
            u32::try_from(overlap_width).unwrap_or(u32::MAX),
            u32::try_from(overlap_height).unwrap_or(u32::MAX),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MonitorWorkArea {
    pub work_rect: PhysicalRect,
    pub scale_factor: f64,
    pub is_primary: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedWindowPlacement {
    pub device_rect: PhysicalRect,
    pub logical_width: u32,
    pub logical_height: u32,
    pub scale_factor: f64,
    pub maximized: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RestoredWindowPlacement {
    pub position: Option<(i32, i32)>,
    pub physical_size: (u32, u32),
    pub logical_size: (u32, u32),
    pub scale_factor: f64,
    pub maximized: bool,
}

#[must_use]
pub fn detect_display_backend_from_env<F>(get_var: F) -> DisplayBackend
where
    F: Fn(&str) -> Option<String>,
{
    if let Some(session_type) = get_var("XDG_SESSION_TYPE")
        && session_type.trim().eq_ignore_ascii_case("wayland")
    {
        return DisplayBackend::Wayland;
    }
    if get_var("WAYLAND_DISPLAY").is_some_and(|val| !val.trim().is_empty()) {
        return DisplayBackend::Wayland;
    }
    DisplayBackend::Standard
}

#[cfg(windows)]
#[must_use]
pub const fn detect_display_backend() -> DisplayBackend {
    DisplayBackend::Standard
}

#[cfg(not(windows))]
#[must_use]
pub fn detect_display_backend() -> DisplayBackend {
    detect_display_backend_from_env(|key| std::env::var(key).ok())
}

fn sanitize_scale(scale: f64) -> f64 {
    if scale.is_finite() && (0.5..=8.0).contains(&scale) {
        scale
    } else {
        1.0
    }
}

fn logical_to_physical(logical: u32, scale: f64) -> u32 {
    ((f64::from(logical) * scale).round() as u32).max(1)
}

fn physical_to_logical(physical: u32, scale: f64) -> u32 {
    ((f64::from(physical) / scale).round() as u32).max(1)
}

fn same_scale(first: f64, second: f64) -> bool {
    (first - second).abs() < 1e-3
}

fn clamp_i64_to_i32(value: i64) -> i32 {
    i32::try_from(value.clamp(i64::from(i32::MIN), i64::from(i32::MAX))).unwrap_or(0)
}

fn squared_center_distance(first: PhysicalRect, second: PhysicalRect) -> i128 {
    let (first_horiz, first_vert) = first.center();
    let (second_horiz, second_vert) = second.center();
    let delta_horiz = i128::from(first_horiz) - i128::from(second_horiz);
    let delta_vert = i128::from(first_vert) - i128::from(second_vert);
    delta_horiz * delta_horiz + delta_vert * delta_vert
}

fn pick_primary_monitor(monitors: &[MonitorWorkArea]) -> Option<&MonitorWorkArea> {
    monitors
        .iter()
        .find(|mon| mon.is_primary)
        .or_else(|| monitors.first())
}

fn pick_target_monitor(
    saved_rect: PhysicalRect,
    monitors: &[MonitorWorkArea],
) -> Option<&MonitorWorkArea> {
    monitors
        .iter()
        .max_by(|first, second| {
            let (first_w, first_h) = saved_rect.intersection_size(first.work_rect);
            let (second_w, second_h) = saved_rect.intersection_size(second.work_rect);
            let first_area = u64::from(first_w) * u64::from(first_h);
            let second_area = u64::from(second_w) * u64::from(second_h);

            first_area
                .cmp(&second_area)
                .then_with(|| {
                    let first_dist = squared_center_distance(saved_rect, first.work_rect);
                    let second_dist = squared_center_distance(saved_rect, second.work_rect);
                    second_dist.cmp(&first_dist)
                })
                .then_with(|| first.is_primary.cmp(&second.is_primary))
        })
        .or_else(|| pick_primary_monitor(monitors))
}

fn has_sufficient_visible_region(rect: PhysicalRect, monitors: &[MonitorWorkArea]) -> bool {
    monitors.iter().any(|mon| {
        let scale = sanitize_scale(mon.scale_factor);
        let min_vis_width =
            logical_to_physical(MIN_VISIBLE_LOGICAL_WIDTH, scale).min(mon.work_rect.width.max(1));
        let min_vis_height =
            logical_to_physical(MIN_VISIBLE_LOGICAL_HEIGHT, scale).min(mon.work_rect.height.max(1));
        let titlebar_margin = i64::from(logical_to_physical(MIN_TITLEBAR_VISIBLE_LOGICAL, scale));

        let (vis_width, vis_height) = rect.intersection_size(mon.work_rect);
        let top_i64 = i64::from(rect.top);
        let titlebar_accessible = top_i64 >= i64::from(mon.work_rect.top)
            && top_i64 <= mon.work_rect.bottom() - titlebar_margin;

        vis_width >= min_vis_width && vis_height >= min_vis_height && titlebar_accessible
    })
}

fn clamp_size_to_work_area(
    desired_width: u32,
    desired_height: u32,
    work_rect: PhysicalRect,
    scale: f64,
) -> (u32, u32) {
    let min_phys_width = logical_to_physical(MIN_WINDOW_LOGICAL_WIDTH, scale);
    let min_phys_height = logical_to_physical(MIN_WINDOW_LOGICAL_HEIGHT, scale);
    let max_width = work_rect.width.max(1);
    let max_height = work_rect.height.max(1);

    let clamped_width = desired_width
        .clamp(min_phys_width.min(max_width), max_width)
        .max(1);
    let clamped_height = desired_height
        .clamp(min_phys_height.min(max_height), max_height)
        .max(1);

    (clamped_width, clamped_height)
}

#[must_use]
pub fn capture_window_placement(
    device_rect: PhysicalRect,
    scale_factor: f64,
    maximized: bool,
    previous: Option<&SavedWindowPlacement>,
) -> SavedWindowPlacement {
    if maximized && let Some(prev) = previous {
        let prev_scale = sanitize_scale(prev.scale_factor);
        let min_phys_width = logical_to_physical(MIN_WINDOW_LOGICAL_WIDTH, prev_scale);
        let min_phys_height = logical_to_physical(MIN_WINDOW_LOGICAL_HEIGHT, prev_scale);
        return SavedWindowPlacement {
            device_rect: PhysicalRect::new(
                prev.device_rect.left,
                prev.device_rect.top,
                prev.device_rect.width.max(min_phys_width),
                prev.device_rect.height.max(min_phys_height),
            ),
            logical_width: prev.logical_width.max(MIN_WINDOW_LOGICAL_WIDTH),
            logical_height: prev.logical_height.max(MIN_WINDOW_LOGICAL_HEIGHT),
            scale_factor: prev_scale,
            maximized: true,
        };
    }

    let scale = sanitize_scale(scale_factor);
    let raw_logical_width =
        physical_to_logical(device_rect.width.max(1), scale).max(MIN_WINDOW_LOGICAL_WIDTH);
    let raw_logical_height =
        physical_to_logical(device_rect.height.max(1), scale).max(MIN_WINDOW_LOGICAL_HEIGHT);

    // Prevent monotonic 1px window shrinkage across repeated fractional-DPI save/restore cycles.
    let (logical_width, logical_height, stored_width, stored_height) = if let Some(prev) = previous
        && same_scale(sanitize_scale(prev.scale_factor), scale)
    {
        let prev_phys_width = logical_to_physical(prev.logical_width, scale);
        let prev_phys_height = logical_to_physical(prev.logical_height, scale);
        let keep_width = prev.device_rect.width.abs_diff(device_rect.width) <= 1
            || prev_phys_width.abs_diff(device_rect.width) <= 1;
        let keep_height = prev.device_rect.height.abs_diff(device_rect.height) <= 1
            || prev_phys_height.abs_diff(device_rect.height) <= 1;

        let (kept_logical_w, kept_phys_w) = if keep_width {
            (
                prev.logical_width.max(MIN_WINDOW_LOGICAL_WIDTH),
                prev.device_rect.width.max(1),
            )
        } else {
            (raw_logical_width, device_rect.width.max(1))
        };
        let (kept_logical_h, kept_phys_h) = if keep_height {
            (
                prev.logical_height.max(MIN_WINDOW_LOGICAL_HEIGHT),
                prev.device_rect.height.max(1),
            )
        } else {
            (raw_logical_height, device_rect.height.max(1))
        };
        (kept_logical_w, kept_logical_h, kept_phys_w, kept_phys_h)
    } else {
        (
            raw_logical_width,
            raw_logical_height,
            device_rect.width.max(1),
            device_rect.height.max(1),
        )
    };

    SavedWindowPlacement {
        device_rect: PhysicalRect::new(
            device_rect.left,
            device_rect.top,
            stored_width,
            stored_height,
        ),
        logical_width,
        logical_height,
        scale_factor: scale,
        maximized,
    }
}

fn default_window_placement(monitors: &[MonitorWorkArea]) -> RestoredWindowPlacement {
    let primary = pick_primary_monitor(monitors);
    let scale = primary.map_or(1.0, |mon| sanitize_scale(mon.scale_factor));
    let default_phys_width = logical_to_physical(DEFAULT_WINDOW_LOGICAL_WIDTH, scale);
    let default_phys_height = logical_to_physical(DEFAULT_WINDOW_LOGICAL_HEIGHT, scale);
    let (phys_width, phys_height) =
        primary.map_or((default_phys_width, default_phys_height), |mon| {
            clamp_size_to_work_area(
                default_phys_width,
                default_phys_height,
                mon.work_rect,
                scale,
            )
        });
    RestoredWindowPlacement {
        position: None,
        physical_size: (phys_width, phys_height),
        logical_size: (
            physical_to_logical(phys_width, scale),
            physical_to_logical(phys_height, scale),
        ),
        scale_factor: scale,
        maximized: false,
    }
}

fn resolve_scaled_sizes(
    saved: &SavedWindowPlacement,
    target_scale: f64,
    work_rect: Option<PhysicalRect>,
) -> ((u32, u32), (u32, u32)) {
    let saved_scale = sanitize_scale(saved.scale_factor);
    let saved_logical_width = saved.logical_width.max(MIN_WINDOW_LOGICAL_WIDTH);
    let saved_logical_height = saved.logical_height.max(MIN_WINDOW_LOGICAL_HEIGHT);
    let min_phys_width = logical_to_physical(MIN_WINDOW_LOGICAL_WIDTH, target_scale);
    let min_phys_height = logical_to_physical(MIN_WINDOW_LOGICAL_HEIGHT, target_scale);

    let desired_phys_width =
        if same_scale(saved_scale, target_scale) && saved.device_rect.width >= min_phys_width {
            saved.device_rect.width
        } else {
            logical_to_physical(saved_logical_width, target_scale).max(min_phys_width)
        };
    let desired_phys_height =
        if same_scale(saved_scale, target_scale) && saved.device_rect.height >= min_phys_height {
            saved.device_rect.height
        } else {
            logical_to_physical(saved_logical_height, target_scale).max(min_phys_height)
        };

    let (phys_width, phys_height) = work_rect
        .map_or((desired_phys_width, desired_phys_height), |rect| {
            clamp_size_to_work_area(desired_phys_width, desired_phys_height, rect, target_scale)
        });
    let logical_size = if phys_width == desired_phys_width && phys_height == desired_phys_height {
        (saved_logical_width, saved_logical_height)
    } else {
        (
            physical_to_logical(phys_width, target_scale),
            physical_to_logical(phys_height, target_scale),
        )
    };
    ((phys_width, phys_height), logical_size)
}

#[must_use]
pub fn restore_window_placement(
    saved: Option<&SavedWindowPlacement>,
    monitors: &[MonitorWorkArea],
    backend: DisplayBackend,
) -> RestoredWindowPlacement {
    let Some(saved) = saved else {
        return default_window_placement(monitors);
    };

    let saved_scale = sanitize_scale(saved.scale_factor);
    if backend == DisplayBackend::Wayland {
        let primary = pick_primary_monitor(monitors);
        let target_scale = primary.map_or(saved_scale, |mon| sanitize_scale(mon.scale_factor));
        let (physical_size, logical_size) =
            resolve_scaled_sizes(saved, target_scale, primary.map(|mon| mon.work_rect));
        return RestoredWindowPlacement {
            position: None,
            physical_size,
            logical_size,
            scale_factor: target_scale,
            maximized: saved.maximized,
        };
    }

    let Some(target_monitor) = pick_target_monitor(saved.device_rect, monitors) else {
        let (physical_size, logical_size) = resolve_scaled_sizes(saved, saved_scale, None);
        return RestoredWindowPlacement {
            position: None,
            physical_size,
            logical_size,
            scale_factor: saved_scale,
            maximized: saved.maximized,
        };
    };

    let target_scale = sanitize_scale(target_monitor.scale_factor);
    let ((phys_width, phys_height), logical_size) =
        resolve_scaled_sizes(saved, target_scale, Some(target_monitor.work_rect));
    let candidate_rect = PhysicalRect::new(
        saved.device_rect.left,
        saved.device_rect.top,
        phys_width,
        phys_height,
    );

    let (final_left, final_top) = if has_sufficient_visible_region(candidate_rect, monitors) {
        (candidate_rect.left, candidate_rect.top)
    } else {
        let work = target_monitor.work_rect;
        let max_left = (work.right() - i64::from(phys_width)).max(i64::from(work.left));
        let max_top = (work.bottom() - i64::from(phys_height)).max(i64::from(work.top));
        let clamped_left = i64::from(saved.device_rect.left).clamp(i64::from(work.left), max_left);
        let clamped_top = i64::from(saved.device_rect.top).clamp(i64::from(work.top), max_top);
        (
            clamp_i64_to_i32(clamped_left),
            clamp_i64_to_i32(clamped_top),
        )
    };

    RestoredWindowPlacement {
        position: Some((final_left, final_top)),
        physical_size: (phys_width, phys_height),
        logical_size,
        scale_factor: target_scale,
        maximized: saved.maximized,
    }
}

#[must_use]
pub const fn always_on_top_supported(backend: DisplayBackend) -> bool {
    !matches!(backend, DisplayBackend::Wayland)
}

#[cfg(windows)]
unsafe extern "system" fn enum_monitor_proc(
    hmonitor: windows::Win32::Graphics::Gdi::HMONITOR,
    _hdc: windows::Win32::Graphics::Gdi::HDC,
    _clip: *mut windows::Win32::Foundation::RECT,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::core::BOOL {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;
    use windows::core::BOOL;

    let list_ptr = std::ptr::with_exposed_provenance_mut::<Vec<MonitorWorkArea>>(lparam.0 as usize);
    if list_ptr.is_null() {
        return BOOL(1);
    }

    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..MONITORINFO::default()
    };

    // SAFETY: `info` is valid, aligned, and initialized with `cbSize`.
    let got_info = unsafe { GetMonitorInfoW(hmonitor, &raw mut info) };
    if !got_info.as_bool() {
        return BOOL(1);
    }

    let mut dpi_x: u32 = 96;
    let mut dpi_y: u32 = 96;
    // SAFETY: Output pointers refer to valid stack locals for a live `HMONITOR`.
    let dpi_res =
        unsafe { GetDpiForMonitor(hmonitor, MDT_EFFECTIVE_DPI, &raw mut dpi_x, &raw mut dpi_y) };
    let scale_factor = if dpi_res.is_ok() && dpi_x > 0 {
        sanitize_scale(f64::from(dpi_x) / 96.0)
    } else {
        1.0
    };

    let work = info.rcWork;
    let width = u32::try_from(i64::from(work.right) - i64::from(work.left)).unwrap_or(0);
    let height = u32::try_from(i64::from(work.bottom) - i64::from(work.top)).unwrap_or(0);
    if width == 0 || height == 0 {
        return BOOL(1);
    }

    let area = MonitorWorkArea {
        work_rect: PhysicalRect::new(work.left, work.top, width, height),
        scale_factor,
        is_primary: (info.dwFlags & MONITORINFOF_PRIMARY) != 0,
    };

    // SAFETY: `list_ptr` was created from `&mut monitors` in `query_monitors` and outlives this synchronous callback.
    let monitors = unsafe { &mut *list_ptr };
    monitors.push(area);

    BOOL(1)
}

#[cfg(windows)]
#[must_use]
pub fn query_monitors() -> Vec<MonitorWorkArea> {
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::Graphics::Gdi::EnumDisplayMonitors;

    let mut monitors = Vec::new();
    let addr = (&raw mut monitors).expose_provenance();

    // SAFETY: `enum_monitor_proc` runs synchronously while `monitors` is alive and unaliased.
    let _ =
        unsafe { EnumDisplayMonitors(None, None, Some(enum_monitor_proc), LPARAM(addr as isize)) };

    monitors
}

#[cfg(not(windows))]
#[must_use]
pub const fn query_monitors() -> Vec<MonitorWorkArea> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::{
        DisplayBackend, MonitorWorkArea, PhysicalRect, SavedWindowPlacement,
        always_on_top_supported, capture_window_placement, detect_display_backend_from_env,
        restore_window_placement,
    };

    #[test]
    fn negative_coordinates_on_left_secondary_monitor_are_preserved() {
        let monitors = [
            MonitorWorkArea {
                work_rect: PhysicalRect::new(0, 0, 1920, 1040),
                scale_factor: 1.0,
                is_primary: true,
            },
            MonitorWorkArea {
                work_rect: PhysicalRect::new(-1920, 0, 1920, 1040),
                scale_factor: 1.0,
                is_primary: false,
            },
        ];

        let saved =
            capture_window_placement(PhysicalRect::new(-1600, 120, 1100, 720), 1.0, false, None);
        let restored = restore_window_placement(Some(&saved), &monitors, DisplayBackend::Standard);

        assert_eq!(restored.position, Some((-1600, 120)));
        assert_eq!(restored.physical_size, (1100, 720));
        assert_eq!(restored.logical_size, (1100, 720));
    }

    #[test]
    fn disconnected_secondary_monitor_relocates_window_onto_primary() {
        let primary_only = [MonitorWorkArea {
            work_rect: PhysicalRect::new(0, 0, 1920, 1040),
            scale_factor: 1.0,
            is_primary: true,
        }];

        let saved =
            capture_window_placement(PhysicalRect::new(-1600, 120, 1000, 700), 1.0, false, None);
        let restored =
            restore_window_placement(Some(&saved), &primary_only, DisplayBackend::Standard);

        assert_eq!(restored.position, Some((0, 120)));
        assert_eq!(restored.physical_size, (1000, 700));
    }

    #[test]
    fn insufficient_visible_overlap_below_240x120_triggers_clamping() {
        let monitors = [MonitorWorkArea {
            work_rect: PhysicalRect::new(0, 0, 1920, 1040),
            scale_factor: 1.0,
            is_primary: true,
        }];

        // Only 180px wide remains visible on the right edge (< 240px threshold).
        let almost_offscreen =
            capture_window_placement(PhysicalRect::new(1740, 100, 900, 600), 1.0, false, None);
        let clamped =
            restore_window_placement(Some(&almost_offscreen), &monitors, DisplayBackend::Standard);
        assert_eq!(clamped.position, Some((1020, 100)));

        // 300x200 visible with accessible titlebar is preserved as-is.
        let mostly_visible =
            capture_window_placement(PhysicalRect::new(1620, 100, 900, 600), 1.0, false, None);
        let kept =
            restore_window_placement(Some(&mostly_visible), &monitors, DisplayBackend::Standard);
        assert_eq!(kept.position, Some((1620, 100)));
    }

    #[test]
    fn fractional_dpi_repeated_save_restore_does_not_shrink_window() {
        let monitors = [MonitorWorkArea {
            work_rect: PhysicalRect::new(0, 0, 2560, 1400),
            scale_factor: 1.25,
            is_primary: true,
        }];

        let mut saved =
            capture_window_placement(PhysicalRect::new(125, 90, 1281, 851), 1.25, false, None);
        let initial_logical = (saved.logical_width, saved.logical_height);

        for _ in 0..20 {
            let restored =
                restore_window_placement(Some(&saved), &monitors, DisplayBackend::Standard);
            let (left, top) = restored.position.expect("standard backend keeps position");
            // Simulate a 1px OS rounding jitter on the reported physical frame.
            let jittered = PhysicalRect::new(
                left,
                top,
                restored.physical_size.0.saturating_sub(1),
                restored.physical_size.1.saturating_sub(1),
            );
            saved = capture_window_placement(jittered, 1.25, restored.maximized, Some(&saved));
        }

        assert_eq!((saved.logical_width, saved.logical_height), initial_logical);
    }

    #[test]
    fn multi_dpi_transfer_rescales_physical_size_while_preserving_logical_size() {
        let external_100 = [MonitorWorkArea {
            work_rect: PhysicalRect::new(0, 0, 1920, 1040),
            scale_factor: 1.0,
            is_primary: true,
        }];

        let saved_on_hidpi =
            capture_window_placement(PhysicalRect::new(150, 120, 1500, 1050), 1.5, false, None);
        assert_eq!(
            (saved_on_hidpi.logical_width, saved_on_hidpi.logical_height),
            (1000, 700)
        );

        let restored = restore_window_placement(
            Some(&saved_on_hidpi),
            &external_100,
            DisplayBackend::Standard,
        );
        assert_eq!(restored.logical_size, (1000, 700));
        assert_eq!(restored.physical_size, (1000, 700));
        assert!((restored.scale_factor - 1.0).abs() < 1e-6);
    }

    #[test]
    fn wayland_fallback_omits_global_position_and_preserves_size_and_maximized() {
        let monitors = [MonitorWorkArea {
            work_rect: PhysicalRect::new(0, 0, 1920, 1040),
            scale_factor: 1.25,
            is_primary: true,
        }];

        let saved =
            capture_window_placement(PhysicalRect::new(100, 100, 1280, 800), 1.25, true, None);
        let restored = restore_window_placement(Some(&saved), &monitors, DisplayBackend::Wayland);

        assert_eq!(restored.position, None);
        assert_eq!(restored.physical_size, (1280, 800));
        assert!(restored.maximized);
    }

    #[test]
    fn detect_display_backend_identifies_wayland_and_x11() {
        let wayland_session = |key: &str| match key {
            "XDG_SESSION_TYPE" => Some("wayland".to_string()),
            _ => None,
        };
        assert_eq!(
            detect_display_backend_from_env(wayland_session),
            DisplayBackend::Wayland
        );

        let wayland_display = |key: &str| match key {
            "WAYLAND_DISPLAY" => Some("wayland-0".to_string()),
            _ => None,
        };
        assert_eq!(
            detect_display_backend_from_env(wayland_display),
            DisplayBackend::Wayland
        );

        let x11 = |key: &str| match key {
            "XDG_SESSION_TYPE" => Some("x11".to_string()),
            _ => None,
        };
        assert_eq!(
            detect_display_backend_from_env(x11),
            DisplayBackend::Standard
        );
    }

    #[test]
    fn maximizing_preserves_previous_normal_rect() {
        let normal =
            capture_window_placement(PhysicalRect::new(120, 80, 1024, 680), 1.25, false, None);
        let maximized = capture_window_placement(
            PhysicalRect::new(0, 0, 2560, 1400),
            1.25,
            true,
            Some(&normal),
        );

        assert!(maximized.maximized);
        assert_eq!(maximized.device_rect, normal.device_rect);
        assert_eq!(maximized.logical_width, normal.logical_width);
        assert_eq!(maximized.logical_height, normal.logical_height);
    }

    #[test]
    fn zero_device_rect_with_empty_monitors_enforces_minimum_window_size() {
        let malformed = SavedWindowPlacement {
            device_rect: PhysicalRect::new(0, 0, 0, 0),
            logical_width: 0,
            logical_height: 0,
            scale_factor: 1.0,
            maximized: false,
        };

        let restored = restore_window_placement(Some(&malformed), &[], DisplayBackend::Standard);
        assert_eq!(restored.position, None);
        assert_eq!(restored.physical_size, (320, 240));
        assert_eq!(restored.logical_size, (320, 240));
    }

    #[test]
    fn always_on_top_is_supported_on_standard_and_disabled_on_wayland() {
        assert!(always_on_top_supported(DisplayBackend::Standard));
        assert!(!always_on_top_supported(DisplayBackend::Wayland));
    }
}
