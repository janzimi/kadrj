//! Lightweight background thumbnail worker for the left sidebar `Files` tab
//! and multi-page TIFF `Pages` tab (non-PDF images via `kadrj-viewer`; PDF
//! thumbnails are handled by the single
//! `kadrj-pdf` worker thread to keep PDFium strictly single-threaded).

use std::collections::{HashSet, VecDeque};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};

use kadrj_resizer::resize_rgba_raw;
use kadrj_viewer::{
    LazyTiffDocument, MediaKind, RgbaFrame, classify_path_with_magic, decode_image_path,
};

pub(crate) const MAX_FILE_THUMB_SIDE: u32 = 160;

#[derive(Debug, Clone)]
pub struct FileThumbReady {
    pub path: PathBuf,
    pub frame: RgbaFrame,
}

#[derive(Debug, Clone)]
pub struct TiffPageThumbReady {
    pub generation: u64,
    pub page_index: usize,
    pub frame: RgbaFrame,
}

struct ThumbQueueState {
    generation: u64,
    in_flight: bool,
    queue: VecDeque<PathBuf>,
    seen: HashSet<PathBuf>,
    ready: VecDeque<FileThumbReady>,
    tiff_generation: u64,
    tiff_in_flight: Option<(u64, usize)>,
    tiff_doc: Option<LazyTiffDocument>,
    tiff_queue: VecDeque<usize>,
    tiff_ready: VecDeque<TiffPageThumbReady>,
    prefer_tiff_next: bool,
    shutdown: bool,
}

impl ThumbQueueState {
    fn new() -> Self {
        Self {
            generation: 0,
            in_flight: false,
            queue: VecDeque::new(),
            seen: HashSet::new(),
            ready: VecDeque::new(),
            tiff_generation: 0,
            tiff_in_flight: None,
            tiff_doc: None,
            tiff_queue: VecDeque::new(),
            tiff_ready: VecDeque::new(),
            prefer_tiff_next: false,
            shutdown: false,
        }
    }

    fn enqueue_paths(&mut self, paths: &[PathBuf]) -> bool {
        let mut added = false;
        for path in paths {
            if self.seen.insert(path.clone()) {
                self.queue.push_back(path.clone());
                added = true;
            }
        }
        added
    }

    fn refresh_path(&mut self, path: &Path) {
        let target = path.to_path_buf();
        self.seen.insert(target.clone());
        self.queue.retain(|queued| queued != &target);
        self.queue.push_front(target);
    }

    fn update_tiff_queue(&mut self, generation: u64, page_order: &[usize]) -> bool {
        if self.tiff_generation != generation {
            self.tiff_ready.clear();
            self.tiff_generation = generation;
        }
        let filtered: Vec<usize> = page_order
            .iter()
            .copied()
            .filter(|&page_index| {
                self.tiff_in_flight != Some((generation, page_index))
                    && !self.tiff_ready.iter().any(|ready| {
                        ready.generation == generation && ready.page_index == page_index
                    })
            })
            .collect();
        if self.tiff_queue.len() == filtered.len() && self.tiff_queue.iter().eq(filtered.iter()) {
            return false;
        }
        self.tiff_queue.clear();
        self.tiff_queue.extend(filtered);
        !self.tiff_queue.is_empty()
    }
}

struct Shared {
    state: Mutex<ThumbQueueState>,
    wake: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, ThumbQueueState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub(crate) fn downscale_rgba(src: &RgbaFrame, max_side: u32) -> RgbaFrame {
    let limit = max_side.max(1);
    let sw = src.width as usize;
    let sh = src.height as usize;
    if (src.width <= limit && src.height <= limit)
        || src.pixels.len() < sw.saturating_mul(sh).saturating_mul(4)
    {
        return src.clone();
    }
    let (dst_w, dst_h) = if src.width >= src.height {
        let h = ((u64::from(src.height) * u64::from(limit)) / u64::from(src.width.max(1))).max(1);
        (limit, h as u32)
    } else {
        let w = ((u64::from(src.width) * u64::from(limit)) / u64::from(src.height.max(1))).max(1);
        (w as u32, limit)
    };

    if let Some(pixels) = resize_rgba_raw(src.width, src.height, &src.pixels, dst_w, dst_h)
        && let Ok(frame) = RgbaFrame::new(dst_w, dst_h, pixels)
    {
        return frame;
    }
    src.clone()
}

fn render_image_thumb(path: &Path) -> Option<RgbaFrame> {
    match classify_path_with_magic(path) {
        Some(MediaKind::Pdf) => return None,
        Some(MediaKind::MultiPageTiff) => {
            let decoded = panic::catch_unwind(AssertUnwindSafe(|| {
                let frame = LazyTiffDocument::decode_first_page(path).ok()?;
                Some(downscale_rgba(&frame, MAX_FILE_THUMB_SIDE))
            }));
            return decoded.ok().flatten();
        }
        _ => {}
    }
    let decoded = panic::catch_unwind(AssertUnwindSafe(|| {
        let media = decode_image_path(path).ok()?;
        Some(downscale_rgba(media.primary_frame(), MAX_FILE_THUMB_SIDE))
    }));
    decoded.ok().flatten()
}

fn render_tiff_page_thumb(doc: &LazyTiffDocument, page_index: usize) -> Option<RgbaFrame> {
    let decoded = panic::catch_unwind(AssertUnwindSafe(|| {
        let frame = doc.decode_page(page_index).ok()?;
        Some(downscale_rgba(&frame, MAX_FILE_THUMB_SIDE))
    }));
    decoded.ok().flatten()
}

enum ThumbJob {
    File {
        generation: u64,
        path: PathBuf,
    },
    TiffPage {
        generation: u64,
        doc: LazyTiffDocument,
        page_index: usize,
    },
}

fn pop_tiff_job(guard: &mut ThumbQueueState) -> Option<ThumbJob> {
    let page_index = guard.tiff_queue.pop_front()?;
    let doc = guard.tiff_doc.clone()?;
    let generation = guard.tiff_generation;
    guard.tiff_in_flight = Some((generation, page_index));
    Some(ThumbJob::TiffPage {
        generation,
        doc,
        page_index,
    })
}

fn pop_file_job(guard: &mut ThumbQueueState) -> Option<ThumbJob> {
    let path = guard.queue.pop_front()?;
    guard.in_flight = true;
    Some(ThumbJob::File {
        generation: guard.generation,
        path,
    })
}

fn wait_for_next_job(shared: &Shared) -> Option<ThumbJob> {
    let mut guard = shared.lock();
    loop {
        if guard.shutdown {
            return None;
        }
        let next_job = if guard.prefer_tiff_next {
            pop_tiff_job(&mut guard).or_else(|| pop_file_job(&mut guard))
        } else {
            pop_file_job(&mut guard).or_else(|| pop_tiff_job(&mut guard))
        };
        if let Some(job) = next_job {
            guard.prefer_tiff_next = !guard.prefer_tiff_next;
            return Some(job);
        }
        guard = shared
            .wake
            .wait(guard)
            .unwrap_or_else(PoisonError::into_inner);
    }
}

fn worker_loop(shared: &Shared) {
    while let Some(job) = wait_for_next_job(shared) {
        match job {
            ThumbJob::File { generation, path } => {
                let rendered = render_image_thumb(&path);
                let mut guard = shared.lock();
                guard.in_flight = false;
                if let Some(frame) = rendered
                    && guard.generation == generation
                {
                    guard.ready.push_back(FileThumbReady { path, frame });
                }
            }
            ThumbJob::TiffPage {
                generation,
                doc,
                page_index,
            } => {
                let rendered = render_tiff_page_thumb(&doc, page_index);
                let mut guard = shared.lock();
                guard.tiff_in_flight = None;
                if let Some(frame) = rendered
                    && guard.tiff_generation == generation
                {
                    guard.tiff_ready.push_back(TiffPageThumbReady {
                        generation,
                        page_index,
                        frame,
                    });
                }
            }
        }
    }
}

pub struct FileThumbWorker {
    shared: Arc<Shared>,
    handle: Option<JoinHandle<()>>,
}

impl FileThumbWorker {
    #[must_use]
    pub fn spawn() -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(ThumbQueueState::new()),
            wake: Condvar::new(),
        });

        let worker_shared = Arc::clone(&shared);
        let handle = thread::Builder::new()
            .name("kadrj-file-thumbs".to_string())
            .spawn(move || worker_loop(&worker_shared))
            .ok();

        Self { shared, handle }
    }

    pub fn reset_for_folder(&self) {
        let mut guard = self.shared.lock();
        guard.generation = guard.generation.saturating_add(1);
        guard.queue.clear();
        guard.seen.clear();
        guard.ready.clear();
    }

    pub fn enqueue(&self, paths: &[PathBuf]) {
        let mut guard = self.shared.lock();
        if guard.enqueue_paths(paths) {
            self.shared.wake.notify_one();
        }
    }

    pub fn refresh(&self, path: &Path) {
        let mut guard = self.shared.lock();
        guard.refresh_path(path);
        self.shared.wake.notify_one();
    }

    pub fn invalidate(&self, path: &Path) {
        let mut guard = self.shared.lock();
        guard.seen.remove(path);
        guard.queue.retain(|queued| queued.as_path() != path);
        guard.ready.retain(|ready| ready.path.as_path() != path);
    }

    pub fn reset_tiff_pages(&self) {
        let mut guard = self.shared.lock();
        guard.tiff_generation = guard.tiff_generation.saturating_add(1);
        guard.tiff_doc = None;
        guard.tiff_queue.clear();
        guard.tiff_ready.clear();
    }

    pub fn clear_tiff_queue(&self) {
        self.shared.lock().tiff_queue.clear();
    }

    pub fn enqueue_tiff_pages(&self, generation: u64, doc: LazyTiffDocument, page_order: &[usize]) {
        let mut guard = self.shared.lock();
        guard.tiff_doc = Some(doc);
        if guard.update_tiff_queue(generation, page_order) {
            self.shared.wake.notify_one();
        }
    }

    #[must_use]
    pub fn has_pending_work(&self) -> bool {
        let guard = self.shared.lock();
        guard.in_flight
            || !guard.queue.is_empty()
            || !guard.ready.is_empty()
            || guard.tiff_in_flight.is_some()
            || !guard.tiff_queue.is_empty()
            || !guard.tiff_ready.is_empty()
    }

    #[must_use]
    pub fn poll_ready(&self) -> Vec<FileThumbReady> {
        self.shared.lock().ready.drain(..).collect()
    }

    #[must_use]
    pub fn poll_tiff_pages(&self) -> Vec<TiffPageThumbReady> {
        self.shared.lock().tiff_ready.drain(..).collect()
    }
}

impl Drop for FileThumbWorker {
    fn drop(&mut self) {
        {
            let mut guard = self.shared.lock();
            guard.shutdown = true;
            guard.queue.clear();
            guard.tiff_queue.clear();
            self.shared.wake.notify_all();
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use kadrj_viewer::RgbaFrame;

    use super::{ThumbQueueState, TiffPageThumbReady};

    #[test]
    fn refresh_requeues_seen_path_at_front_without_duplicates() {
        let mut state = ThumbQueueState::new();
        let first = PathBuf::from("nonexistent_a.png");
        let second = PathBuf::from("nonexistent_b.png");

        assert!(state.enqueue_paths(&[second.clone(), first.clone()]));
        assert!(!state.enqueue_paths(std::slice::from_ref(&first)));
        assert_eq!(state.queue.len(), 2);
        assert_eq!(state.queue.front(), Some(&second));

        state.refresh_path(&first);
        assert_eq!(state.queue.front(), Some(&first));
        assert_eq!(state.queue.len(), 2);
        assert_eq!(state.queue.iter().filter(|p| *p == &first).count(), 1);
    }

    #[test]
    fn tiff_queue_skips_in_flight_and_ready_pages_for_same_generation() {
        let mut state = ThumbQueueState::new();
        state.tiff_generation = 5;
        state.tiff_in_flight = Some((5, 2));
        state.tiff_ready.push_back(TiffPageThumbReady {
            generation: 5,
            page_index: 3,
            frame: RgbaFrame::new(1, 1, vec![0, 0, 0, 255]).unwrap(),
        });

        assert!(state.update_tiff_queue(5, &[1, 2, 3, 4]));
        assert_eq!(
            state.tiff_queue.iter().copied().collect::<Vec<_>>(),
            vec![1, 4]
        );
        assert!(!state.update_tiff_queue(5, &[1, 2, 3, 4]));

        assert!(state.update_tiff_queue(6, &[1, 2, 3, 4]));
        assert!(state.tiff_ready.is_empty());
        assert_eq!(
            state.tiff_queue.iter().copied().collect::<Vec<_>>(),
            vec![1, 2, 3, 4]
        );
    }
}
