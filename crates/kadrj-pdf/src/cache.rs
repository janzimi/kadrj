//! Async PDF page render worker with generation-based cancellation, priority queue,
//! background file-thumbnail queue (single-threaded PDFium), and adaptive RAM budget LRU cache.

use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};

use kadrj_platform::PdfReadingMode;
use pdfium_render::prelude::{PdfDocument, Pdfium};

use crate::document::{
    MAX_REGION_DIM, MIN_RENDER_DIM, PdfDocumentInfo, PdfRgbaPage, collect_document_info,
    render_page_region_rgba, render_page_rgba, render_page_rgba_sized,
};
use crate::runtime::{
    PdfError, load_pdfium, map_open_error, panic_payload_message, read_pdf_bytes,
};
use crate::text::{PdfPageTextLayer, PdfSearchMatch, extract_page_text_layer};

pub const WIDTH_BUCKET_STEP: u32 = 16;
const REGION_UV_SCALE: f32 = 10_000.0;
const MAX_CACHED_TEXT_PAGES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PdfRenderKey {
    pub page_index: usize,
    pub width_bucket: u32,
    pub height_px: u32,
    pub is_thumb: bool,
}

impl PdfRenderKey {
    #[must_use]
    pub fn page(page_index: usize, target_width: u32) -> Self {
        Self {
            page_index,
            width_bucket: target_width.max(MIN_RENDER_DIM),
            height_px: 0,
            is_thumb: false,
        }
    }

    #[must_use]
    pub fn page_exact(page_index: usize, width: u32, height: u32) -> Self {
        Self {
            page_index,
            width_bucket: width.max(MIN_RENDER_DIM),
            height_px: height.max(MIN_RENDER_DIM),
            is_thumb: false,
        }
    }

    #[must_use]
    pub fn thumb(page_index: usize, thumb_width: u32) -> Self {
        Self {
            page_index,
            width_bucket: bucket_render_width(thumb_width),
            height_px: 0,
            is_thumb: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PdfRegionKey {
    pub page_index: usize,
    pub region_q: [u16; 4],
    pub out_width: u32,
    pub out_height: u32,
}

impl PdfRegionKey {
    #[must_use]
    pub fn from_uv(
        page_index: usize,
        region_uv: [f32; 4],
        out_width: u32,
        out_height: u32,
    ) -> Self {
        let quant = |v: f32| (v.clamp(0.0, 1.0) * REGION_UV_SCALE).round() as u16;
        Self {
            page_index,
            region_q: [
                quant(region_uv[0]),
                quant(region_uv[1]),
                quant(region_uv[2]),
                quant(region_uv[3]),
            ],
            out_width: out_width.clamp(MIN_RENDER_DIM, MAX_REGION_DIM),
            out_height: out_height.clamp(MIN_RENDER_DIM, MAX_REGION_DIM),
        }
    }

    #[must_use]
    pub fn region_uv(self) -> [f32; 4] {
        self.region_q.map(|q| f32::from(q) / REGION_UV_SCALE)
    }
}

#[must_use]
pub fn bucket_render_width(width: u32) -> u32 {
    let clamped = width.max(MIN_RENDER_DIM);
    clamped.div_ceil(WIDTH_BUCKET_STEP) * WIDTH_BUCKET_STEP
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PdfExportPageJob {
    pub page_index: usize,
    pub render_width: u32,
}

#[derive(Debug, Clone)]
pub enum PdfCacheEvent {
    DocumentOpened {
        generation: u64,
        info: PdfDocumentInfo,
    },
    DocumentFailed {
        generation: u64,
        path: PathBuf,
        error: PdfError,
    },
    PageReady {
        generation: u64,
        key: PdfRenderKey,
        page: Arc<PdfRgbaPage>,
    },
    RegionReady {
        generation: u64,
        key: PdfRegionKey,
        page: Arc<PdfRgbaPage>,
    },
    PageFailed {
        generation: u64,
        key: PdfRenderKey,
        error: PdfError,
    },
    FileThumbReady {
        thumb_generation: u64,
        path: PathBuf,
        page: Arc<PdfRgbaPage>,
    },
    PreviewPageReady {
        generation: u64,
        seq: u64,
        page_index: usize,
        page: Arc<PdfRgbaPage>,
    },
    TextReady {
        generation: u64,
        page_index: usize,
        layer: Arc<PdfPageTextLayer>,
    },
    SearchFinished {
        generation: u64,
        seq: u64,
        matches: Vec<PdfSearchMatch>,
    },
}

struct CachedPdfPage {
    page: Arc<PdfRgbaPage>,
    bytes: usize,
    last_touch: u64,
}

pub struct PdfMemoryCache {
    budget_bytes: usize,
    entries: HashMap<PdfRenderKey, CachedPdfPage>,
    cached_bytes: usize,
    touch_seq: u64,
    pinned: HashSet<PdfRenderKey>,
}

impl PdfMemoryCache {
    #[must_use]
    pub fn new(budget_bytes: usize) -> Self {
        Self {
            budget_bytes: budget_bytes.max(1),
            entries: HashMap::new(),
            cached_bytes: 0,
            touch_seq: 0,
            pinned: HashSet::new(),
        }
    }

    #[must_use]
    pub const fn budget_bytes(&self) -> usize {
        self.budget_bytes
    }

    #[must_use]
    pub const fn cached_bytes(&self) -> usize {
        self.cached_bytes
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[must_use]
    pub fn contains(&self, key: &PdfRenderKey) -> bool {
        self.entries.contains_key(key)
    }

    pub fn set_pinned(&mut self, keys: impl IntoIterator<Item = PdfRenderKey>) {
        self.pinned.clear();
        self.pinned.extend(keys);
    }

    pub fn get(&mut self, key: &PdfRenderKey) -> Option<Arc<PdfRgbaPage>> {
        self.touch_seq = self.touch_seq.saturating_add(1);
        let touch = self.touch_seq;
        let entry = self.entries.get_mut(key)?;
        entry.last_touch = touch;
        Some(Arc::clone(&entry.page))
    }

    pub fn insert(&mut self, key: PdfRenderKey, page: Arc<PdfRgbaPage>) {
        let bytes = page.estimated_bytes();
        self.touch_seq = self.touch_seq.saturating_add(1);
        let touch = self.touch_seq;
        if let Some(prev) = self.entries.insert(
            key,
            CachedPdfPage {
                page,
                bytes,
                last_touch: touch,
            },
        ) {
            self.cached_bytes = self.cached_bytes.saturating_sub(prev.bytes);
        }
        self.cached_bytes = self.cached_bytes.saturating_add(bytes);
        self.evict_to_budget();
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.pinned.clear();
        self.cached_bytes = 0;
    }

    pub fn clear_pages(&mut self) {
        self.entries.retain(|key, _| key.is_thumb);
        self.pinned.retain(|key| key.is_thumb);
        self.cached_bytes = self.entries.values().map(|item| item.bytes).sum();
    }

    fn evict_to_budget(&mut self) {
        while self.cached_bytes > self.budget_bytes && self.entries.len() > 1 {
            let victim = self
                .entries
                .iter()
                .filter(|(key, _)| !self.pinned.contains(*key))
                .min_by_key(|(key, item)| (key.is_thumb, item.last_touch))
                .map(|(key, _)| *key)
                .or_else(|| {
                    self.entries
                        .iter()
                        .min_by_key(|(_, item)| item.last_touch)
                        .map(|(key, _)| *key)
                });

            let Some(victim_key) = victim else {
                break;
            };
            if let Some(removed) = self.entries.remove(&victim_key) {
                self.cached_bytes = self.cached_bytes.saturating_sub(removed.bytes);
            }
        }
    }
}

struct PreviewJob {
    generation: u64,
    seq: u64,
    bytes: Arc<Vec<u8>>,
    page_index: usize,
    width: u32,
}

struct ExportPagesTask {
    generation: u64,
    pages: Vec<PdfExportPageJob>,
    cancel: Arc<AtomicBool>,
    tx: mpsc::SyncSender<Result<PdfRgbaPage, PdfError>>,
}

struct SearchJob {
    generation: u64,
    seq: u64,
    query: String,
    case_sensitive: bool,
}

struct OpenDocRequest {
    generation: u64,
    path: PathBuf,
    password: Option<String>,
}

struct WorkerState {
    doc_generation: u64,
    doc_opening: bool,
    pending_open: Option<OpenDocRequest>,
    queue: VecDeque<(u64, PdfRenderKey)>,
    in_flight: Option<PdfRenderKey>,
    region_queue: VecDeque<(u64, PdfRegionKey)>,
    region_in_flight: Option<PdfRegionKey>,
    pending_preview: Option<PreviewJob>,
    preview_in_flight: bool,
    pending_export: Option<ExportPagesTask>,
    export_in_flight: bool,
    export_cancel: Option<Arc<AtomicBool>>,
    text_queue: VecDeque<(u64, usize)>,
    text_in_flight: Option<usize>,
    text_cache: HashMap<usize, Arc<PdfPageTextLayer>>,
    search_seq: u64,
    pending_search: Option<SearchJob>,
    search_in_flight: bool,
    thumb_generation: u64,
    file_thumb_in_flight: bool,
    file_thumb_queue: VecDeque<(u64, PathBuf, u32)>,
    file_thumb_seen: HashSet<PathBuf>,
    reading_mode: PdfReadingMode,
    cache: PdfMemoryCache,
    events: VecDeque<PdfCacheEvent>,
    shutdown: bool,
}

struct Shared {
    state: Mutex<WorkerState>,
    wake: Condvar,
}

impl Shared {
    fn lock_state(&self) -> MutexGuard<'_, WorkerState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

enum IdleTask {
    OpenDocument(OpenDocRequest),
    FileThumb(u64, PathBuf, u32),
}

enum SessionTask {
    RenderPage(PdfRenderKey, PdfReadingMode),
    RenderRegion(PdfRegionKey, PdfReadingMode),
    RenderPreview(PreviewJob),
    ExportPages(ExportPagesTask),
    ExtractText(usize),
    Search(SearchJob),
    FileThumb(u64, PathBuf, u32),
}

fn wait_for_idle_task(shared: &Shared) -> Option<IdleTask> {
    let mut guard = shared.lock_state();
    loop {
        if guard.shutdown {
            return None;
        }
        if let Some(req) = guard.pending_open.take() {
            guard.doc_opening = true;
            return Some(IdleTask::OpenDocument(req));
        }
        while let Some((thumb_gen, path, width)) = guard.file_thumb_queue.pop_front() {
            if thumb_gen == guard.thumb_generation {
                guard.file_thumb_in_flight = true;
                return Some(IdleTask::FileThumb(thumb_gen, path, width));
            }
        }
        guard = shared
            .wake
            .wait(guard)
            .unwrap_or_else(PoisonError::into_inner);
    }
}

fn pop_next_queued_page(
    guard: &mut WorkerState,
    active_gen: u64,
    thumbs_allowed: bool,
) -> Option<PdfRenderKey> {
    while let Some(&(job_gen, key)) = guard.queue.front() {
        if !thumbs_allowed && key.is_thumb {
            return None;
        }
        guard.queue.pop_front();
        if job_gen == active_gen && !guard.cache.contains(&key) {
            return Some(key);
        }
    }
    None
}

fn next_session_task(shared: &Shared, active_gen: u64) -> Option<SessionTask> {
    let mut guard = shared.lock_state();
    loop {
        if guard.shutdown || guard.doc_generation != active_gen || guard.pending_open.is_some() {
            return None;
        }
        if let Some(job) = guard.pending_preview.take()
            && job.generation == active_gen
        {
            guard.preview_in_flight = true;
            return Some(SessionTask::RenderPreview(job));
        }
        if let Some(job) = guard.pending_export.take()
            && job.generation == active_gen
        {
            guard.export_in_flight = true;
            guard.export_cancel = Some(Arc::clone(&job.cancel));
            return Some(SessionTask::ExportPages(job));
        }
        while let Some((job_gen, key)) = guard.region_queue.pop_front() {
            if job_gen != active_gen {
                continue;
            }
            let mode = guard.reading_mode;
            guard.region_in_flight = Some(key);
            return Some(SessionTask::RenderRegion(key, mode));
        }
        if let Some(key) = pop_next_queued_page(&mut guard, active_gen, false) {
            let mode = guard.reading_mode;
            guard.in_flight = Some(key);
            return Some(SessionTask::RenderPage(key, mode));
        }
        while let Some((job_gen, page_index)) = guard.text_queue.pop_front() {
            if job_gen != active_gen || guard.text_cache.contains_key(&page_index) {
                continue;
            }
            guard.text_in_flight = Some(page_index);
            return Some(SessionTask::ExtractText(page_index));
        }
        if let Some(job) = guard.pending_search.take()
            && job.generation == active_gen
            && job.seq == guard.search_seq
        {
            guard.search_in_flight = true;
            return Some(SessionTask::Search(job));
        }
        if let Some(key) = pop_next_queued_page(&mut guard, active_gen, true) {
            let mode = guard.reading_mode;
            guard.in_flight = Some(key);
            return Some(SessionTask::RenderPage(key, mode));
        }
        while let Some((thumb_gen, path, width)) = guard.file_thumb_queue.pop_front() {
            if thumb_gen == guard.thumb_generation {
                guard.file_thumb_in_flight = true;
                return Some(SessionTask::FileThumb(thumb_gen, path, width));
            }
        }
        guard = shared
            .wake
            .wait(guard)
            .unwrap_or_else(PoisonError::into_inner);
    }
}

fn render_external_file_thumb(
    shared: &Shared,
    pdfium: &Pdfium,
    thumb_generation: u64,
    path: &Path,
    width: u32,
) {
    let rendered = read_pdf_bytes(path).ok().and_then(|bytes| {
        panic::catch_unwind(AssertUnwindSafe(|| {
            let document = pdfium
                .load_pdf_from_byte_slice(&bytes, None)
                .map_err(|err| map_open_error(&err))?;
            render_page_rgba(&document, 0, width)
        }))
        .ok()
        .and_then(Result::ok)
    });

    let mut guard = shared.lock_state();
    guard.file_thumb_in_flight = false;
    if let Some(page) = rendered
        && guard.thumb_generation == thumb_generation
    {
        guard.events.push_back(PdfCacheEvent::FileThumbReady {
            thumb_generation,
            path: path.to_path_buf(),
            page: Arc::new(page),
        });
    }
}

fn render_preview_page(shared: &Shared, pdfium: &Pdfium, job: &PreviewJob) {
    let render_res = panic::catch_unwind(AssertUnwindSafe(|| {
        let preview_doc = pdfium
            .load_pdf_from_byte_slice(&job.bytes, None)
            .map_err(|err| map_open_error(&err))?;
        render_page_rgba(&preview_doc, job.page_index, job.width)
    }));
    let mut guard = shared.lock_state();
    guard.preview_in_flight = false;
    if guard.doc_generation != job.generation {
        return;
    }
    if let Ok(Ok(page)) = render_res {
        guard.events.push_back(PdfCacheEvent::PreviewPageReady {
            generation: job.generation,
            seq: job.seq,
            page_index: job.page_index,
            page: Arc::new(page),
        });
    }
}

fn handle_export_pages(shared: &Shared, document: &PdfDocument<'_>, task: &ExportPagesTask) {
    for page_job in &task.pages {
        if task.cancel.load(Ordering::Relaxed) {
            break;
        }
        {
            let guard = shared.lock_state();
            if guard.shutdown || guard.doc_generation != task.generation {
                break;
            }
        }
        let render_res = panic::catch_unwind(AssertUnwindSafe(|| {
            render_page_rgba(document, page_job.page_index, page_job.render_width)
        }));
        let outcome = match render_res {
            Ok(res) => res,
            Err(payload) => Err(PdfError::Panicked(panic_payload_message(payload.as_ref()))),
        };
        let is_err = outcome.is_err();
        if task.tx.send(outcome).is_err() || is_err {
            break;
        }
    }
    let mut guard = shared.lock_state();
    guard.export_in_flight = false;
    guard.export_cancel = None;
}

fn cancel_active_exports(guard: &mut WorkerState) {
    if let Some(pending) = guard.pending_export.take() {
        pending.cancel.store(true, Ordering::Relaxed);
    }
    if let Some(cancel) = &guard.export_cancel {
        cancel.store(true, Ordering::Relaxed);
    }
}

fn handle_render_page(
    shared: &Shared,
    document: &PdfDocument<'_>,
    generation: u64,
    key: PdfRenderKey,
    reading_mode: PdfReadingMode,
) -> bool {
    let render_res = panic::catch_unwind(AssertUnwindSafe(|| {
        let mut page = if !key.is_thumb && key.height_px > 0 {
            render_page_rgba_sized(document, key.page_index, key.width_bucket, key.height_px)?
        } else {
            render_page_rgba(document, key.page_index, key.width_bucket)?
        };
        if !key.is_thumb {
            page.apply_reading_mode(reading_mode);
        }
        Ok(page)
    }));

    let mut guard = shared.lock_state();
    guard.in_flight = None;
    if guard.doc_generation != generation {
        return false;
    }
    if !key.is_thumb && guard.reading_mode != reading_mode {
        return true;
    }

    match render_res {
        Ok(Ok(page)) => {
            let shared_page = Arc::new(page);
            guard.cache.insert(key, Arc::clone(&shared_page));
            guard.events.push_back(PdfCacheEvent::PageReady {
                generation,
                key,
                page: shared_page,
            });
            true
        }
        Ok(Err(error)) => {
            guard.events.push_back(PdfCacheEvent::PageFailed {
                generation,
                key,
                error,
            });
            true
        }
        Err(payload) => {
            guard.events.push_back(PdfCacheEvent::PageFailed {
                generation,
                key,
                error: PdfError::Panicked(panic_payload_message(payload.as_ref())),
            });
            false
        }
    }
}

fn handle_render_region(
    shared: &Shared,
    document: &PdfDocument<'_>,
    generation: u64,
    key: PdfRegionKey,
    reading_mode: PdfReadingMode,
) -> bool {
    let render_res = panic::catch_unwind(AssertUnwindSafe(|| {
        let mut page = render_page_region_rgba(
            document,
            key.page_index,
            key.region_uv(),
            key.out_width,
            key.out_height,
        )?;
        page.apply_reading_mode(reading_mode);
        Ok::<_, PdfError>(page)
    }));

    let mut guard = shared.lock_state();
    guard.region_in_flight = None;
    if guard.doc_generation != generation {
        return false;
    }
    if guard.reading_mode == reading_mode
        && let Ok(Ok(page)) = render_res
    {
        guard.events.push_back(PdfCacheEvent::RegionReady {
            generation,
            key,
            page: Arc::new(page),
        });
    }
    true
}

fn store_text_layer(guard: &mut WorkerState, page_index: usize, layer: Arc<PdfPageTextLayer>) {
    if guard.text_cache.len() >= MAX_CACHED_TEXT_PAGES
        && !guard.text_cache.contains_key(&page_index)
        && let Some(&victim) = guard.text_cache.keys().next()
    {
        guard.text_cache.remove(&victim);
    }
    guard.text_cache.insert(page_index, layer);
}

fn handle_extract_text(
    shared: &Shared,
    document: &PdfDocument<'_>,
    generation: u64,
    page_index: usize,
) -> bool {
    let extract_res = panic::catch_unwind(AssertUnwindSafe(|| {
        extract_page_text_layer(document, page_index)
    }));
    let mut guard = shared.lock_state();
    guard.text_in_flight = None;
    if guard.doc_generation != generation {
        return false;
    }
    match extract_res {
        Ok(Ok(layer)) => {
            let shared_layer = Arc::new(layer);
            store_text_layer(&mut guard, page_index, Arc::clone(&shared_layer));
            guard.events.push_back(PdfCacheEvent::TextReady {
                generation,
                page_index,
                layer: shared_layer,
            });
            true
        }
        Ok(Err(_)) => true,
        Err(_) => false,
    }
}

fn handle_search_job(shared: &Shared, document: &PdfDocument<'_>, job: &SearchJob) {
    let page_count = usize::from(document.pages().len());
    let mut matches = Vec::new();
    for page_index in 0..page_count {
        let cached = {
            let mut guard = shared.lock_state();
            if guard.shutdown
                || guard.doc_generation != job.generation
                || guard.search_seq != job.seq
                || guard.pending_open.is_some()
            {
                guard.search_in_flight = false;
                return;
            }
            guard.text_cache.get(&page_index).cloned()
        };
        if let Some(layer) = cached {
            matches.extend(layer.search(&job.query, job.case_sensitive));
        } else if let Ok(Ok(layer)) = panic::catch_unwind(AssertUnwindSafe(|| {
            extract_page_text_layer(document, page_index)
        })) {
            let shared_layer = Arc::new(layer);
            matches.extend(shared_layer.search(&job.query, job.case_sensitive));
            let mut guard = shared.lock_state();
            if guard.doc_generation == job.generation {
                store_text_layer(&mut guard, page_index, shared_layer);
            }
        }
    }
    let mut guard = shared.lock_state();
    guard.search_in_flight = false;
    if guard.doc_generation == job.generation && guard.search_seq == job.seq {
        guard.events.push_back(PdfCacheEvent::SearchFinished {
            generation: job.generation,
            seq: job.seq,
            matches,
        });
    }
}

fn run_document_session(shared: &Shared, pdfium: &Pdfium, req: &OpenDocRequest) {
    let generation = req.generation;
    let path = req.path.as_path();
    let bytes = match read_pdf_bytes(path) {
        Ok(data) => data,
        Err(error) => {
            let mut guard = shared.lock_state();
            guard.doc_opening = false;
            guard.events.push_back(PdfCacheEvent::DocumentFailed {
                generation,
                path: path.to_path_buf(),
                error,
            });
            return;
        }
    };

    let open_result = panic::catch_unwind(AssertUnwindSafe(|| {
        let document = pdfium
            .load_pdf_from_byte_slice(&bytes, req.password.as_deref())
            .map_err(|err| map_open_error(&err))?;
        let info = collect_document_info(&document, path, &bytes)?;
        Ok::<_, PdfError>((document, info))
    }));

    let (document, info) = match open_result {
        Ok(Ok(pair)) => pair,
        Ok(Err(error)) => {
            let mut guard = shared.lock_state();
            guard.doc_opening = false;
            guard.events.push_back(PdfCacheEvent::DocumentFailed {
                generation,
                path: path.to_path_buf(),
                error,
            });
            return;
        }
        Err(payload) => {
            let mut guard = shared.lock_state();
            guard.doc_opening = false;
            guard.events.push_back(PdfCacheEvent::DocumentFailed {
                generation,
                path: path.to_path_buf(),
                error: PdfError::Panicked(panic_payload_message(payload.as_ref())),
            });
            return;
        }
    };

    {
        let mut guard = shared.lock_state();
        guard.doc_opening = false;
        if guard.doc_generation != generation {
            return;
        }
        guard
            .events
            .push_back(PdfCacheEvent::DocumentOpened { generation, info });
    }

    while let Some(task) = next_session_task(shared, generation) {
        match task {
            SessionTask::RenderPage(key, reading_mode) => {
                if !handle_render_page(shared, &document, generation, key, reading_mode) {
                    break;
                }
            }
            SessionTask::RenderRegion(key, reading_mode) => {
                if !handle_render_region(shared, &document, generation, key, reading_mode) {
                    break;
                }
            }
            SessionTask::RenderPreview(job) => {
                render_preview_page(shared, pdfium, &job);
            }
            SessionTask::ExportPages(job) => {
                handle_export_pages(shared, &document, &job);
            }
            SessionTask::ExtractText(page_index) => {
                if !handle_extract_text(shared, &document, generation, page_index) {
                    break;
                }
            }
            SessionTask::Search(job) => {
                handle_search_job(shared, &document, &job);
            }
            SessionTask::FileThumb(thumb_gen, thumb_path, width) => {
                render_external_file_thumb(shared, pdfium, thumb_gen, &thumb_path, width);
            }
        }
    }
}

fn worker_loop(shared: &Shared) {
    let mut pdfium_slot: Option<Result<Pdfium, PdfError>> = None;

    while let Some(task) = wait_for_idle_task(shared) {
        let pdfium_res = pdfium_slot.get_or_insert_with(load_pdfium);
        match task {
            IdleTask::OpenDocument(req) => match pdfium_res {
                Ok(pdfium) => run_document_session(shared, pdfium, &req),
                Err(error) => {
                    let mut guard = shared.lock_state();
                    guard.doc_opening = false;
                    guard.events.push_back(PdfCacheEvent::DocumentFailed {
                        generation: req.generation,
                        path: req.path,
                        error: error.clone(),
                    });
                }
            },
            IdleTask::FileThumb(thumb_gen, path, width) => {
                if let Ok(pdfium) = pdfium_res {
                    render_external_file_thumb(shared, pdfium, thumb_gen, &path, width);
                } else {
                    shared.lock_state().file_thumb_in_flight = false;
                }
            }
        }
    }
}

pub struct PdfPageCache {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

impl PdfPageCache {
    #[must_use]
    pub fn spawn(budget_bytes: usize) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(WorkerState {
                doc_generation: 0,
                doc_opening: false,
                pending_open: None,
                queue: VecDeque::new(),
                in_flight: None,
                region_queue: VecDeque::new(),
                region_in_flight: None,
                pending_preview: None,
                preview_in_flight: false,
                pending_export: None,
                export_in_flight: false,
                export_cancel: None,
                text_queue: VecDeque::new(),
                text_in_flight: None,
                text_cache: HashMap::new(),
                search_seq: 0,
                pending_search: None,
                search_in_flight: false,
                thumb_generation: 0,
                file_thumb_in_flight: false,
                file_thumb_queue: VecDeque::new(),
                file_thumb_seen: HashSet::new(),
                reading_mode: PdfReadingMode::Paper,
                cache: PdfMemoryCache::new(budget_bytes),
                events: VecDeque::new(),
                shutdown: false,
            }),
            wake: Condvar::new(),
        });

        let worker_shared = Arc::clone(&shared);
        let worker = thread::Builder::new()
            .name("kadrj-pdf-worker".to_string())
            .spawn(move || worker_loop(&worker_shared))
            .ok();

        Self { shared, worker }
    }

    #[must_use]
    pub fn open_document(&self, path: PathBuf) -> u64 {
        self.open_document_with_password(path, None)
    }

    #[must_use]
    pub fn open_document_with_password(&self, path: PathBuf, password: Option<String>) -> u64 {
        let mut guard = self.shared.lock_state();
        guard.doc_generation = guard.doc_generation.saturating_add(1);
        let generation = guard.doc_generation;
        guard.pending_open = Some(OpenDocRequest {
            generation,
            path,
            password,
        });
        guard.queue.clear();
        guard.region_queue.clear();
        guard.pending_preview = None;
        guard.text_queue.clear();
        guard.text_cache.clear();
        guard.search_seq = guard.search_seq.saturating_add(1);
        guard.pending_search = None;
        cancel_active_exports(&mut guard);
        guard.cache.clear();
        self.shared.wake.notify_one();
        generation
    }

    pub fn close_document(&self) {
        let mut guard = self.shared.lock_state();
        guard.doc_generation = guard.doc_generation.saturating_add(1);
        guard.pending_open = None;
        guard.queue.clear();
        guard.region_queue.clear();
        guard.pending_preview = None;
        guard.text_queue.clear();
        guard.text_cache.clear();
        guard.search_seq = guard.search_seq.saturating_add(1);
        guard.pending_search = None;
        cancel_active_exports(&mut guard);
        guard.cache.clear();
        self.shared.wake.notify_one();
    }

    pub fn set_reading_mode(&self, mode: PdfReadingMode) {
        let mut guard = self.shared.lock_state();
        if guard.reading_mode == mode {
            return;
        }
        guard.reading_mode = mode;
        guard.cache.clear_pages();
        guard.queue.retain(|(_, key)| key.is_thumb);
        guard.region_queue.clear();
        guard.events.retain(|ev| {
            !matches!(ev, PdfCacheEvent::PageReady { key, .. } if !key.is_thumb)
                && !matches!(ev, PdfCacheEvent::RegionReady { .. })
        });
        self.shared.wake.notify_one();
    }

    #[must_use]
    pub fn reset_file_thumbs(&self) -> u64 {
        let mut guard = self.shared.lock_state();
        guard.thumb_generation = guard.thumb_generation.saturating_add(1);
        guard.file_thumb_queue.clear();
        guard.file_thumb_seen.clear();
        guard.thumb_generation
    }

    pub fn enqueue_file_thumbs(&self, paths: &[PathBuf], thumb_width: u32) {
        let width = bucket_render_width(thumb_width);
        let mut guard = self.shared.lock_state();
        let thumb_gen = guard.thumb_generation;
        let mut added = false;
        for path in paths {
            if guard.file_thumb_seen.insert(path.clone()) {
                guard
                    .file_thumb_queue
                    .push_back((thumb_gen, path.clone(), width));
                added = true;
            }
        }
        if added {
            self.shared.wake.notify_one();
        }
    }

    pub fn request_pages(&self, generation: u64, priority_keys: &[PdfRenderKey]) {
        let mut guard = self.shared.lock_state();
        if guard.doc_generation != generation {
            return;
        }
        guard.cache.set_pinned(priority_keys.iter().copied());
        guard.queue.clear();
        for &key in priority_keys {
            if !guard.cache.contains(&key) && guard.in_flight != Some(key) {
                guard.queue.push_back((generation, key));
            }
        }
        self.shared.wake.notify_one();
    }

    pub fn request_regions(&self, generation: u64, regions: &[PdfRegionKey]) {
        let mut guard = self.shared.lock_state();
        if guard.doc_generation != generation {
            return;
        }
        guard.region_queue.clear();
        for &key in regions {
            if guard.region_in_flight != Some(key) {
                guard.region_queue.push_back((generation, key));
            }
        }
        if !guard.region_queue.is_empty() {
            self.shared.wake.notify_one();
        }
    }

    pub fn request_preview_page(
        &self,
        generation: u64,
        seq: u64,
        pdf_bytes: Arc<Vec<u8>>,
        page_index: usize,
        target_width: u32,
    ) {
        let mut guard = self.shared.lock_state();
        if guard.doc_generation != generation {
            return;
        }
        guard.pending_preview = Some(PreviewJob {
            generation,
            seq,
            bytes: pdf_bytes,
            page_index,
            width: bucket_render_width(target_width),
        });
        self.shared.wake.notify_one();
    }

    #[must_use]
    pub fn request_export_pages(
        &self,
        generation: u64,
        pages: Vec<PdfExportPageJob>,
        cancel: Arc<AtomicBool>,
        channel_cap: usize,
    ) -> mpsc::Receiver<Result<PdfRgbaPage, PdfError>> {
        let (tx, rx) = mpsc::sync_channel(channel_cap.max(1));
        let mut guard = self.shared.lock_state();
        if guard.doc_generation != generation {
            drop(guard);
            let _ = tx.send(Err(PdfError::InvalidDocument(
                "PDF document is no longer active".to_string(),
            )));
            return rx;
        }
        guard.pending_export = Some(ExportPagesTask {
            generation,
            pages,
            cancel,
            tx,
        });
        self.shared.wake.notify_one();
        rx
    }

    pub fn request_text_pages(&self, generation: u64, page_indices: &[usize]) {
        let mut guard = self.shared.lock_state();
        if guard.doc_generation != generation {
            return;
        }
        guard.text_queue.clear();
        for &page_index in page_indices {
            if !guard.text_cache.contains_key(&page_index)
                && guard.text_in_flight != Some(page_index)
                && !guard.text_queue.iter().any(|&(_, idx)| idx == page_index)
            {
                guard.text_queue.push_back((generation, page_index));
            }
        }
        if !guard.text_queue.is_empty() {
            self.shared.wake.notify_one();
        }
    }

    #[must_use]
    pub fn get_cached_text(&self, page_index: usize) -> Option<Arc<PdfPageTextLayer>> {
        self.shared
            .lock_state()
            .text_cache
            .get(&page_index)
            .cloned()
    }

    #[must_use]
    pub fn request_search(
        &self,
        generation: u64,
        query: String,
        case_sensitive: bool,
    ) -> Option<u64> {
        let mut guard = self.shared.lock_state();
        if guard.doc_generation != generation {
            return None;
        }
        guard.search_seq = guard.search_seq.saturating_add(1);
        let seq = guard.search_seq;
        guard.pending_search = Some(SearchJob {
            generation,
            seq,
            query,
            case_sensitive,
        });
        self.shared.wake.notify_one();
        Some(seq)
    }

    pub fn cancel_search(&self) {
        let mut guard = self.shared.lock_state();
        guard.search_seq = guard.search_seq.saturating_add(1);
        guard.pending_search = None;
    }

    #[must_use]
    pub fn get_cached(&self, key: PdfRenderKey) -> Option<Arc<PdfRgbaPage>> {
        self.shared.lock_state().cache.get(&key)
    }

    #[must_use]
    pub fn cached_bytes(&self) -> usize {
        self.shared.lock_state().cache.cached_bytes()
    }

    #[must_use]
    pub fn has_pending_work(&self) -> bool {
        let guard = self.shared.lock_state();
        guard.doc_opening
            || guard.pending_open.is_some()
            || guard.in_flight.is_some()
            || guard.region_in_flight.is_some()
            || guard.file_thumb_in_flight
            || guard.preview_in_flight
            || guard.pending_preview.is_some()
            || guard.export_in_flight
            || guard.pending_export.is_some()
            || guard.text_in_flight.is_some()
            || guard.search_in_flight
            || guard.pending_search.is_some()
            || !guard.queue.is_empty()
            || !guard.region_queue.is_empty()
            || !guard.text_queue.is_empty()
            || !guard.file_thumb_queue.is_empty()
            || !guard.events.is_empty()
    }

    #[must_use]
    pub fn poll_events(&self) -> Vec<PdfCacheEvent> {
        self.shared.lock_state().events.drain(..).collect()
    }
}

impl Drop for PdfPageCache {
    fn drop(&mut self) {
        {
            let mut guard = self.shared.lock_state();
            guard.shutdown = true;
            guard.queue.clear();
            guard.region_queue.clear();
            guard.pending_preview = None;
            guard.text_queue.clear();
            guard.search_seq = guard.search_seq.saturating_add(1);
            guard.pending_search = None;
            cancel_active_exports(&mut guard);
            guard.file_thumb_queue.clear();
            self.shared.wake.notify_all();
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use bytes::Bytes;

    use crate::document::PdfRgbaPage;
    use crate::runtime::PdfError;

    use super::{
        PdfExportPageJob, PdfMemoryCache, PdfPageCache, PdfRegionKey, PdfRenderKey,
        bucket_render_width,
    };

    fn dummy_page(page_index: usize, bytes: usize) -> Arc<PdfRgbaPage> {
        Arc::new(PdfRgbaPage {
            page_index,
            width: 10,
            height: 10,
            pixels: Bytes::from(vec![255; bytes]),
        })
    }

    #[test]
    fn bucket_render_width_rounds_up_to_16px_steps() {
        assert_eq!(bucket_render_width(1), 16);
        assert_eq!(bucket_render_width(100), 112);
        assert_eq!(bucket_render_width(128), 128);
    }

    #[test]
    fn page_render_key_keeps_exact_width_above_minimum() {
        assert_eq!(PdfRenderKey::page(0, 7).width_bucket, 16);
        assert_eq!(PdfRenderKey::page(0, 813).width_bucket, 813);
        assert_eq!(PdfRenderKey::page(2, 1441).width_bucket, 1441);
        assert_eq!(PdfRenderKey::thumb(0, 128).width_bucket, 128);

        let exact = PdfRenderKey::page_exact(3, 1191, 1684);
        assert_eq!(
            (exact.page_index, exact.width_bucket, exact.height_px),
            (3, 1191, 1684)
        );
        let clamped = PdfRenderKey::page_exact(0, 4, 8);
        assert_eq!((clamped.width_bucket, clamped.height_px), (16, 16));
    }

    #[test]
    fn memory_cache_evicts_unpinned_pages_to_stay_within_budget() {
        let mut cache = PdfMemoryCache::new(250);
        let key0 = PdfRenderKey::page(0, 640);
        let key1 = PdfRenderKey::page(1, 640);
        let key2 = PdfRenderKey::page(2, 640);

        cache.set_pinned([key2]);
        cache.insert(key0, dummy_page(0, 100));
        cache.insert(key1, dummy_page(1, 100));
        assert_eq!(cache.cached_bytes(), 200);

        // Touch key0 so key1 becomes the oldest unpinned victim.
        assert!(cache.get(&key0).is_some());
        cache.insert(key2, dummy_page(2, 100));

        assert!(cache.cached_bytes() <= 250);
        assert!(cache.contains(&key2));
        assert!(cache.contains(&key0));
        assert!(!cache.contains(&key1));
    }

    #[test]
    fn memory_cache_clear_pages_preserves_thumbnails() {
        let mut cache = PdfMemoryCache::new(1024);
        let page_key = PdfRenderKey::page(0, 640);
        let thumb_key = PdfRenderKey::thumb(0, 180);
        cache.insert(page_key, dummy_page(0, 200));
        cache.insert(thumb_key, dummy_page(0, 80));

        cache.clear_pages();
        assert!(!cache.contains(&page_key));
        assert!(cache.contains(&thumb_key));
        assert_eq!(cache.cached_bytes(), 80);
    }

    #[test]
    fn region_key_quantizes_and_clamps_uv_and_dimensions() {
        let key = PdfRegionKey::from_uv(2, [-0.2, 0.25, 0.75, 1.5], 4, 9999);
        assert_eq!(key.page_index, 2);
        assert_eq!(key.out_width, 16);
        assert_eq!(key.out_height, 2048);
        assert_eq!(key.region_uv(), [0.0, 0.25, 0.75, 1.0]);
    }

    #[test]
    fn export_pages_rejects_stale_generation_immediately() {
        let cache = PdfPageCache::spawn(1024);
        let rx = cache.request_export_pages(
            999,
            vec![PdfExportPageJob {
                page_index: 0,
                render_width: 640,
            }],
            Arc::new(AtomicBool::new(false)),
            2,
        );
        assert!(matches!(rx.recv(), Ok(Err(PdfError::InvalidDocument(_)))));
    }

    #[test]
    fn search_and_text_requests_ignore_stale_generation() {
        let cache = PdfPageCache::spawn(1024);
        assert_eq!(cache.request_search(999, "abc".to_string(), false), None);
        cache.request_text_pages(999, &[0, 1]);
        assert!(cache.get_cached_text(0).is_none());
        cache.cancel_search();
        assert!(!cache.has_pending_work());
    }
}
