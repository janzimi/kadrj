//! Async background `Preloader` with request coalescing, navigation direction tracking
//! (`reversed` / `travels_reversed`), adaptive RAM budget eviction, and panic isolation.

use std::collections::{HashMap, VecDeque};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};

pub const DEFAULT_AHEAD_COUNT: usize = 3;
pub const DEFAULT_BEHIND_COUNT: usize = 1;

pub trait SizedPayload: Send + Sync + 'static {
    fn estimated_bytes(&self) -> usize;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DirectionTracker {
    last_index: Option<usize>,
    pub reversed: bool,
    pub travels_reversed: bool,
}

impl DirectionTracker {
    pub fn record_focus(&mut self, next_index: usize, total_len: usize, loop_folder: bool) {
        if let Some(prev) = self.last_index
            && prev != next_index
            && total_len > 1
        {
            let wrapped_forward = loop_folder && prev + 1 == total_len && next_index == 0;
            let wrapped_backward = loop_folder && prev == 0 && next_index + 1 == total_len;
            let moving_backward = if wrapped_forward {
                false
            } else if wrapped_backward {
                true
            } else {
                next_index < prev
            };
            self.reversed = moving_backward;
            self.travels_reversed = moving_backward;
        }
        self.last_index = Some(next_index);
    }

    pub const fn reset(&mut self) {
        self.last_index = None;
        self.reversed = false;
        self.travels_reversed = false;
    }
}

#[must_use]
pub fn build_priority_window(
    anchor: usize,
    total_len: usize,
    loop_folder: bool,
    reversed: bool,
    ahead: usize,
    behind: usize,
) -> Vec<usize> {
    if total_len == 0 || anchor >= total_len {
        return Vec::new();
    }

    let mut indices = Vec::with_capacity(1 + ahead + behind);
    indices.push(anchor);

    let step_from = |offset: isize| -> Option<usize> {
        let len_i = isize::try_from(total_len).ok()?;
        let raw = isize::try_from(anchor).ok()?.checked_add(offset)?;
        if loop_folder {
            usize::try_from(raw.rem_euclid(len_i)).ok()
        } else if raw < 0 || raw >= len_i {
            None
        } else {
            usize::try_from(raw).ok()
        }
    };

    let primary_sign: isize = if reversed { -1 } else { 1 };
    let secondary_sign: isize = -primary_sign;

    for dist in 1..=ahead {
        if let Ok(step) = isize::try_from(dist)
            && let Some(idx) = step_from(primary_sign * step)
            && !indices.contains(&idx)
        {
            indices.push(idx);
        }
    }

    for dist in 1..=behind {
        if let Ok(step) = isize::try_from(dist)
            && let Some(idx) = step_from(secondary_sign * step)
            && !indices.contains(&idx)
        {
            indices.push(idx);
        }
    }

    indices
}

#[derive(Debug, Clone)]
pub enum PreloadOutcome<T> {
    Ready(Arc<T>),
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct PreloadEvent<T> {
    pub generation: u64,
    pub path: PathBuf,
    pub outcome: PreloadOutcome<T>,
}

struct CachedItem<T> {
    payload: Arc<T>,
    bytes: usize,
    last_touch: u64,
}

struct PendingJob {
    generation: u64,
    path: PathBuf,
}

struct SharedState<T> {
    budget_bytes: usize,
    ahead: usize,
    behind: usize,
    generation: u64,
    touch_seq: u64,
    anchor_path: Option<PathBuf>,
    window_rank: HashMap<PathBuf, usize>,
    cache: HashMap<PathBuf, CachedItem<T>>,
    cached_bytes: usize,
    queue: VecDeque<PendingJob>,
    in_flight: Option<PathBuf>,
    ready_events: VecDeque<PreloadEvent<T>>,
    shutdown: bool,
}

impl<T: SizedPayload> SharedState<T> {
    fn touch(&mut self, path: &Path) {
        self.touch_seq = self.touch_seq.saturating_add(1);
        let seq = self.touch_seq;
        if let Some(entry) = self.cache.get_mut(path) {
            entry.last_touch = seq;
        }
    }

    fn evict_to_budget(&mut self) {
        while self.cached_bytes > self.budget_bytes && self.cache.len() > 1 {
            let victim = self
                .cache
                .iter()
                .filter(|(path, _)| self.anchor_path.as_deref() != Some(path.as_path()))
                .max_by(|(path_a, item_a), (path_b, item_b)| {
                    let rank_a = self.window_rank.get(*path_a).copied().unwrap_or(usize::MAX);
                    let rank_b = self.window_rank.get(*path_b).copied().unwrap_or(usize::MAX);
                    rank_a
                        .cmp(&rank_b)
                        .then_with(|| item_b.last_touch.cmp(&item_a.last_touch))
                })
                .map(|(path, _)| path.clone());

            let Some(victim_path) = victim else {
                break;
            };
            if let Some(removed) = self.cache.remove(&victim_path) {
                self.cached_bytes = self.cached_bytes.saturating_sub(removed.bytes);
            }
        }
    }

    fn insert_cached(&mut self, path: PathBuf, payload: Arc<T>) {
        let bytes = payload.estimated_bytes();
        self.touch_seq = self.touch_seq.saturating_add(1);
        let touch = self.touch_seq;
        if let Some(prev) = self.cache.insert(
            path,
            CachedItem {
                payload,
                bytes,
                last_touch: touch,
            },
        ) {
            self.cached_bytes = self.cached_bytes.saturating_sub(prev.bytes);
        }
        self.cached_bytes = self.cached_bytes.saturating_add(bytes);
        self.evict_to_budget();
    }
}

struct Shared<T> {
    state: Mutex<SharedState<T>>,
    wake: Condvar,
}

impl<T> Shared<T> {
    fn lock_state(&self) -> MutexGuard<'_, SharedState<T>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn worker_loop<T, F>(shared: &Shared<T>, decode: &F)
where
    T: SizedPayload,
    F: Fn(&Path) -> Result<T, String> + Send + Sync + 'static,
{
    loop {
        let job = {
            let mut guard = shared.lock_state();
            loop {
                if guard.shutdown {
                    return;
                }
                if let Some(next_job) = guard.queue.pop_front() {
                    if next_job.generation != guard.generation {
                        continue;
                    }
                    if guard.cache.contains_key(&next_job.path) {
                        continue;
                    }
                    guard.in_flight = Some(next_job.path.clone());
                    break next_job;
                }
                guard = shared
                    .wake
                    .wait(guard)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        };

        let decoded = panic::catch_unwind(AssertUnwindSafe(|| decode(&job.path)));
        let outcome = match decoded {
            Ok(Ok(payload)) => PreloadOutcome::Ready(Arc::new(payload)),
            Ok(Err(message)) => PreloadOutcome::Failed(message),
            Err(_) => PreloadOutcome::Failed("decoder panicked".to_string()),
        };

        let mut guard = shared.lock_state();
        guard.in_flight = None;
        let still_relevant =
            job.generation == guard.generation || guard.window_rank.contains_key(&job.path);

        if still_relevant {
            if let PreloadOutcome::Ready(ref payload) = outcome {
                guard.insert_cached(job.path.clone(), Arc::clone(payload));
            }
            guard.ready_events.push_back(PreloadEvent {
                generation: job.generation,
                path: job.path,
                outcome,
            });
        }
    }
}

pub struct Preloader<T: SizedPayload> {
    shared: Arc<Shared<T>>,
    direction: DirectionTracker,
    worker: Option<JoinHandle<()>>,
}

impl<T: SizedPayload> Preloader<T> {
    #[must_use]
    pub fn spawn<F>(budget_bytes: usize, decode: F) -> Self
    where
        F: Fn(&Path) -> Result<T, String> + Send + Sync + 'static,
    {
        let shared = Arc::new(Shared {
            state: Mutex::new(SharedState {
                budget_bytes: budget_bytes.max(1),
                ahead: DEFAULT_AHEAD_COUNT,
                behind: DEFAULT_BEHIND_COUNT,
                generation: 0,
                touch_seq: 0,
                anchor_path: None,
                window_rank: HashMap::new(),
                cache: HashMap::new(),
                cached_bytes: 0,
                queue: VecDeque::new(),
                in_flight: None,
                ready_events: VecDeque::new(),
                shutdown: false,
            }),
            wake: Condvar::new(),
        });

        let worker_shared = Arc::clone(&shared);
        let worker = thread::Builder::new()
            .name("kadrj-preloader".to_string())
            .spawn(move || worker_loop(&worker_shared, &decode))
            .ok();

        Self {
            shared,
            direction: DirectionTracker::default(),
            worker,
        }
    }

    #[must_use]
    pub const fn direction(&self) -> DirectionTracker {
        self.direction
    }

    #[must_use]
    pub fn budget_bytes(&self) -> usize {
        self.shared.lock_state().budget_bytes
    }

    #[must_use]
    pub fn cached_bytes(&self) -> usize {
        self.shared.lock_state().cached_bytes
    }

    #[must_use]
    pub fn cached_len(&self) -> usize {
        self.shared.lock_state().cache.len()
    }

    #[must_use]
    pub fn get_cached(&self, path: &Path) -> Option<Arc<T>> {
        let mut guard = self.shared.lock_state();
        guard.touch(path);
        guard
            .cache
            .get(path)
            .map(|entry| Arc::clone(&entry.payload))
    }

    pub fn invalidate_path(&self, path: &Path) {
        let mut guard = self.shared.lock_state();
        if let Some(removed) = guard.cache.remove(path) {
            guard.cached_bytes = guard.cached_bytes.saturating_sub(removed.bytes);
        }
    }

    pub fn clear(&mut self) {
        self.direction.reset();
        let mut guard = self.shared.lock_state();
        guard.generation = guard.generation.saturating_add(1);
        guard.anchor_path = None;
        guard.window_rank.clear();
        guard.queue.clear();
        guard.cache.clear();
        guard.cached_bytes = 0;
        guard.ready_events.clear();
    }

    pub fn set_focus(&mut self, anchor_index: usize, paths: &[PathBuf], loop_folder: bool) -> u64 {
        self.direction
            .record_focus(anchor_index, paths.len(), loop_folder);

        let mut guard = self.shared.lock_state();
        guard.generation = guard.generation.saturating_add(1);
        let generation = guard.generation;
        guard.queue.clear();
        guard.window_rank.clear();

        let Some(anchor_path) = paths.get(anchor_index).cloned() else {
            guard.anchor_path = None;
            return generation;
        };

        guard.anchor_path = Some(anchor_path);
        let indices = build_priority_window(
            anchor_index,
            paths.len(),
            loop_folder,
            self.direction.reversed,
            guard.ahead,
            guard.behind,
        );

        for (rank, idx) in indices.into_iter().enumerate() {
            let path = paths[idx].clone();
            guard.window_rank.insert(path.clone(), rank);
            if guard.cache.contains_key(&path) {
                guard.touch(&path);
            } else if guard.in_flight.as_deref() != Some(path.as_path()) {
                guard.queue.push_back(PendingJob { generation, path });
            }
        }

        guard.evict_to_budget();
        self.shared.wake.notify_one();
        generation
    }

    #[must_use]
    pub fn poll_events(&self) -> Vec<PreloadEvent<T>> {
        let mut guard = self.shared.lock_state();
        guard.ready_events.drain(..).collect()
    }
}

impl<T: SizedPayload> Drop for Preloader<T> {
    fn drop(&mut self) {
        {
            let mut guard = self.shared.lock_state();
            guard.shutdown = true;
            guard.queue.clear();
            self.shared.wake.notify_all();
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;
    use std::time::{Duration, Instant};

    use super::{DirectionTracker, PreloadOutcome, Preloader, SizedPayload, build_priority_window};

    #[derive(Debug)]
    struct DummyFrame {
        name: String,
        bytes: usize,
    }

    impl SizedPayload for DummyFrame {
        fn estimated_bytes(&self) -> usize {
            self.bytes
        }
    }

    fn wait_until<F>(timeout: Duration, mut cond: F)
    where
        F: FnMut() -> bool,
    {
        let deadline = Instant::now() + timeout;
        while !cond() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(cond(), "condition was not met before timeout");
    }

    #[test]
    fn priority_window_respects_forward_reversed_and_loop_navigation() {
        assert_eq!(
            build_priority_window(2, 10, false, false, 3, 1),
            vec![2, 3, 4, 5, 1]
        );
        assert_eq!(
            build_priority_window(2, 10, false, true, 3, 1),
            vec![2, 1, 0, 3]
        );
        assert_eq!(
            build_priority_window(0, 5, true, true, 2, 1),
            vec![0, 4, 3, 1]
        );
    }

    #[test]
    fn direction_tracker_detects_forward_backward_and_wrap() {
        let mut tracker = DirectionTracker::default();
        tracker.record_focus(0, 5, true);
        assert!(!tracker.reversed);

        tracker.record_focus(4, 5, true);
        assert!(tracker.reversed);
        assert!(tracker.travels_reversed);

        tracker.record_focus(0, 5, true);
        assert!(!tracker.reversed);
        assert!(!tracker.travels_reversed);
    }

    #[test]
    fn preloader_evicts_outside_budget_while_keeping_anchor_and_isolates_panics() {
        let paths: Vec<PathBuf> = (0..6)
            .map(|idx| PathBuf::from(format!("img_{idx}.jpg")))
            .collect();
        let decode_calls = Arc::new(AtomicUsize::new(0));
        let calls_for_worker = Arc::clone(&decode_calls);

        let mut preloader = Preloader::spawn(250, move |path: &Path| {
            calls_for_worker.fetch_add(1, Ordering::Relaxed);
            let name = path.to_string_lossy().into_owned();
            assert_ne!(name, "img_1.jpg", "simulated broken file panic");
            Ok(DummyFrame { name, bytes: 100 })
        });

        preloader.set_focus(0, &paths, false);
        wait_until(Duration::from_secs(2), || {
            preloader.get_cached(Path::new("img_0.jpg")).is_some()
                && preloader.get_cached(Path::new("img_2.jpg")).is_some()
        });

        assert!(preloader.cached_bytes() <= 250);
        assert!(preloader.get_cached(Path::new("img_0.jpg")).is_some());

        let events = preloader.poll_events();
        assert!(events.iter().any(|ev| {
            ev.path == Path::new("img_1.jpg")
                && matches!(&ev.outcome, PreloadOutcome::Failed(msg) if msg.contains("panicked"))
        }));

        // Moving focus coalesces and keeps the new anchor within the 250-byte budget.
        preloader.set_focus(5, &paths, false);
        wait_until(Duration::from_secs(2), || {
            preloader.get_cached(Path::new("img_5.jpg")).is_some()
        });
        assert!(preloader.cached_bytes() <= 250);
        assert_eq!(
            preloader.get_cached(Path::new("img_5.jpg")).unwrap().name,
            "img_5.jpg"
        );
        assert!(decode_calls.load(Ordering::Relaxed) >= 4);
    }
}
