//! Taskbar icon progress integration (`ITaskbarList3` on Windows, `Unity.LauncherEntry` on KDE Plasma 6).

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TaskbarState {
    #[default]
    Hidden,
    Normal {
        current: u64,
        total: u64,
    },
    Indeterminate,
    Paused {
        current: u64,
        total: u64,
    },
    Error {
        current: u64,
        total: u64,
    },
}

#[must_use]
pub const fn normalize_progress(current: u64, total: u64) -> Option<(u64, u64)> {
    if total == 0 {
        return None;
    }
    let clamped = if current > total { total } else { current };
    Some((clamped, total))
}

#[must_use]
pub fn progress_fraction(current: u64, total: u64) -> Option<f64> {
    let (clamped, safe_total) = normalize_progress(current, total)?;
    Some((clamped as f64 / safe_total as f64).clamp(0.0, 1.0))
}

#[must_use]
pub fn folder_position_state(index_zero_based: usize, total_items: usize) -> TaskbarState {
    if total_items <= 1 {
        return TaskbarState::Hidden;
    }
    let current = (index_zero_based.saturating_add(1)).min(total_items) as u64;
    TaskbarState::Normal {
        current,
        total: total_items as u64,
    }
}

#[cfg(windows)]
fn apply_win32_taskbar_state(hwnd_raw: isize, state: TaskbarState) {
    use std::ffi::c_void;

    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::Win32::UI::Shell::{
        ITaskbarList3, TBPF_ERROR, TBPF_INDETERMINATE, TBPF_NOPROGRESS, TBPF_NORMAL, TBPF_PAUSED,
        TaskbarList,
    };

    use crate::win_com::ComGuard;

    if hwnd_raw == 0 {
        return;
    }

    let Some(_com) = ComGuard::init_sta() else {
        return;
    };

    // SAFETY: COM is initialized on this thread; `TaskbarList` is a standard Windows shell CLSID.
    let Ok(taskbar) =
        (unsafe { CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER) })
    else {
        return;
    };

    // SAFETY: `taskbar` is a freshly created valid `ITaskbarList3` COM object.
    if unsafe { taskbar.HrInit() }.is_err() {
        return;
    }

    let hwnd = HWND(std::ptr::without_provenance_mut::<c_void>(
        hwnd_raw as usize,
    ));

    match state {
        TaskbarState::Hidden => {
            // SAFETY: `taskbar` is initialized and `hwnd` is a non-null window handle provided by the caller.
            let _ = unsafe { taskbar.SetProgressState(hwnd, TBPF_NOPROGRESS) };
        }
        TaskbarState::Indeterminate => {
            // SAFETY: `taskbar` is initialized and `hwnd` is a non-null window handle provided by the caller.
            let _ = unsafe { taskbar.SetProgressState(hwnd, TBPF_INDETERMINATE) };
        }
        TaskbarState::Normal { current, total } => {
            if let Some((clamped, safe_total)) = normalize_progress(current, total) {
                // SAFETY: `taskbar` is initialized and `hwnd` is a non-null window handle provided by the caller.
                let _ = unsafe { taskbar.SetProgressState(hwnd, TBPF_NORMAL) };
                // SAFETY: `taskbar` is initialized and `hwnd` is a non-null window handle provided by the caller.
                let _ = unsafe { taskbar.SetProgressValue(hwnd, clamped, safe_total) };
            } else {
                // SAFETY: `taskbar` is initialized and `hwnd` is a non-null window handle provided by the caller.
                let _ = unsafe { taskbar.SetProgressState(hwnd, TBPF_NOPROGRESS) };
            }
        }
        TaskbarState::Paused { current, total } => {
            if let Some((clamped, safe_total)) = normalize_progress(current, total) {
                // SAFETY: `taskbar` is initialized and `hwnd` is a non-null window handle provided by the caller.
                let _ = unsafe { taskbar.SetProgressState(hwnd, TBPF_PAUSED) };
                // SAFETY: `taskbar` is initialized and `hwnd` is a non-null window handle provided by the caller.
                let _ = unsafe { taskbar.SetProgressValue(hwnd, clamped, safe_total) };
            } else {
                // SAFETY: `taskbar` is initialized and `hwnd` is a non-null window handle provided by the caller.
                let _ = unsafe { taskbar.SetProgressState(hwnd, TBPF_NOPROGRESS) };
            }
        }
        TaskbarState::Error { current, total } => {
            if let Some((clamped, safe_total)) = normalize_progress(current, total) {
                // SAFETY: `taskbar` is initialized and `hwnd` is a non-null window handle provided by the caller.
                let _ = unsafe { taskbar.SetProgressState(hwnd, TBPF_ERROR) };
                // SAFETY: `taskbar` is initialized and `hwnd` is a non-null window handle provided by the caller.
                let _ = unsafe { taskbar.SetProgressValue(hwnd, clamped, safe_total) };
            } else {
                // SAFETY: `taskbar` is initialized and `hwnd` is a non-null window handle provided by the caller.
                let _ = unsafe { taskbar.SetProgressState(hwnd, TBPF_NOPROGRESS) };
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod linux_dbus {
    use std::collections::HashMap;
    use std::sync::{Arc, Condvar, Mutex, PoisonError};
    use std::thread::{self, JoinHandle};

    use zbus::blocking::Connection;
    use zbus::zvariant::Value;

    use super::{TaskbarState, progress_fraction};

    const LAUNCHER_OBJECT_PATH: &str = "/com/canonical/unity/launcherentry/kadrj";
    const LAUNCHER_INTERFACE: &str = "com.canonical.Unity.LauncherEntry";
    const DESKTOP_URI: &str = "application://kadrj.desktop";

    struct WorkerState {
        pending: Option<TaskbarState>,
        shutdown: bool,
    }

    pub(super) struct DbusLauncherWorker {
        shared: Arc<(Mutex<WorkerState>, Condvar)>,
        handle: Option<JoinHandle<()>>,
    }

    impl DbusLauncherWorker {
        pub(super) fn spawn() -> Self {
            let shared = Arc::new((
                Mutex::new(WorkerState {
                    pending: None,
                    shutdown: false,
                }),
                Condvar::new(),
            ));
            let worker_shared = Arc::clone(&shared);
            let handle = thread::Builder::new()
                .name("kadrj-taskbar-dbus".to_string())
                .spawn(move || worker_loop(&worker_shared))
                .ok();
            Self { shared, handle }
        }

        pub(super) fn submit(&self, state: TaskbarState) {
            let (lock, cvar) = &*self.shared;
            let mut guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
            guard.pending = Some(state);
            cvar.notify_one();
        }
    }

    impl Drop for DbusLauncherWorker {
        fn drop(&mut self) {
            {
                let (lock, cvar) = &*self.shared;
                let mut guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
                guard.shutdown = true;
                cvar.notify_all();
            }
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn worker_loop(shared: &(Mutex<WorkerState>, Condvar)) {
        let mut connection: Option<Connection> = None;
        loop {
            let next_state = {
                let (lock, cvar) = shared;
                let mut guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
                while guard.pending.is_none() && !guard.shutdown {
                    guard = cvar.wait(guard).unwrap_or_else(PoisonError::into_inner);
                }
                if let Some(state) = guard.pending.take() {
                    Some(state)
                } else if guard.shutdown {
                    None
                } else {
                    continue;
                }
            };

            let Some(state) = next_state else {
                break;
            };

            if connection.is_none() {
                connection = Connection::session().ok();
            }
            if let Some(conn) = &connection
                && emit_launcher_update(conn, state).is_err()
            {
                connection = None;
            }
        }
    }

    fn emit_launcher_update(conn: &Connection, state: TaskbarState) -> zbus::Result<()> {
        let mut props: HashMap<&str, Value<'_>> = HashMap::with_capacity(2);
        match state {
            TaskbarState::Hidden | TaskbarState::Indeterminate => {
                props.insert("progress-visible", Value::from(false));
                props.insert("progress", Value::from(0.0_f64));
            }
            TaskbarState::Normal { current, total }
            | TaskbarState::Paused { current, total }
            | TaskbarState::Error { current, total } => {
                if let Some(fraction) = progress_fraction(current, total) {
                    props.insert("progress-visible", Value::from(true));
                    props.insert("progress", Value::from(fraction));
                } else {
                    props.insert("progress-visible", Value::from(false));
                    props.insert("progress", Value::from(0.0_f64));
                }
            }
        }

        conn.emit_signal(
            None::<&str>,
            LAUNCHER_OBJECT_PATH,
            LAUNCHER_INTERFACE,
            "Update",
            &(DESKTOP_URI, props),
        )
    }
}

pub struct TaskbarProgress {
    enabled: bool,
    last_state: TaskbarState,
    #[cfg(target_os = "linux")]
    worker: Option<linux_dbus::DbusLauncherWorker>,
}

impl Default for TaskbarProgress {
    fn default() -> Self {
        Self::new(true)
    }
}

impl TaskbarProgress {
    #[must_use]
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            last_state: TaskbarState::Hidden,
            #[cfg(target_os = "linux")]
            worker: None,
        }
    }

    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        self.enabled
    }

    #[must_use]
    pub const fn last_state(&self) -> TaskbarState {
        self.last_state
    }

    pub fn set_enabled(&mut self, enabled: bool, hwnd: Option<isize>) {
        self.enabled = enabled;
        if !enabled {
            self.clear(hwnd);
        }
    }

    pub fn set_state(&mut self, hwnd: Option<isize>, state: TaskbarState) {
        let effective = if self.enabled {
            state
        } else {
            TaskbarState::Hidden
        };
        if self.last_state == effective {
            return;
        }
        self.last_state = effective;
        self.dispatch(hwnd, effective);
    }

    pub fn clear(&mut self, hwnd: Option<isize>) {
        if self.last_state == TaskbarState::Hidden {
            return;
        }
        self.last_state = TaskbarState::Hidden;
        self.dispatch(hwnd, TaskbarState::Hidden);
    }

    #[cfg(windows)]
    #[expect(
        clippy::unused_self,
        reason = "Linux backend lazily initializes its background D-Bus worker in self"
    )]
    fn dispatch(&mut self, hwnd: Option<isize>, state: TaskbarState) {
        if let Some(raw) = hwnd {
            apply_win32_taskbar_state(raw, state);
        }
    }

    #[cfg(target_os = "linux")]
    fn dispatch(&mut self, _hwnd: Option<isize>, state: TaskbarState) {
        let worker = self
            .worker
            .get_or_insert_with(linux_dbus::DbusLauncherWorker::spawn);
        worker.submit(state);
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    #[expect(
        clippy::unused_self,
        reason = "Linux backend lazily initializes its background D-Bus worker in self"
    )]
    fn dispatch(&mut self, _hwnd: Option<isize>, _state: TaskbarState) {}
}

#[cfg(test)]
mod tests {
    use super::{
        TaskbarProgress, TaskbarState, folder_position_state, normalize_progress, progress_fraction,
    };

    #[test]
    fn normalize_progress_guards_against_zero_total_and_overflow() {
        assert_eq!(normalize_progress(3, 0), None);
        assert_eq!(normalize_progress(0, 10), Some((0, 10)));
        assert_eq!(normalize_progress(5, 10), Some((5, 10)));
        assert_eq!(normalize_progress(15, 10), Some((10, 10)));

        assert_eq!(progress_fraction(5, 0), None);
        assert!((progress_fraction(1, 4).unwrap() - 0.25).abs() < 1e-9);
        assert!((progress_fraction(99, 4).unwrap() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn folder_position_hides_progress_for_single_item_folders() {
        assert_eq!(folder_position_state(0, 0), TaskbarState::Hidden);
        assert_eq!(folder_position_state(0, 1), TaskbarState::Hidden);
        assert_eq!(
            folder_position_state(0, 5),
            TaskbarState::Normal {
                current: 1,
                total: 5,
            }
        );
        assert_eq!(
            folder_position_state(9, 5),
            TaskbarState::Normal {
                current: 5,
                total: 5,
            }
        );
    }

    #[test]
    fn disabled_controller_keeps_state_hidden() {
        let mut progress = TaskbarProgress::new(false);
        assert!(!progress.is_enabled());
        progress.set_state(
            None,
            TaskbarState::Normal {
                current: 2,
                total: 10,
            },
        );
        assert_eq!(progress.last_state(), TaskbarState::Hidden);
    }
}
