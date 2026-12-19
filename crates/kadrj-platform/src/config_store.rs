//! Non-blocking startup config loader (`60 ms` wait budget) and debounced (`500 ms`) config writer
//! with a monotonic revision counter and forced flush on exit.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::config::{ConfigLoadReport, KadrjConfig};
use crate::migrate_legacy::legacy_imageresizerj_config_path;

pub const STARTUP_WAIT: Duration = Duration::from_millis(60);
pub const SAVE_DEBOUNCE: Duration = Duration::from_millis(500);

pub struct StartupConfigLoader {
    rx: mpsc::Receiver<ConfigLoadReport>,
    loaded: Option<ConfigLoadReport>,
}

impl StartupConfigLoader {
    #[must_use]
    pub fn spawn() -> Self {
        Self::spawn_at(
            KadrjConfig::config_path(),
            legacy_imageresizerj_config_path(),
        )
    }

    #[must_use]
    pub fn spawn_at(path: PathBuf, legacy_path: Option<PathBuf>) -> Self {
        Self::spawn_with(move || KadrjConfig::load_or_create_at(&path, legacy_path.as_deref()))
    }

    #[must_use]
    pub fn spawn_with<F>(loader: F) -> Self
    where
        F: FnOnce() -> ConfigLoadReport + Send + 'static,
    {
        let (tx, rx) = mpsc::channel();
        let spawn_res = thread::Builder::new()
            .name("kadrj-config-loader".to_string())
            .spawn(move || {
                let report = loader();
                let _ = tx.send(report);
            });

        if spawn_res.is_err() {
            let (fallback_tx, fallback_rx) = mpsc::channel();
            drop(fallback_tx);
            return Self {
                rx: fallback_rx,
                loaded: None,
            };
        }

        Self { rx, loaded: None }
    }

    pub fn wait_for(&mut self, timeout: Duration) -> Option<&ConfigLoadReport> {
        if self.loaded.is_none()
            && let Ok(report) = self.rx.recv_timeout(timeout)
        {
            self.loaded = Some(report);
        }
        self.loaded.as_ref()
    }

    #[must_use]
    pub fn wait_startup(&mut self) -> KadrjConfig {
        self.wait_for(STARTUP_WAIT)
            .map_or_else(KadrjConfig::default, |report| report.config.clone())
    }

    pub fn try_poll(&mut self) -> Option<&ConfigLoadReport> {
        if self.loaded.is_none()
            && let Ok(report) = self.rx.try_recv()
        {
            self.loaded = Some(report);
        }
        self.loaded.as_ref()
    }

    pub fn wait_blocking(&mut self) -> Option<&ConfigLoadReport> {
        if self.loaded.is_none()
            && let Ok(report) = self.rx.recv()
        {
            self.loaded = Some(report);
        }
        self.loaded.as_ref()
    }
}

struct StoreState {
    path: PathBuf,
    debounce: Duration,
    latest_config: KadrjConfig,
    latest_revision: u64,
    persisted_revision: u64,
    dirty: bool,
    deadline: Option<Instant>,
    flush_requested: bool,
    shutdown: bool,
    worker_exited: bool,
    last_error: Option<String>,
    writes_completed: u64,
}

struct StoreShared {
    state: Mutex<StoreState>,
    wake: Condvar,
    flushed: Condvar,
}

impl StoreShared {
    fn lock_state(&self) -> MutexGuard<'_, StoreState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn next_write_task(shared: &Arc<StoreShared>) -> Option<(PathBuf, KadrjConfig, u64)> {
    let mut guard = shared.lock_state();
    loop {
        if guard.dirty {
            let due_now = guard.flush_requested
                || guard.shutdown
                || guard
                    .deadline
                    .is_none_or(|deadline| Instant::now() >= deadline);
            if due_now {
                return Some((
                    guard.path.clone(),
                    guard.latest_config.clone(),
                    guard.latest_revision,
                ));
            }
            if let Some(deadline) = guard.deadline {
                let remaining = deadline.saturating_duration_since(Instant::now());
                let (next_guard, _) = shared
                    .wake
                    .wait_timeout(guard, remaining)
                    .unwrap_or_else(PoisonError::into_inner);
                guard = next_guard;
                continue;
            }
        }

        if guard.shutdown {
            guard.worker_exited = true;
            shared.flushed.notify_all();
            return None;
        }

        guard = shared
            .wake
            .wait(guard)
            .unwrap_or_else(PoisonError::into_inner);
    }
}

fn worker_loop(shared: &Arc<StoreShared>) {
    while let Some((path, snapshot, revision)) = next_write_task(shared) {
        let save_result = snapshot.save_to(&path);

        let mut guard = shared.lock_state();
        match save_result {
            Ok(()) => {
                guard.last_error = None;
                guard.writes_completed = guard.writes_completed.saturating_add(1);
            }
            Err(err) => {
                guard.last_error = Some(err.to_string());
            }
        }
        guard.persisted_revision = guard.persisted_revision.max(revision);
        if guard.latest_revision == revision {
            guard.dirty = false;
            guard.deadline = None;
            guard.flush_requested = false;
        }
        shared.flushed.notify_all();
    }
}

pub struct ConfigStore {
    shared: Arc<StoreShared>,
    worker: Option<JoinHandle<()>>,
}

impl ConfigStore {
    #[must_use]
    pub fn open(initial_config: KadrjConfig) -> Self {
        Self::with_debounce(KadrjConfig::config_path(), initial_config, SAVE_DEBOUNCE)
    }

    #[must_use]
    pub fn open_at(path: PathBuf, initial_config: KadrjConfig) -> Self {
        Self::with_debounce(path, initial_config, SAVE_DEBOUNCE)
    }

    #[must_use]
    pub fn with_debounce(path: PathBuf, initial_config: KadrjConfig, debounce: Duration) -> Self {
        let shared = Arc::new(StoreShared {
            state: Mutex::new(StoreState {
                path,
                debounce,
                latest_config: initial_config.normalized(),
                latest_revision: 0,
                persisted_revision: 0,
                dirty: false,
                deadline: None,
                flush_requested: false,
                shutdown: false,
                worker_exited: false,
                last_error: None,
                writes_completed: 0,
            }),
            wake: Condvar::new(),
            flushed: Condvar::new(),
        });

        let worker_shared = Arc::clone(&shared);
        let worker = thread::Builder::new()
            .name("kadrj-config-saver".to_string())
            .spawn(move || worker_loop(&worker_shared))
            .ok();

        if worker.is_none() {
            shared.lock_state().worker_exited = true;
        }

        Self { shared, worker }
    }

    #[must_use]
    pub fn path(&self) -> PathBuf {
        self.shared.lock_state().path.clone()
    }

    #[must_use]
    pub fn config(&self) -> KadrjConfig {
        self.shared.lock_state().latest_config.clone()
    }

    #[must_use]
    pub fn latest_revision(&self) -> u64 {
        self.shared.lock_state().latest_revision
    }

    #[must_use]
    pub fn persisted_revision(&self) -> u64 {
        self.shared.lock_state().persisted_revision
    }

    #[must_use]
    pub fn writes_completed(&self) -> u64 {
        self.shared.lock_state().writes_completed
    }

    #[must_use]
    pub fn schedule_save(&self, next_config: KadrjConfig) -> u64 {
        let normalized = next_config.normalized();
        let mut guard = self.shared.lock_state();
        guard.latest_config = normalized;
        guard.latest_revision = guard.latest_revision.saturating_add(1);
        guard.dirty = true;
        guard.deadline = Some(Instant::now() + guard.debounce);
        let revision = guard.latest_revision;
        self.shared.wake.notify_one();
        revision
    }

    pub fn update<F>(&self, mutate: F) -> u64
    where
        F: FnOnce(&mut KadrjConfig),
    {
        let mut guard = self.shared.lock_state();
        mutate(&mut guard.latest_config);
        guard.latest_config = guard.latest_config.clone().normalized();
        guard.latest_revision = guard.latest_revision.saturating_add(1);
        guard.dirty = true;
        guard.deadline = Some(Instant::now() + guard.debounce);
        let revision = guard.latest_revision;
        self.shared.wake.notify_one();
        revision
    }

    pub fn flush(&self) -> io::Result<()> {
        let mut guard = self.shared.lock_state();
        let target_revision = guard.latest_revision;

        if guard.worker_exited {
            if !guard.dirty {
                return Ok(());
            }
            let path = guard.path.clone();
            let snapshot = guard.latest_config.clone();
            drop(guard);
            let res = snapshot.save_to(&path);
            let mut after = self.shared.lock_state();
            if res.is_ok() {
                after.persisted_revision = after.persisted_revision.max(target_revision);
                after.writes_completed = after.writes_completed.saturating_add(1);
                after.dirty = false;
                after.deadline = None;
                after.last_error = None;
            }
            return res;
        }

        if guard.dirty || guard.persisted_revision < target_revision {
            guard.flush_requested = true;
            self.shared.wake.notify_one();
            while guard.persisted_revision < target_revision && !guard.worker_exited {
                guard = self
                    .shared
                    .flushed
                    .wait(guard)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        }

        match &guard.last_error {
            Some(msg) => Err(io::Error::other(msg.clone())),
            None => Ok(()),
        }
    }

    #[must_use]
    pub fn load_from_disk(path: &Path) -> ConfigLoadReport {
        KadrjConfig::load_or_create_at(path, None)
    }
}

impl Drop for ConfigStore {
    fn drop(&mut self) {
        {
            let mut guard = self.shared.lock_state();
            guard.shutdown = true;
            guard.flush_requested = true;
            self.shared.wake.notify_all();
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        } else {
            let _ = self.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;
    use std::time::{Duration, Instant};

    use crate::config::{ConfigLoadReport, ConfigLoadSource, KadrjConfig};
    use crate::system_prefs::ThemePreference;

    use super::{ConfigStore, StartupConfigLoader};

    static STORE_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = STORE_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kadrj_store_test_{label}_{}_{seq}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn startup_loader_returns_loaded_config_within_wait_budget() {
        let dir = TempDir::new("startup_fast");
        let cfg_path = dir.path().join("config.json");
        let saved = KadrjConfig {
            theme: ThemePreference::Dark,
            ui_scale_percent: 120,
            ..KadrjConfig::default()
        };
        saved.save_to(&cfg_path).unwrap();

        let mut loader = StartupConfigLoader::spawn_at(cfg_path, None);
        let config = loader.wait_startup();
        assert_eq!(config.theme, ThemePreference::Dark);
        assert_eq!(config.ui_scale_percent, 120);
    }

    #[test]
    fn startup_loader_falls_back_on_timeout_and_resolves_background_load_later() {
        let expected = KadrjConfig {
            theme: ThemePreference::Light,
            ui_scale_percent: 135,
            ..KadrjConfig::default()
        };
        let expected_for_thread = expected.clone();

        let mut loader = StartupConfigLoader::spawn_with(move || {
            thread::sleep(Duration::from_millis(80));
            ConfigLoadReport {
                config: expected_for_thread,
                source: ConfigLoadSource::Existing,
            }
        });

        assert!(loader.wait_for(Duration::from_millis(10)).is_none());

        let report = loader
            .wait_blocking()
            .expect("background loader should finish");
        assert_eq!(report.config, expected);
        assert_eq!(loader.try_poll().unwrap().config, expected);
    }

    #[test]
    fn debounce_coalesces_rapid_updates_into_latest_revision() {
        let dir = TempDir::new("debounce_coalesce");
        let cfg_path = dir.path().join("config.json");
        let store = ConfigStore::with_debounce(
            cfg_path.clone(),
            KadrjConfig::default(),
            Duration::from_millis(80),
        );

        for scale in [90u16, 95, 100, 105, 110, 115, 120, 125, 130, 140] {
            store.update(|cfg| cfg.ui_scale_percent = scale);
        }
        assert_eq!(store.latest_revision(), 10);

        let deadline = Instant::now() + Duration::from_secs(2);
        while store.persisted_revision() < 10 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(15));
        }

        assert_eq!(store.persisted_revision(), 10);
        assert_eq!(store.writes_completed(), 1);

        let disk = ConfigStore::load_from_disk(&cfg_path).config;
        assert_eq!(disk.ui_scale_percent, 140);
    }

    #[test]
    fn flush_writes_immediately_before_long_debounce_expires() {
        let dir = TempDir::new("flush_now");
        let cfg_path = dir.path().join("config.json");
        let store = ConfigStore::with_debounce(
            cfg_path.clone(),
            KadrjConfig::default(),
            Duration::from_secs(10),
        );

        let started = Instant::now();
        let rev = store.schedule_save(KadrjConfig {
            theme: ThemePreference::Dark,
            background_tint: 35,
            ..KadrjConfig::default()
        });
        assert_eq!(rev, 1);

        store.flush().unwrap();
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(store.persisted_revision(), 1);

        let disk = ConfigStore::load_from_disk(&cfg_path).config;
        assert_eq!(disk.theme, ThemePreference::Dark);
        assert_eq!(disk.background_tint, 35);
    }

    #[test]
    fn drop_flushes_pending_changes_on_exit() {
        let dir = TempDir::new("drop_flush");
        let cfg_path = dir.path().join("config.json");
        {
            let store = ConfigStore::with_debounce(
                cfg_path.clone(),
                KadrjConfig::default(),
                Duration::from_secs(10),
            );
            store.update(|cfg| {
                cfg.hint_dismissed = true;
                cfg.ui_scale_percent = 125;
            });
        }

        let disk = ConfigStore::load_from_disk(&cfg_path).config;
        assert!(disk.hint_dismissed);
        assert_eq!(disk.ui_scale_percent, 125);
    }
}
