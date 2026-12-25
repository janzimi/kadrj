//! Borderless Win32 window chrome (`WM_NCCALCSIZE`, `WM_NCHITTEST`, DWM shadow/rounding,
//! Aero Snap, Windows 11 Snap Layouts via `HTMAXBUTTON`, and native caption system menu).

#[cfg(windows)]
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

const RESIZE_BORDER_LOGICAL_PX: f32 = 6.0;
const TOP_RESIZE_BORDER_LOGICAL_PX: f32 = 5.0;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Win32ChromeMetrics {
    pub top_bar_height: f32,
    pub left_interactive_w: f32,
    pub right_interactive_w: f32,
    pub max_btn_right_offset: f32,
    pub max_btn_width: f32,
    pub fullscreen: bool,
    pub overlay_active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChromeHitZone {
    Client,
    Caption,
    MaxButton,
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[must_use]
pub fn classify_hit_test(
    local: (i32, i32),
    size: (i32, i32),
    scale: f32,
    maximized: bool,
    metrics: Win32ChromeMetrics,
) -> ChromeHitZone {
    let (lx, ly) = local;
    let (win_w, win_h) = size;
    if metrics.fullscreen || win_w <= 0 || win_h <= 0 {
        return ChromeHitZone::Client;
    }

    let safe_scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };

    if !maximized {
        let border = (RESIZE_BORDER_LOGICAL_PX * safe_scale).round().max(1.0) as i32;
        let top_border = (TOP_RESIZE_BORDER_LOGICAL_PX * safe_scale).round().max(1.0) as i32;

        let on_left = lx < border;
        let on_right = lx >= win_w - border;
        let on_top = ly < top_border;
        let on_bottom = ly >= win_h - border;

        match (on_left, on_right, on_top, on_bottom) {
            (true, _, true, _) => return ChromeHitZone::TopLeft,
            (_, true, true, _) => return ChromeHitZone::TopRight,
            (true, _, _, true) => return ChromeHitZone::BottomLeft,
            (_, true, _, true) => return ChromeHitZone::BottomRight,
            (true, _, _, _) => return ChromeHitZone::Left,
            (_, true, _, _) => return ChromeHitZone::Right,
            (_, _, true, _) => return ChromeHitZone::Top,
            (_, _, _, true) => return ChromeHitZone::Bottom,
            _ => {}
        }
    }

    if metrics.overlay_active {
        return ChromeHitZone::Client;
    }

    let top_h = (metrics.top_bar_height * safe_scale).round().max(0.0) as i32;
    if ly < 0 || ly >= top_h {
        return ChromeHitZone::Client;
    }

    if metrics.max_btn_width > 0.0 {
        let max_right = win_w - (metrics.max_btn_right_offset * safe_scale).round().max(0.0) as i32;
        let max_left = max_right - (metrics.max_btn_width * safe_scale).round().max(0.0) as i32;
        if lx >= max_left && lx < max_right {
            return ChromeHitZone::MaxButton;
        }
    }

    let left_w = (metrics.left_interactive_w * safe_scale).round().max(0.0) as i32;
    let right_w = (metrics.right_interactive_w * safe_scale).round().max(0.0) as i32;
    if lx < left_w || lx >= win_w - right_w {
        return ChromeHitZone::Client;
    }

    ChromeHitZone::Caption
}

#[cfg(windows)]
mod imp {
    use std::ptr;
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    };

    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::Graphics::Dwm::{
        DWM_WINDOW_CORNER_PREFERENCE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
        DWMWCP_ROUND, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
    };
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, ScreenToClient,
    };
    use windows::Win32::UI::Controls::MARGINS;
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GW_OWNER, GWL_STYLE, GetClientRect, GetSystemMenu, GetWindow,
        GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, HTBOTTOM, HTBOTTOMLEFT,
        HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTMAXBUTTON, HTRIGHT, HTTOP, HTTOPLEFT,
        HTTOPRIGHT, IsWindowVisible, IsZoomed, NCCALCSIZE_PARAMS, PostMessageW, SC_MAXIMIZE,
        SC_RESTORE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
        SetWindowLongPtrW, SetWindowPos, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON,
        TrackPopupMenuEx, WM_CAPTURECHANGED, WM_MOUSEMOVE, WM_NCCALCSIZE, WM_NCDESTROY,
        WM_NCHITTEST, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_NCMOUSEMOVE, WM_NCRBUTTONUP,
        WM_SYSCOMMAND, WS_CAPTION, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU,
        WS_THICKFRAME,
    };
    use windows::core::BOOL;

    use super::{ChromeHitZone, Win32ChromeMetrics, classify_hit_test};

    const SUBCLASS_ID: usize = 0x4B44_524A;

    pub(super) struct ChromeShared {
        pub(super) metrics: Mutex<Win32ChromeMetrics>,
        pub(super) max_hovered: AtomicBool,
        pub(super) max_pressed: AtomicBool,
    }

    struct SubclassState {
        shared: Arc<ChromeShared>,
    }

    struct FindWindowCtx {
        pid: u32,
        found: Option<HWND>,
    }

    const fn hit_zone_to_win32(zone: ChromeHitZone) -> u32 {
        match zone {
            ChromeHitZone::Client => HTCLIENT,
            ChromeHitZone::Caption => HTCAPTION,
            ChromeHitZone::MaxButton => HTMAXBUTTON,
            ChromeHitZone::Left => HTLEFT,
            ChromeHitZone::Right => HTRIGHT,
            ChromeHitZone::Top => HTTOP,
            ChromeHitZone::Bottom => HTBOTTOM,
            ChromeHitZone::TopLeft => HTTOPLEFT,
            ChromeHitZone::TopRight => HTTOPRIGHT,
            ChromeHitZone::BottomLeft => HTBOTTOMLEFT,
            ChromeHitZone::BottomRight => HTBOTTOMRIGHT,
        }
    }

    fn unpack_point(lparam: LPARAM) -> (i32, i32) {
        let x = i32::from((lparam.0 & 0xFFFF) as i16);
        let y = i32::from(((lparam.0 >> 16) & 0xFFFF) as i16);
        (x, y)
    }

    pub(super) fn hwnd_from_raw(raw: isize) -> HWND {
        HWND(ptr::with_exposed_provenance_mut(raw as usize))
    }

    unsafe extern "system" fn enum_own_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx_ptr = ptr::with_exposed_provenance_mut::<FindWindowCtx>(lparam.0 as usize);
        if ctx_ptr.is_null() {
            return BOOL(0);
        }

        // SAFETY: `ctx_ptr` points to a valid `FindWindowCtx` on `find_own_main_hwnd`'s stack.
        let target_pid = unsafe { (*ctx_ptr).pid };

        let mut pid: u32 = 0;
        // SAFETY: `hwnd` is a live window handle supplied by `EnumWindows` and `pid` is stack-allocated.
        let _ = unsafe { GetWindowThreadProcessId(hwnd, Some(&raw mut pid)) };
        if pid != target_pid {
            return BOOL(1);
        }

        // SAFETY: `hwnd` is a live top-level window enumerated by Windows.
        let visible = unsafe { IsWindowVisible(hwnd) }.as_bool();
        if !visible {
            return BOOL(1);
        }

        // SAFETY: Querying the owner of a live `HWND` does not mutate state.
        let has_owner = unsafe { GetWindow(hwnd, GW_OWNER) }.is_ok();
        if has_owner {
            return BOOL(1);
        }

        let mut rect = RECT::default();
        // SAFETY: `rect` is a valid aligned out-parameter for a live `HWND`.
        let got_rect = unsafe { GetWindowRect(hwnd, &raw mut rect) }.is_ok();
        if !got_rect || (rect.right - rect.left) < 200 || (rect.bottom - rect.top) < 100 {
            return BOOL(1);
        }

        // SAFETY: `ctx_ptr` is uniquely accessed inside this synchronous callback.
        unsafe { (*ctx_ptr).found = Some(hwnd) };
        BOOL(0)
    }

    pub(super) fn find_own_main_hwnd() -> Option<HWND> {
        let mut ctx = FindWindowCtx {
            pid: std::process::id(),
            found: None,
        };
        let addr = (&raw mut ctx).expose_provenance();
        // SAFETY: `enum_own_windows_proc` executes synchronously while `ctx` is live.
        let _ = unsafe { EnumWindows(Some(enum_own_windows_proc), LPARAM(addr as isize)) };
        ctx.found
    }

    const WANTED_CHROME_STYLE: isize =
        (WS_CAPTION.0 | WS_THICKFRAME.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0 | WS_SYSMENU.0)
            as isize;

    pub(super) fn ensure_window_chrome_styles(hwnd: HWND) {
        // SAFETY: Reading window style bits of our own live `HWND`.
        let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) };
        let has_wanted = (style & WANTED_CHROME_STYLE) == WANTED_CHROME_STYLE;
        let has_popup = (style & (WS_POPUP.0 as isize)) != 0;
        if !has_wanted || has_popup {
            apply_window_chrome_styles(hwnd);
        }
    }

    pub(super) fn apply_window_chrome_styles(hwnd: HWND) {
        // SAFETY: Reading window style bits of our own live `HWND`.
        let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) };
        let desired = (style & !(WS_POPUP.0 as isize)) | WANTED_CHROME_STYLE;
        if desired != style {
            // SAFETY: Updating overlapped chrome style flags on our own live `HWND`.
            let _ = unsafe { SetWindowLongPtrW(hwnd, GWL_STYLE, desired) };
        }

        let margins = MARGINS {
            cxLeftWidth: 0,
            cxRightWidth: 0,
            cyTopHeight: 1,
            cyBottomHeight: 0,
        };
        // SAFETY: `margins` is a valid stack struct passed to DWM for our own `HWND`.
        let _ = unsafe { DwmExtendFrameIntoClientArea(hwnd, &raw const margins) };

        let corner = DWMWCP_ROUND;
        // SAFETY: `corner` is a valid `DWM_WINDOW_CORNER_PREFERENCE` value; Win10 safely returns an error.
        let _ = unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&raw const corner).cast(),
                size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
            )
        };

        // SAFETY: Forces Windows to recalculate the non-client frame without moving or resizing.
        let _ = unsafe {
            SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
    }

    pub(super) fn apply_fullscreen_chrome_styles(hwnd: HWND) {
        let margins = MARGINS {
            cxLeftWidth: 0,
            cxRightWidth: 0,
            cyTopHeight: 0,
            cyBottomHeight: 0,
        };
        // SAFETY: `margins` is a valid stack struct passed to DWM for our own `HWND`.
        let _ = unsafe { DwmExtendFrameIntoClientArea(hwnd, &raw const margins) };

        let corner = DWMWCP_DONOTROUND;
        // SAFETY: `corner` is a valid `DWM_WINDOW_CORNER_PREFERENCE` value; Win10 safely returns an error.
        let _ = unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&raw const corner).cast(),
                size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
            )
        };
    }

    fn handle_nccalcsize(
        hwnd: HWND,
        wparam: WPARAM,
        lparam: LPARAM,
        fullscreen: bool,
    ) -> Option<LRESULT> {
        if fullscreen || wparam.0 == 0 {
            return None;
        }

        // SAFETY: Querying maximized state of our live `HWND`.
        let zoomed = unsafe { IsZoomed(hwnd) }.as_bool();
        if zoomed {
            // SAFETY: Finding the monitor nearest to our live `HWND`.
            let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..MONITORINFO::default()
            };
            // SAFETY: `info` is aligned and initialized with `cbSize`.
            let got_info = unsafe { GetMonitorInfoW(monitor, &raw mut info) }.as_bool();
            let params_ptr =
                ptr::with_exposed_provenance_mut::<NCCALCSIZE_PARAMS>(lparam.0 as usize);
            if got_info && !params_ptr.is_null() {
                // SAFETY: When `wparam != 0`, Windows passes a valid mutable `NCCALCSIZE_PARAMS` pointer.
                unsafe { (*params_ptr).rgrc[0] = info.rcWork };
            }
        }

        Some(LRESULT(0))
    }

    fn handle_nchittest(hwnd: HWND, lparam: LPARAM, shared: &ChromeShared) -> Option<LRESULT> {
        let metrics = shared
            .metrics
            .lock()
            .map_or_else(|err| *err.into_inner(), |guard| *guard);
        if metrics.fullscreen {
            shared.max_hovered.store(false, Ordering::Relaxed);
            return None;
        }

        let (screen_x, screen_y) = unpack_point(lparam);
        let mut pt = POINT {
            x: screen_x,
            y: screen_y,
        };
        // SAFETY: `pt` is a valid aligned stack `POINT` for our live `HWND`.
        if !unsafe { ScreenToClient(hwnd, &raw mut pt) }.as_bool() {
            return None;
        }

        let mut client = RECT::default();
        // SAFETY: `client` is a valid stack out-parameter for our live `HWND`.
        if unsafe { GetClientRect(hwnd, &raw mut client) }.is_err() {
            return None;
        }

        // SAFETY: Querying effective DPI for our live `HWND`.
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        let scale = if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 };

        // SAFETY: Querying maximized state for our live `HWND`.
        let maximized = unsafe { IsZoomed(hwnd) }.as_bool();

        let local = (pt.x, pt.y);
        let size = (client.right - client.left, client.bottom - client.top);
        let zone = classify_hit_test(local, size, scale, maximized, metrics);
        shared
            .max_hovered
            .store(zone == ChromeHitZone::MaxButton, Ordering::Relaxed);
        Some(LRESULT(hit_zone_to_win32(zone) as isize))
    }

    fn handle_caption_system_menu(hwnd: HWND, lparam: LPARAM) {
        // SAFETY: Retrieving the window's standard system menu handle.
        let hmenu = unsafe { GetSystemMenu(hwnd, false) };
        if hmenu.is_invalid() {
            return;
        }
        let (x, y) = unpack_point(lparam);
        let flags = (TPM_LEFTALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD).0;
        // SAFETY: Showing the system popup menu for our live `HWND` at the cursor point.
        let cmd = unsafe { TrackPopupMenuEx(hmenu, flags, x, y, hwnd, None) };
        if cmd.0 != 0 {
            // SAFETY: Posting the selected `WM_SYSCOMMAND` back to our own window queue.
            let _ = unsafe {
                PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(cmd.0 as usize), LPARAM(0))
            };
        }
    }

    fn handle_max_button_click(hwnd: HWND, shared: &ChromeShared) {
        if !shared.max_pressed.swap(false, Ordering::Relaxed) {
            return;
        }
        // SAFETY: Checking maximized state of our live `HWND`.
        let zoomed = unsafe { IsZoomed(hwnd) }.as_bool();
        let cmd = if zoomed { SC_RESTORE } else { SC_MAXIMIZE };
        // SAFETY: Posting `SC_MAXIMIZE`/`SC_RESTORE` to our own window message queue.
        let _ = unsafe { PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(cmd as usize), LPARAM(0)) };
    }

    unsafe extern "system" fn chrome_subclass_proc(
        hwnd: HWND,
        umsg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        uidsubclass: usize,
        dwrefdata: usize,
    ) -> LRESULT {
        let state_ptr = ptr::with_exposed_provenance_mut::<SubclassState>(dwrefdata);

        if umsg == WM_NCDESTROY {
            // SAFETY: Removing our own subclass callback during window destruction.
            let _ = unsafe { RemoveWindowSubclass(hwnd, Some(chrome_subclass_proc), uidsubclass) };
            if !state_ptr.is_null() {
                // SAFETY: Reclaiming the `Box<SubclassState>` allocated during `install_subclass`.
                drop(unsafe { Box::from_raw(state_ptr) });
            }
            // SAFETY: Forwarding `WM_NCDESTROY` to the next window procedure in the subclass chain.
            return unsafe { DefSubclassProc(hwnd, umsg, wparam, lparam) };
        }

        if state_ptr.is_null() {
            // SAFETY: Forwarding unhandled message to the default subclass chain.
            return unsafe { DefSubclassProc(hwnd, umsg, wparam, lparam) };
        }

        // SAFETY: `state_ptr` remains valid until `WM_NCDESTROY` removes the subclass.
        let shared = unsafe { &(*state_ptr).shared };

        match umsg {
            WM_NCCALCSIZE => {
                let fullscreen = shared
                    .metrics
                    .lock()
                    .map_or_else(|err| err.into_inner().fullscreen, |guard| guard.fullscreen);
                if let Some(res) = handle_nccalcsize(hwnd, wparam, lparam, fullscreen) {
                    return res;
                }
            }
            WM_NCHITTEST => {
                if let Some(res) = handle_nchittest(hwnd, lparam, shared) {
                    return res;
                }
            }
            WM_NCLBUTTONDOWN if wparam.0 as u32 == HTMAXBUTTON => {
                shared.max_pressed.store(true, Ordering::Relaxed);
                return LRESULT(0);
            }
            WM_NCLBUTTONUP if wparam.0 as u32 == HTMAXBUTTON => {
                handle_max_button_click(hwnd, shared);
                return LRESULT(0);
            }
            WM_NCRBUTTONUP if wparam.0 as u32 == HTCAPTION => {
                handle_caption_system_menu(hwnd, lparam);
                return LRESULT(0);
            }
            WM_NCMOUSEMOVE if wparam.0 as u32 != HTMAXBUTTON => {
                shared.max_hovered.store(false, Ordering::Relaxed);
                shared.max_pressed.store(false, Ordering::Relaxed);
            }
            WM_MOUSEMOVE | WM_CAPTURECHANGED => {
                shared.max_hovered.store(false, Ordering::Relaxed);
                shared.max_pressed.store(false, Ordering::Relaxed);
            }
            _ => {}
        }

        // SAFETY: Forwarding all remaining messages to the next procedure in the subclass chain.
        unsafe { DefSubclassProc(hwnd, umsg, wparam, lparam) }
    }

    pub(super) fn install_subclass(hwnd: HWND, shared: Arc<ChromeShared>) -> bool {
        let boxed = Box::new(SubclassState { shared });
        let raw_state = Box::into_raw(boxed);
        let ref_data = raw_state.expose_provenance();
        // SAFETY: Installing our subclass proc on our own live `HWND` with owned `SubclassState`.
        let ok =
            unsafe { SetWindowSubclass(hwnd, Some(chrome_subclass_proc), SUBCLASS_ID, ref_data) }
                .as_bool();
        if !ok {
            // SAFETY: Subclass installation failed, so `chrome_subclass_proc` will never run.
            drop(unsafe { Box::from_raw(raw_state) });
        }
        ok
    }

    pub(super) fn is_hwnd_zoomed(raw: isize) -> bool {
        let hwnd = hwnd_from_raw(raw);
        // SAFETY: Querying maximized state of our live `HWND`.
        unsafe { IsZoomed(hwnd) }.as_bool()
    }
}

#[cfg(windows)]
pub struct Win32Chrome {
    hwnd: Option<isize>,
    shared: Arc<imp::ChromeShared>,
    last_fullscreen: bool,
}

#[cfg(windows)]
impl Default for Win32Chrome {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(windows)]
impl Win32Chrome {
    #[must_use]
    pub fn new() -> Self {
        Self {
            hwnd: None,
            shared: Arc::new(imp::ChromeShared {
                metrics: Mutex::new(Win32ChromeMetrics::default()),
                max_hovered: AtomicBool::new(false),
                max_pressed: AtomicBool::new(false),
            }),
            last_fullscreen: false,
        }
    }

    pub fn attach_or_update(&mut self, metrics: Win32ChromeMetrics) {
        if let Ok(mut guard) = self.shared.metrics.lock() {
            *guard = metrics;
        }

        if let Some(raw) = self.hwnd {
            let hwnd = imp::hwnd_from_raw(raw);
            if !self.last_fullscreen && metrics.fullscreen {
                imp::apply_fullscreen_chrome_styles(hwnd);
            } else if self.last_fullscreen && !metrics.fullscreen {
                imp::apply_window_chrome_styles(hwnd);
            } else if !metrics.fullscreen {
                imp::ensure_window_chrome_styles(hwnd);
            }
            self.last_fullscreen = metrics.fullscreen;
            return;
        }

        if let Some(hwnd) = imp::find_own_main_hwnd()
            && imp::install_subclass(hwnd, Arc::clone(&self.shared))
        {
            self.hwnd = Some(hwnd.0.expose_provenance() as isize);
            if !metrics.fullscreen {
                imp::apply_window_chrome_styles(hwnd);
            }
            self.last_fullscreen = metrics.fullscreen;
        }
    }

    #[must_use]
    pub fn is_max_hovered(&self) -> bool {
        self.shared.max_hovered.load(Ordering::Relaxed)
    }

    pub fn clear_max_hover(&self) {
        self.shared.max_hovered.store(false, Ordering::Relaxed);
        self.shared.max_pressed.store(false, Ordering::Relaxed);
    }

    #[must_use]
    pub fn is_maximized(&self) -> Option<bool> {
        self.hwnd.map(imp::is_hwnd_zoomed)
    }

    #[must_use]
    pub const fn hwnd_raw(&self) -> Option<isize> {
        self.hwnd
    }
}

#[cfg(not(windows))]
#[derive(Debug, Default)]
pub struct Win32Chrome;

#[cfg(not(windows))]
impl Win32Chrome {
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    pub const fn attach_or_update(&mut self, _metrics: Win32ChromeMetrics) {}

    #[must_use]
    pub const fn is_max_hovered(&self) -> bool {
        false
    }

    pub const fn clear_max_hover(&self) {}

    #[must_use]
    pub const fn is_maximized(&self) -> Option<bool> {
        None
    }

    #[must_use]
    pub const fn hwnd_raw(&self) -> Option<isize> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{ChromeHitZone, Win32ChromeMetrics, classify_hit_test};

    fn sample_metrics() -> Win32ChromeMetrics {
        Win32ChromeMetrics {
            top_bar_height: 36.0,
            left_interactive_w: 110.0,
            right_interactive_w: 154.0,
            max_btn_right_offset: 40.0,
            max_btn_width: 40.0,
            fullscreen: false,
            overlay_active: false,
        }
    }

    #[test]
    fn hit_test_classifies_caption_buttons_and_resize_edges() {
        let m = sample_metrics();
        let size = (1000, 700);

        // Resize edges and corners in windowed mode.
        assert_eq!(
            classify_hit_test((2, 2), size, 1.0, false, m),
            ChromeHitZone::TopLeft
        );
        assert_eq!(
            classify_hit_test((998, 698), size, 1.0, false, m),
            ChromeHitZone::BottomRight
        );
        assert_eq!(
            classify_hit_test((500, 2), size, 1.0, false, m),
            ChromeHitZone::Top
        );

        // Free top bar area (including tech info and center title) -> HTCAPTION.
        assert_eq!(
            classify_hit_test((140, 18), size, 1.0, false, m),
            ChromeHitZone::Caption
        );
        assert_eq!(
            classify_hit_test((500, 18), size, 1.0, false, m),
            ChromeHitZone::Caption
        );
        assert_eq!(
            classify_hit_test((820, 18), size, 1.0, false, m),
            ChromeHitZone::Caption
        );

        // Left interactive zone (☰ + QAT) and Pin/Min/Close -> HTCLIENT.
        assert_eq!(
            classify_hit_test((50, 18), size, 1.0, false, m),
            ChromeHitZone::Client
        );
        assert_eq!(
            classify_hit_test((980, 18), size, 1.0, false, m),
            ChromeHitZone::Client
        );

        // Maximize button -> HTMAXBUTTON (Windows 11 Snap Layouts).
        assert_eq!(
            classify_hit_test((940, 18), size, 1.0, false, m),
            ChromeHitZone::MaxButton
        );
    }

    #[test]
    fn maximized_disables_resize_borders_and_overlay_disables_caption_drag() {
        let mut m = sample_metrics();
        let size = (1920, 1040);

        // Top-right corner hits Close (Client) instead of TopRight when maximized.
        assert_eq!(
            classify_hit_test((1918, 1), size, 1.0, true, m),
            ChromeHitZone::Client
        );
        // Maximize button reaches top edge when maximized.
        assert_eq!(
            classify_hit_test((1860, 1), size, 1.0, true, m),
            ChromeHitZone::MaxButton
        );

        m.overlay_active = true;
        assert_eq!(
            classify_hit_test((500, 18), size, 1.0, true, m),
            ChromeHitZone::Client
        );
        assert_eq!(
            classify_hit_test((1860, 18), size, 1.0, true, m),
            ChromeHitZone::Client
        );
    }
}
