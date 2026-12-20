//! Lightweight background thumbnail worker for the left sidebar `Files` tab
//! (non-PDF images via `kadrj-viewer`; PDF thumbnails are handled by the single
//! `kadrj-pdf` worker thread to keep PDFium strictly single-threaded).

use std::collections::{HashSet, VecDeque};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};

use kadrj_viewer::{MediaKind, RgbaFrame, classify_path, decode_image_path};

const MAX_FILE_THUMB_SIDE: u32 = 160;

#[derive(Debug, Clone)]
pub struct FileThumbReady {
    pub path: PathBuf,
    pub frame: RgbaFrame,
}

struct ThumbQueueState {
    generation: u64,
    in_flight: bool,
    queue: VecDeque<PathBuf>,
    seen: HashSet<PathBuf>,
    ready: VecDeque<FileThumbReady>,
    shutdown: bool,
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

fn downscale_rgba(src: &RgbaFrame, max_side: u32) -> RgbaFrame {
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

    let dw = dst_w as usize;
    let dh = dst_h as usize;
    let mut out = vec![0u8; dw * dh * 4];

    for dy in 0..dh {
        let sy = (dy * sh) / dh;
        let src_row = sy * sw;
        let dst_row = dy * dw;
        for dx in 0..dw {
            let sx = (dx * sw) / dw;
            let s_idx = (src_row + sx) * 4;
            let d_idx = (dst_row + dx) * 4;
            out[d_idx..d_idx + 4].copy_from_slice(&src.pixels[s_idx..s_idx + 4]);
        }
    }

    RgbaFrame {
        width: dst_w,
        height: dst_h,
        pixels: out,
    }
}

fn render_image_thumb(path: &Path) -> Option<RgbaFrame> {
    if classify_path(path) == Some(MediaKind::Pdf) {
        return None;
    }
    let decoded = panic::catch_unwind(AssertUnwindSafe(|| {
        let media = decode_image_path(path).ok()?;
        Some(downscale_rgba(media.primary_frame(), MAX_FILE_THUMB_SIDE))
    }));
    decoded.ok().flatten()
}

fn worker_loop(shared: &Shared) {
    loop {
        let (job_gen, path) = {
            let mut guard = shared.lock();
            loop {
                if guard.shutdown {
                    return;
                }
                if let Some(next_path) = guard.queue.pop_front() {
                    guard.in_flight = true;
                    break (guard.generation, next_path);
                }
                guard = shared
                    .wake
                    .wait(guard)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        };

        let rendered = render_image_thumb(&path);
        let mut guard = shared.lock();
        guard.in_flight = false;
        if let Some(frame) = rendered
            && guard.generation == job_gen
        {
            guard.ready.push_back(FileThumbReady { path, frame });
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
            state: Mutex::new(ThumbQueueState {
                generation: 0,
                in_flight: false,
                queue: VecDeque::new(),
                seen: HashSet::new(),
                ready: VecDeque::new(),
                shutdown: false,
            }),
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
        let mut added = false;
        for path in paths {
            if guard.seen.insert(path.clone()) {
                guard.queue.push_back(path.clone());
                added = true;
            }
        }
        if added {
            self.shared.wake.notify_one();
        }
    }

    #[must_use]
    pub fn has_pending_work(&self) -> bool {
        let guard = self.shared.lock();
        guard.in_flight || !guard.queue.is_empty() || !guard.ready.is_empty()
    }

    #[must_use]
    pub fn poll_ready(&self) -> Vec<FileThumbReady> {
        self.shared.lock().ready.drain(..).collect()
    }
}

impl Drop for FileThumbWorker {
    fn drop(&mut self) {
        {
            let mut guard = self.shared.lock();
            guard.shutdown = true;
            guard.queue.clear();
            self.shared.wake.notify_all();
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}