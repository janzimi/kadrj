//! Lazy multi-page `TIFF` decoder (`O(1)` IFD indexing) and background `TiffPageCache` with
//! direction-aware lookahead and adaptive RAM eviction.

use std::collections::{HashMap, VecDeque};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};

use kadrj_resizer::resize_rgba_raw;
use kadrj_resizer::tiff_io::{
    self, TiffDocumentIndex, TiffRgbaPage, decode_tiff_first_page, decode_tiff_page_indexed,
    index_tiff_document, open_tiff_indexed_with_first_page,
};

use crate::preloader::{DirectionTracker, build_priority_window};

use super::{DecodeError, DecodedMedia, RgbaFrame};

pub use kadrj_resizer::TiffPageInfo;

pub const TIFF_PAGE_AHEAD: usize = 1;
pub const TIFF_PAGE_BEHIND: usize = 1;
const TIFF_THUMB_MAX_SIDE: u32 = 160;

pub fn index_tiff_pages(path: &Path) -> Result<Vec<TiffPageInfo>, DecodeError> {
    tiff_io::index_tiff_pages(path).map_err(DecodeError::new)
}

fn into_rgba_frame(page: TiffRgbaPage) -> Result<RgbaFrame, DecodeError> {
    RgbaFrame::new(page.width, page.height, page.pixels)
}

fn make_tiff_thumb(frame: &RgbaFrame) -> RgbaFrame {
    let limit = TIFF_THUMB_MAX_SIDE;
    if frame.width <= limit && frame.height <= limit {
        return frame.clone();
    }
    let (dst_w, dst_h) = if frame.width >= frame.height {
        let h =
            ((u64::from(frame.height) * u64::from(limit)) / u64::from(frame.width.max(1))).max(1);
        (limit, h as u32)
    } else {
        let w =
            ((u64::from(frame.width) * u64::from(limit)) / u64::from(frame.height.max(1))).max(1);
        (w as u32, limit)
    };
    if let Some(pixels) = resize_rgba_raw(frame.width, frame.height, frame.as_bytes(), dst_w, dst_h)
        && let Ok(thumb) = RgbaFrame::new(dst_w, dst_h, pixels)
    {
        return thumb;
    }
    frame.clone()
}

#[derive(Debug, Clone)]
pub struct LazyTiffDocument {
    path: PathBuf,
    index: Arc<TiffDocumentIndex>,
    first_page: RgbaFrame,
    first_thumb: RgbaFrame,
}

impl LazyTiffDocument {
    pub fn decode_first_page(path: &Path) -> Result<RgbaFrame, DecodeError> {
        let page = decode_tiff_first_page(path).map_err(DecodeError::new)?;
        into_rgba_frame(page)
    }

    pub fn open(path: &Path) -> Result<Self, DecodeError> {
        let (index, first_raw) =
            open_tiff_indexed_with_first_page(path).map_err(DecodeError::new)?;
        let first_page = into_rgba_frame(first_raw)?;
        let first_thumb = make_tiff_thumb(&first_page);
        Ok(Self {
            path: path.to_path_buf(),
            index: Arc::new(index),
            first_page,
            first_thumb,
        })
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[must_use]
    pub fn pages(&self) -> &[TiffPageInfo] {
        self.index.pages()
    }

    #[must_use]
    pub fn page_count(&self) -> usize {
        self.index.page_count()
    }

    #[must_use]
    pub fn page_dimensions(&self, page_index: usize) -> Option<(u32, u32)> {
        self.index
            .page_info(page_index)
            .map(|info| (info.width, info.height))
    }

    #[must_use]
    pub const fn first_page(&self) -> &RgbaFrame {
        &self.first_page
    }

    #[must_use]
    pub const fn first_thumb(&self) -> &RgbaFrame {
        &self.first_thumb
    }

    #[must_use]
    pub fn estimated_bytes(&self) -> usize {
        self.first_page.estimated_bytes()
    }

    #[must_use]
    pub fn make_page_thumb(frame: &RgbaFrame) -> RgbaFrame {
        make_tiff_thumb(frame)
    }

    pub fn reindex_after_page_edit(
        &self,
        edited_page: usize,
        updated_frame: Option<RgbaFrame>,
    ) -> Result<Self, DecodeError> {
        let index = index_tiff_document(&self.path).map_err(DecodeError::new)?;
        let (first_page, first_thumb) = if edited_page == 0 {
            let frame = if let Some(ready) = updated_frame {
                ready
            } else {
                let raw =
                    decode_tiff_page_indexed(&self.path, &index, 0).map_err(DecodeError::new)?;
                into_rgba_frame(raw)?
            };
            let thumb = make_tiff_thumb(&frame);
            (frame, thumb)
        } else {
            (self.first_page.clone(), self.first_thumb.clone())
        };
        Ok(Self {
            path: self.path.clone(),
            index: Arc::new(index),
            first_page,
            first_thumb,
        })
    }

    pub fn reindex_after_page_delete(
        &self,
        deleted_page: usize,
        replacement_first: Option<RgbaFrame>,
    ) -> Result<Self, DecodeError> {
        let index = index_tiff_document(&self.path).map_err(DecodeError::new)?;
        let (first_page, first_thumb) = if deleted_page == 0 {
            let frame = if let Some(ready) = replacement_first {
                ready
            } else {
                let raw =
                    decode_tiff_page_indexed(&self.path, &index, 0).map_err(DecodeError::new)?;
                into_rgba_frame(raw)?
            };
            let thumb = make_tiff_thumb(&frame);
            (frame, thumb)
        } else {
            (self.first_page.clone(), self.first_thumb.clone())
        };
        Ok(Self {
            path: self.path.clone(),
            index: Arc::new(index),
            first_page,
            first_thumb,
        })
    }

    pub fn decode_page(&self, page_index: usize) -> Result<RgbaFrame, DecodeError> {
        let total = self.index.page_count();
        if page_index >= total {
            return Err(DecodeError::new(format!(
                "TIFF page index {page_index} out of bounds ({total})"
            )));
        }
        if page_index == 0 {
            return Ok(self.first_page.clone());
        }
        let page = decode_tiff_page_indexed(&self.path, &self.index, page_index)
            .map_err(DecodeError::new)?;
        into_rgba_frame(page)
    }
}

pub fn probe_tiff_dimensions(path: &Path) -> Result<(u32, u32), DecodeError> {
    tiff_io::probe_tiff_dimensions(path).map_err(DecodeError::new)
}

pub fn decode_tiff_path(path: &Path) -> Result<DecodedMedia, DecodeError> {
    let doc = LazyTiffDocument::open(path)?;
    if doc.page_count() <= 1 {
        return Ok(DecodedMedia::Static(doc.first_page));
    }
    Ok(DecodedMedia::MultiPageTiff(doc))
}

#[derive(Debug, Clone)]
pub enum TiffPageOutcome {
    Ready { frame: RgbaFrame, thumb: RgbaFrame },
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct TiffPageEvent {
    pub generation: u64,
    pub page_index: usize,
    pub outcome: TiffPageOutcome,
}

struct CachedTiffPage {
    frame: RgbaFrame,
    bytes: usize,
    last_touch: u64,
}

struct PendingPageJob {
    doc_seq: u64,
    generation: u64,
    doc: LazyTiffDocument,
    page_index: usize,
}

struct TiffCacheState {
    budget_bytes: usize,
    doc_seq: u64,
    generation: u64,
    doc: Option<LazyTiffDocument>,
    touch_seq: u64,
    anchor_page: Option<usize>,
    window_rank: HashMap<usize, usize>,
    cache: HashMap<usize, CachedTiffPage>,
    cached_bytes: usize,
    queue: VecDeque<PendingPageJob>,
    in_flight: Option<(u64, usize)>,
    ready_events: VecDeque<TiffPageEvent>,
    shutdown: bool,
}

impl TiffCacheState {
    fn new(budget_bytes: usize) -> Self {
        Self {
            budget_bytes: budget_bytes.max(1),
            doc_seq: 0,
            generation: 0,
            doc: None,
            touch_seq: 0,
            anchor_page: None,
            window_rank: HashMap::new(),
            cache: HashMap::new(),
            cached_bytes: 0,
            queue: VecDeque::new(),
            in_flight: None,
            ready_events: VecDeque::new(),
            shutdown: false,
        }
    }

    fn touch(&mut self, page_index: usize) {
        self.touch_seq = self.touch_seq.saturating_add(1);
        let seq = self.touch_seq;
        if let Some(entry) = self.cache.get_mut(&page_index) {
            entry.last_touch = seq;
        }
    }

    fn evict_to_budget(&mut self) {
        while self.cached_bytes > self.budget_bytes && self.cache.len() > 1 {
            let victim = self
                .cache
                .iter()
                .filter(|&(&idx, _)| self.anchor_page != Some(idx))
                .max_by(|(idx_a, item_a), (idx_b, item_b)| {
                    let rank_a = self.window_rank.get(idx_a).copied().unwrap_or(usize::MAX);
                    let rank_b = self.window_rank.get(idx_b).copied().unwrap_or(usize::MAX);
                    rank_a
                        .cmp(&rank_b)
                        .then_with(|| item_b.last_touch.cmp(&item_a.last_touch))
                })
                .map(|(&idx, _)| idx);
            let Some(victim_idx) = victim else {
                break;
            };
            if let Some(removed) = self.cache.remove(&victim_idx) {
                self.cached_bytes = self.cached_bytes.saturating_sub(removed.bytes);
            }
        }
    }

    fn insert_cached(&mut self, page_index: usize, frame: RgbaFrame) {
        let bytes = frame.estimated_bytes();
        self.touch_seq = self.touch_seq.saturating_add(1);
        let touch = self.touch_seq;
        if let Some(prev) = self.cache.insert(
            page_index,
            CachedTiffPage {
                frame,
                bytes,
                last_touch: touch,
            },
        ) {
            self.cached_bytes = self.cached_bytes.saturating_sub(prev.bytes);
        }
        self.cached_bytes = self.cached_bytes.saturating_add(bytes);
        self.evict_to_budget();
    }

    fn schedule_window(&mut self, anchor_index: usize, reversed: bool) -> bool {
        let Some(doc) = self.doc.clone() else {
            return false;
        };
        let total = doc.page_count();
        if total == 0 || anchor_index >= total {
            return false;
        }
        self.anchor_page = Some(anchor_index);
        self.queue.clear();
        self.window_rank.clear();

        let indices = build_priority_window(
            anchor_index,
            total,
            false,
            reversed,
            TIFF_PAGE_AHEAD,
            TIFF_PAGE_BEHIND,
        );
        let mut queued_any = false;
        for (rank, idx) in indices.into_iter().enumerate() {
            self.window_rank.insert(idx, rank);
            if self.cache.contains_key(&idx) {
                self.touch(idx);
            } else if self.in_flight != Some((self.doc_seq, idx)) {
                self.queue.push_back(PendingPageJob {
                    doc_seq: self.doc_seq,
                    generation: self.generation,
                    doc: doc.clone(),
                    page_index: idx,
                });
                queued_any = true;
            }
        }
        self.evict_to_budget();
        queued_any
    }
}

struct TiffCacheShared {
    state: Mutex<TiffCacheState>,
    wake: Condvar,
}

impl TiffCacheShared {
    fn lock_state(&self) -> MutexGuard<'_, TiffCacheState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn tiff_page_worker_loop(shared: &TiffCacheShared) {
    loop {
        let job = {
            let mut guard = shared.lock_state();
            loop {
                if guard.shutdown {
                    return;
                }
                if let Some(next_job) = guard.queue.pop_front() {
                    if next_job.doc_seq != guard.doc_seq
                        || guard.cache.contains_key(&next_job.page_index)
                    {
                        continue;
                    }
                    guard.in_flight = Some((next_job.doc_seq, next_job.page_index));
                    break next_job;
                }
                guard = shared
                    .wake
                    .wait(guard)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        };

        let raw_result = panic::catch_unwind(AssertUnwindSafe(|| {
            let frame = job.doc.decode_page(job.page_index)?;
            let thumb = make_tiff_thumb(&frame);
            Ok::<(RgbaFrame, RgbaFrame), DecodeError>((frame, thumb))
        }));
        let outcome = match raw_result {
            Ok(Ok((frame, thumb))) => TiffPageOutcome::Ready { frame, thumb },
            Ok(Err(err)) => TiffPageOutcome::Failed(err.to_string()),
            Err(_) => TiffPageOutcome::Failed("TIFF page decoder panicked".to_string()),
        };

        let mut guard = shared.lock_state();
        guard.in_flight = None;
        if job.doc_seq != guard.doc_seq {
            continue;
        }
        let relevant = guard.anchor_page == Some(job.page_index)
            || guard.window_rank.contains_key(&job.page_index);
        if relevant {
            if let TiffPageOutcome::Ready { ref frame, .. } = outcome {
                guard.insert_cached(job.page_index, frame.clone());
            }
            guard.ready_events.push_back(TiffPageEvent {
                generation: job.generation,
                page_index: job.page_index,
                outcome,
            });
        }
    }
}

pub struct TiffPageCache {
    shared: Arc<TiffCacheShared>,
    direction: DirectionTracker,
    worker: Option<JoinHandle<()>>,
}

impl TiffPageCache {
    #[must_use]
    pub fn spawn(budget_bytes: usize) -> Self {
        let shared = Arc::new(TiffCacheShared {
            state: Mutex::new(TiffCacheState::new(budget_bytes)),
            wake: Condvar::new(),
        });
        let worker_shared = Arc::clone(&shared);
        let worker = thread::Builder::new()
            .name("kadrj-tiff-pages".to_string())
            .spawn(move || tiff_page_worker_loop(&worker_shared))
            .ok();
        Self {
            shared,
            direction: DirectionTracker::default(),
            worker,
        }
    }

    pub fn open_document(&mut self, generation: u64, doc: LazyTiffDocument, initial_page: usize) {
        self.direction.reset();
        let total = doc.page_count();
        let target = initial_page.min(total.saturating_sub(1));
        self.direction.record_focus(target, total, false);

        let first_frame = doc.first_page().clone();
        let mut guard = self.shared.lock_state();
        guard.doc_seq = guard.doc_seq.saturating_add(1);
        guard.generation = generation;
        guard.doc = Some(doc);
        guard.anchor_page = Some(target);
        guard.window_rank.clear();
        guard.cache.clear();
        guard.cached_bytes = 0;
        guard.queue.clear();
        guard.ready_events.clear();
        guard.insert_cached(0, first_frame);
        if guard.schedule_window(target, self.direction.reversed) {
            self.shared.wake.notify_one();
        }
    }

    pub fn set_focus(&mut self, generation: u64, page_index: usize) {
        let mut guard = self.shared.lock_state();
        if guard.generation != generation {
            return;
        }
        let Some(total) = guard.doc.as_ref().map(LazyTiffDocument::page_count) else {
            return;
        };
        if total == 0 || page_index >= total {
            return;
        }
        self.direction.record_focus(page_index, total, false);
        if guard.schedule_window(page_index, self.direction.reversed) {
            self.shared.wake.notify_one();
        }
    }

    #[must_use]
    pub fn get_cached(&self, generation: u64, page_index: usize) -> Option<RgbaFrame> {
        let mut guard = self.shared.lock_state();
        if guard.generation != generation {
            return None;
        }
        guard.touch(page_index);
        guard
            .cache
            .get(&page_index)
            .map(|entry| entry.frame.clone())
    }

    #[must_use]
    pub fn is_page_scheduled(&self, generation: u64, page_index: usize) -> bool {
        let guard = self.shared.lock_state();
        if guard.generation != generation {
            return false;
        }
        guard.cache.contains_key(&page_index)
            || guard.in_flight == Some((guard.doc_seq, page_index))
            || guard.queue.iter().any(|job| job.page_index == page_index)
    }

    pub fn update_document_after_page_edit(
        &mut self,
        generation: u64,
        doc: LazyTiffDocument,
        edited_page: usize,
        updated_frame: Option<RgbaFrame>,
        focus_page: usize,
    ) {
        let total = doc.page_count();
        let target = focus_page.min(total.saturating_sub(1));
        let mut guard = self.shared.lock_state();
        if guard.generation != generation {
            return;
        }
        guard.doc_seq = guard.doc_seq.saturating_add(1);
        guard.doc = Some(doc);
        guard.queue.clear();
        guard.ready_events.clear();
        if let Some(frame) = updated_frame {
            guard.insert_cached(edited_page, frame);
        } else if let Some(removed) = guard.cache.remove(&edited_page) {
            guard.cached_bytes = guard.cached_bytes.saturating_sub(removed.bytes);
        }
        if guard.schedule_window(target, self.direction.reversed) {
            self.shared.wake.notify_one();
        }
    }

    pub fn update_document_after_page_delete(
        &mut self,
        generation: u64,
        doc: LazyTiffDocument,
        deleted_page: usize,
        focus_page: usize,
    ) {
        let total = doc.page_count();
        let target = focus_page.min(total.saturating_sub(1));
        let first_frame = doc.first_page().clone();
        self.direction.reset();
        self.direction.record_focus(target, total, false);

        let mut guard = self.shared.lock_state();
        if guard.generation != generation {
            return;
        }
        guard.doc_seq = guard.doc_seq.saturating_add(1);
        guard.doc = Some(doc);
        guard.queue.clear();
        guard.ready_events.clear();

        let old_cache = std::mem::take(&mut guard.cache);
        let mut shifted = HashMap::with_capacity(old_cache.len());
        let mut bytes_sum = 0usize;
        for (idx, entry) in old_cache {
            if idx < deleted_page {
                bytes_sum = bytes_sum.saturating_add(entry.bytes);
                shifted.insert(idx, entry);
            } else if idx > deleted_page {
                bytes_sum = bytes_sum.saturating_add(entry.bytes);
                shifted.insert(idx - 1, entry);
            }
        }
        guard.cache = shifted;
        guard.cached_bytes = bytes_sum;
        if !guard.cache.contains_key(&0) {
            guard.insert_cached(0, first_frame);
        }
        if guard.schedule_window(target, self.direction.reversed) {
            self.shared.wake.notify_one();
        }
    }

    pub fn close_document(&mut self) {
        self.direction.reset();
        let mut guard = self.shared.lock_state();
        guard.doc_seq = guard.doc_seq.saturating_add(1);
        guard.generation = 0;
        guard.doc = None;
        guard.anchor_page = None;
        guard.window_rank.clear();
        guard.cache.clear();
        guard.cached_bytes = 0;
        guard.queue.clear();
        guard.ready_events.clear();
    }

    #[must_use]
    pub fn cached_bytes(&self) -> usize {
        self.shared.lock_state().cached_bytes
    }

    #[must_use]
    pub fn has_pending_work(&self) -> bool {
        let guard = self.shared.lock_state();
        guard.in_flight.is_some() || !guard.queue.is_empty() || !guard.ready_events.is_empty()
    }

    #[must_use]
    pub fn poll_events(&self) -> Vec<TiffPageEvent> {
        self.shared.lock_state().ready_events.drain(..).collect()
    }
}

impl Drop for TiffPageCache {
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
    use std::fs::{self, File};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;
    use std::time::{Duration, Instant};

    use tiff::encoder::TiffEncoder;
    use tiff::encoder::colortype::RGB8;

    use crate::decode::DecodedMedia;

    use super::{
        LazyTiffDocument, TiffPageCache, TiffPageOutcome, decode_tiff_path, index_tiff_pages,
    };

    static TIFF_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = TIFF_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kadrj_tiff_test_{label}_{}_{seq}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn indexes_and_lazily_decodes_multipage_tiff_pages() {
        let dir = TempDir::new("multipage");
        let tiff_path = dir.path.join("scan.tif");
        {
            let mut file = File::create(&tiff_path).unwrap();
            let mut enc = TiffEncoder::new(&mut file).unwrap();
            enc.write_image::<RGB8>(16, 10, &[200, 10, 10].repeat(16 * 10))
                .unwrap();
            enc.write_image::<RGB8>(24, 12, &[10, 200, 10].repeat(24 * 12))
                .unwrap();
            enc.write_image::<RGB8>(12, 20, &[10, 10, 200].repeat(12 * 20))
                .unwrap();
        }

        let indexed = index_tiff_pages(&tiff_path).unwrap();
        assert_eq!(indexed.len(), 3);
        assert_eq!((indexed[0].width, indexed[0].height), (16, 10));
        assert_eq!((indexed[1].width, indexed[1].height), (24, 12));
        assert_eq!((indexed[2].width, indexed[2].height), (12, 20));

        let doc = LazyTiffDocument::open(&tiff_path).unwrap();
        assert_eq!(doc.page_count(), 3);
        assert_eq!(&doc.first_page().pixels[0..4], &[200, 10, 10, 255]);

        let page1 = doc.decode_page(1).unwrap();
        assert_eq!((page1.width, page1.height), (24, 12));
        assert_eq!(&page1.pixels[0..4], &[10, 200, 10, 255]);

        let page2 = doc.decode_page(2).unwrap();
        assert_eq!((page2.width, page2.height), (12, 20));
        assert_eq!(&page2.pixels[0..4], &[10, 10, 200, 255]);

        assert!(doc.decode_page(3).is_err());

        let media = decode_tiff_path(&tiff_path).unwrap();
        assert_eq!(media.page_count(), 3);
        assert!(matches!(media, DecodedMedia::MultiPageTiff(_)));
    }

    fn push_ifd_entry(buf: &mut Vec<u8>, tag: u16, field_type: u16, count: u32, value: u32) {
        buf.extend_from_slice(&tag.to_le_bytes());
        buf.extend_from_slice(&field_type.to_le_bytes());
        buf.extend_from_slice(&count.to_le_bytes());
        buf.extend_from_slice(&value.to_le_bytes());
    }

    #[test]
    fn decodes_8bit_rgb_palette_tiff_despite_tiff_colortype_rejection() {
        let dir = TempDir::new("palette8");
        let tiff_path = dir.path.join("palette.tiff");

        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"II");
        bytes.extend_from_slice(&42u16.to_le_bytes());
        bytes.extend_from_slice(&8u32.to_le_bytes());

        let num_entries: u16 = 10;
        let pixel_offset = 8u32 + 2 + u32::from(num_entries) * 12 + 4;
        let colormap_offset = pixel_offset + 4;
        bytes.extend_from_slice(&num_entries.to_le_bytes());
        push_ifd_entry(&mut bytes, 256, 4, 1, 2); // ImageWidth = 2
        push_ifd_entry(&mut bytes, 257, 4, 1, 2); // ImageLength = 2
        push_ifd_entry(&mut bytes, 258, 3, 1, 8); // BitsPerSample = 8
        push_ifd_entry(&mut bytes, 259, 3, 1, 1); // Compression = None
        push_ifd_entry(&mut bytes, 262, 3, 1, 3); // Photometric = RGBPalette
        push_ifd_entry(&mut bytes, 273, 4, 1, pixel_offset); // StripOffsets
        push_ifd_entry(&mut bytes, 277, 3, 1, 1); // SamplesPerPixel = 1
        push_ifd_entry(&mut bytes, 278, 4, 1, 2); // RowsPerStrip = 2
        push_ifd_entry(&mut bytes, 279, 4, 1, 4); // StripByteCounts = 4
        push_ifd_entry(&mut bytes, 320, 3, 768, colormap_offset); // ColorMap
        bytes.extend_from_slice(&0u32.to_le_bytes());

        // 2x2 palette indices: [0 (red), 1 (green), 2 (blue), 0 (red)]
        bytes.extend_from_slice(&[0u8, 1, 2, 0]);
        let mut cmap = vec![0u16; 768];
        cmap[0] = 65535; // red channel for idx 0
        cmap[256 + 1] = 65535; // green channel for idx 1
        cmap[512 + 2] = 65535; // blue channel for idx 2
        for val in cmap {
            bytes.extend_from_slice(&val.to_le_bytes());
        }
        fs::write(&tiff_path, &bytes).unwrap();

        let media = decode_tiff_path(&tiff_path).unwrap();
        let frame = media.primary_frame();
        assert_eq!((frame.width, frame.height), (2, 2));
        assert_eq!(&frame.pixels[0..4], &[255, 0, 0, 255]);
        assert_eq!(&frame.pixels[4..8], &[0, 255, 0, 255]);
        assert_eq!(&frame.pixels[8..12], &[0, 0, 255, 255]);
        assert_eq!(&frame.pixels[12..16], &[255, 0, 0, 255]);
    }

    #[test]
    fn decodes_1bit_white_is_zero_packed_tiff() {
        let dir = TempDir::new("gray1");
        let tiff_path = dir.path.join("bilevel.tif");

        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"II");
        bytes.extend_from_slice(&42u16.to_le_bytes());
        bytes.extend_from_slice(&8u32.to_le_bytes());

        let num_entries: u16 = 9;
        let pixel_offset = 8u32 + 2 + u32::from(num_entries) * 12 + 4;
        bytes.extend_from_slice(&num_entries.to_le_bytes());
        push_ifd_entry(&mut bytes, 256, 4, 1, 4); // ImageWidth = 4
        push_ifd_entry(&mut bytes, 257, 4, 1, 1); // ImageLength = 1
        push_ifd_entry(&mut bytes, 258, 3, 1, 1); // BitsPerSample = 1
        push_ifd_entry(&mut bytes, 259, 3, 1, 1); // Compression = None
        push_ifd_entry(&mut bytes, 262, 3, 1, 0); // Photometric = WhiteIsZero
        push_ifd_entry(&mut bytes, 273, 4, 1, pixel_offset);
        push_ifd_entry(&mut bytes, 277, 3, 1, 1);
        push_ifd_entry(&mut bytes, 278, 4, 1, 1);
        push_ifd_entry(&mut bytes, 279, 4, 1, 1);
        bytes.extend_from_slice(&0u32.to_le_bytes());
        // Bits: 1010_0000 -> WhiteIsZero: [black, white, black, white]
        bytes.push(0b1010_0000);
        fs::write(&tiff_path, &bytes).unwrap();

        let media = decode_tiff_path(&tiff_path).unwrap();
        let frame = media.primary_frame();
        assert_eq!((frame.width, frame.height), (4, 1));
        assert_eq!(&frame.pixels[0..4], &[0, 0, 0, 255]);
        assert_eq!(&frame.pixels[4..8], &[255, 255, 255, 255]);
        assert_eq!(&frame.pixels[8..12], &[0, 0, 0, 255]);
        assert_eq!(&frame.pixels[12..16], &[255, 255, 255, 255]);
    }

    fn wait_until(timeout: Duration, mut cond: impl FnMut() -> bool) {
        let deadline = Instant::now() + timeout;
        while !cond() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(cond(), "condition timed out");
    }

    #[test]
    fn tiff_page_cache_prefetches_neighbors_respects_budget_and_clears_on_close() {
        let dir = TempDir::new("page_cache");
        let tiff_path = dir.path.join("five_pages.tif");
        {
            let mut file = File::create(&tiff_path).unwrap();
            let mut enc = TiffEncoder::new(&mut file).unwrap();
            for idx in 0..5u8 {
                let rgb = [idx * 40 + 10, 50, 200].repeat(16 * 16);
                enc.write_image::<RGB8>(16, 16, &rgb).unwrap();
            }
        }

        // Each 16x16 RGBA frame is 1024 bytes; budget 2500 fits at most 2 pages.
        let doc = LazyTiffDocument::open(&tiff_path).unwrap();
        let mut cache = TiffPageCache::spawn(2500);
        cache.open_document(7, doc, 0);

        wait_until(Duration::from_secs(2), || {
            let _ = cache.poll_events();
            cache.get_cached(7, 1).is_some() && !cache.has_pending_work()
        });
        assert!(cache.cached_bytes() <= 2500);
        assert!(cache.get_cached(7, 0).is_some());
        let page1 = cache.get_cached(7, 1).unwrap();
        assert_eq!(&page1.as_bytes()[0..4], &[50, 50, 200, 255]);

        cache.set_focus(7, 4);
        wait_until(Duration::from_secs(2), || cache.get_cached(7, 4).is_some());
        assert!(cache.cached_bytes() <= 2500);
        let page4 = cache.get_cached(7, 4).unwrap();
        assert_eq!(&page4.as_bytes()[0..4], &[170, 50, 200, 255]);
        let events = cache.poll_events();
        assert!(events.iter().any(|ev| {
            ev.generation == 7
                && ev.page_index == 4
                && matches!(ev.outcome, TiffPageOutcome::Ready { .. })
        }));
        assert!(cache.is_page_scheduled(7, 4));

        cache.close_document();
        assert_eq!(cache.cached_bytes(), 0);
        assert!(cache.get_cached(7, 4).is_none());
        assert!(!cache.is_page_scheduled(7, 4));
    }

    #[test]
    fn selective_reindex_and_cache_update_preserve_untouched_pages_on_edit_and_delete() {
        let dir = TempDir::new("selective_update");
        let tiff_path = dir.path.join("three.tif");
        {
            let mut file = File::create(&tiff_path).unwrap();
            let mut enc = TiffEncoder::new(&mut file).unwrap();
            enc.write_image::<RGB8>(12, 8, &[220, 10, 10].repeat(12 * 8))
                .unwrap();
            enc.write_image::<RGB8>(16, 10, &[10, 220, 10].repeat(16 * 10))
                .unwrap();
            enc.write_image::<RGB8>(10, 14, &[10, 10, 220].repeat(10 * 14))
                .unwrap();
        }

        let doc = LazyTiffDocument::open(&tiff_path).unwrap();
        let mut cache = TiffPageCache::spawn(64 * 1024);
        cache.open_document(9, doc.clone(), 1);
        wait_until(Duration::from_secs(2), || {
            let _ = cache.poll_events();
            cache.get_cached(9, 1).is_some() && cache.get_cached(9, 2).is_some()
        });
        let orig_first_ptr = cache.get_cached(9, 0).unwrap().pixels.as_ptr();
        let orig_third_ptr = cache.get_cached(9, 2).unwrap().pixels.as_ptr();

        // Rotate page 1 on disk and selectively update without re-decoding page 0 or 2.
        let cancel = std::sync::atomic::AtomicBool::new(false);
        kadrj_resizer::rotate_tiff_page_lossless(&tiff_path, 1, 1, None, &cancel, |_| {}).unwrap();
        let edited_doc = doc.reindex_after_page_edit(1, None).unwrap();
        assert_eq!(edited_doc.page_dimensions(1), Some((10, 16)));
        let rotated_frame = edited_doc.decode_page(1).unwrap();
        cache.update_document_after_page_edit(9, edited_doc.clone(), 1, Some(rotated_frame), 1);

        assert_eq!(
            cache.get_cached(9, 0).unwrap().pixels.as_ptr(),
            orig_first_ptr
        );
        assert_eq!(
            cache.get_cached(9, 2).unwrap().pixels.as_ptr(),
            orig_third_ptr
        );
        assert_eq!(
            cache.get_cached(9, 1).map(|f| (f.width, f.height)),
            Some((10, 16))
        );

        // Delete page 1 on disk: cached page 2 shifts directly to index 1 with same buffer.
        kadrj_resizer::delete_tiff_page(&tiff_path, 1, None, &cancel, |_| {}).unwrap();
        let shrunk_doc = edited_doc.reindex_after_page_delete(1, None).unwrap();
        assert_eq!(shrunk_doc.page_count(), 2);
        cache.update_document_after_page_delete(9, shrunk_doc, 1, 1);
        let shifted = cache.get_cached(9, 1).unwrap();
        assert_eq!(shifted.pixels.as_ptr(), orig_third_ptr);
        assert_eq!((shifted.width, shifted.height), (10, 14));
    }
}
