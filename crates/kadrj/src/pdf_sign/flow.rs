//! Visual PDF signature workflow controller (`SignatureStore` cache, 1-click profile switching,
//! placement updates, and background `lopdf` embedding with `UndoSnapshot` `Ctrl+Z` support).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::Instant;

use iced::Task;
use iced::widget::image::Handle as ImageHandle;
use iced::widget::operation;
use kadrj_platform::{
    NotificationCategory, ResolvedLanguage, SignatureKind, SignatureProfile, SignatureStore,
    current_signing_timestamp,
};
use kadrj_resizer::fs_ops::{commit_temp_file, next_temp_path, save_bytes_atomic, to_fs_path};
use kadrj_resizer::{
    CryptoError, PdfCryptoSignRequest, PdfCryptoVisual, PdfEditError, PdfStampImage,
    PdfStampPlacement, PfxIdentity, VectorStampSpec, load_pfx_identity,
    sign_pdf_file_with_progress, stamp_pdf_file_with_progress, stamp_pdf_vector_file_with_progress,
};
use kadrj_ui::ToastTone;
use kadrj_viewer::{
    FolderWatcher, NormalizedStampRect, RgbaFrame, SignDragHandle, StampAspect, StampLabels,
    WatchPauseGuard, build_vector_stamp_spec, generate_signature_id, load_signature_png,
    prepare_image_signature_rgba, read_properties, render_stamp_rgba, save_signature_png,
    with_file_save_lock,
};
use rust_i18n::t;

use super::batch::{BatchSignMessage, BatchSignState};
use super::creator::{PdfSignCreatorMessage, PdfSignCreatorState};
use super::overlay::PdfPlacedStampOverlay;
use super::panel::pfx_password_input_id;
use crate::app::{KadrjApp, Message};
use crate::compress_flow::backup_path_to_trash;
use crate::notifications::ToastNotice;
use crate::progress::{ActiveProgress, ProgressKind};
use crate::undo_snapshot::{DiskReplaceUndo, UndoSnapshot, snapshot_original_for_undo_cancellable};

#[derive(Debug, Clone)]
pub struct PdfSignSaveResult {
    pub generation: u64,
    pub page_index: usize,
    pub target_path: PathBuf,
    pub in_place: bool,
    pub outcome: Result<u64, PdfEditError>,
    pub undo_snapshot: Option<UndoSnapshot>,
}

#[derive(Debug, Clone)]
pub enum PdfSignMessage {
    Close,
    OpenCreator,
    EditProfile(String),
    Creator(PdfSignCreatorMessage),
    SelectProfile(String),
    RequestDeleteProfile(String),
    CancelDeleteProfile,
    ConfirmDeleteProfile(String),
    ImportImageStart,
    ImportImagePicked(u64, Option<PathBuf>),
    ToggleImportRemoveWhiteBg,
    ExportProfileStart(String),
    ExportProfilePicked(u64, String, Option<PathBuf>),
    ImportProfileStart,
    ImportProfilePicked(u64, Option<PathBuf>),
    PlaceOnCurrentPage,
    ClearPlacement,
    SetWidthPercent(u8),
    SigningDateChanged(String),
    RefreshSigningDate,
    CommitInPlace,
    CommitSaveCopy,
    SaveCopyDialogPicked(u64, Option<PathBuf>),
    PfxPasswordChanged(String),
    PfxPasswordSubmit,
    PfxPasswordCancel,
    Batch(BatchSignMessage),
    SaveCompleted(PdfSignSaveResult),
}

#[derive(Debug, Clone)]
pub(super) enum PfxPasswordAction {
    Single(Option<PathBuf>),
    Batch,
}

#[derive(Debug, Clone)]
pub(crate) struct PfxPasswordPrompt {
    pub(crate) profile_id: String,
    pub(crate) profile_name: String,
    pub(crate) pfx_path: PathBuf,
    pub(super) action: PfxPasswordAction,
    pub(crate) input: String,
    pub(crate) wrong_password: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct PlacedSignature {
    pub(crate) page_index: usize,
    pub(crate) profile_id: String,
    pub(crate) rect: NormalizedStampRect,
}

pub(crate) struct PdfSignState {
    pub(crate) open: bool,
    store_loaded: bool,
    pub(crate) store: SignatureStore,
    pub(crate) active_profile_id: Option<String>,
    pub(crate) frames: HashMap<String, RgbaFrame>,
    pub(crate) facsimiles: HashMap<String, RgbaFrame>,
    pub(crate) handles: HashMap<String, ImageHandle>,
    pub(crate) signing_date_input: String,
    pub(crate) active_stamp_frame: Option<RgbaFrame>,
    pub(crate) active_stamp_handle: Option<ImageHandle>,
    pub(crate) placed: Option<PlacedSignature>,
    pub(crate) last_rect: Option<NormalizedStampRect>,
    pub(crate) creator: Option<PdfSignCreatorState>,
    pub(crate) pending_delete_id: Option<String>,
    pub(crate) import_remove_white_bg: bool,
    pub(crate) committing: bool,
    pub(crate) pfx_passwords: HashMap<String, String>,
    pub(crate) pfx_prompt: Option<PfxPasswordPrompt>,
    pub(crate) batch: BatchSignState,
    pub(crate) pending_open_on_load: bool,
    pub(crate) save_progress: Option<ActiveProgress>,
    pub(crate) dialog_generation: Option<u64>,
}

impl Default for PdfSignState {
    fn default() -> Self {
        Self {
            open: false,
            store_loaded: false,
            store: SignatureStore::empty_default(),
            active_profile_id: None,
            frames: HashMap::new(),
            facsimiles: HashMap::new(),
            handles: HashMap::new(),
            signing_date_input: String::new(),
            active_stamp_frame: None,
            active_stamp_handle: None,
            placed: None,
            last_rect: None,
            creator: None,
            pending_delete_id: None,
            import_remove_white_bg: true,
            committing: false,
            pfx_passwords: HashMap::new(),
            pfx_prompt: None,
            batch: BatchSignState::default(),
            pending_open_on_load: false,
            save_progress: None,
            dialog_generation: None,
        }
    }
}

impl PdfSignState {
    pub(crate) const fn is_busy(&self) -> bool {
        self.committing || self.dialog_generation.is_some()
    }

    pub(crate) fn close_panel(&mut self) {
        self.open = false;
        self.placed = None;
        self.signing_date_input.clear();
        self.active_stamp_frame = None;
        self.active_stamp_handle = None;
        self.creator = None;
        self.pfx_prompt = None;
        self.batch.open = false;
        self.pending_delete_id = None;
        self.dialog_generation = None;
    }

    pub(crate) fn cache_profile_frame(&mut self, id: &str, frame: RgbaFrame) {
        let handle = ImageHandle::from_rgba(frame.width, frame.height, frame.to_pixels_vec());
        self.frames.insert(id.to_string(), frame);
        self.handles.insert(id.to_string(), handle);
    }
}

pub(super) enum PdfSignVisualPayload {
    Vector(VectorStampSpec),
    Raster(PdfStampImage),
}

pub(super) enum PdfSignEngine {
    VisualOnly,
    Crypto {
        identity: Box<PfxIdentity>,
        flatten_stamp: bool,
    },
}

struct PdfSignBgJob {
    generation: u64,
    source_path: PathBuf,
    target_path: PathBuf,
    in_place: bool,
    placement: PdfStampPlacement,
    visual: PdfSignVisualPayload,
    engine: PdfSignEngine,
    backup_original_to_trash: bool,
    pause_guard: Option<WatchPauseGuard>,
    percent: Arc<AtomicU8>,
    cancel: Arc<AtomicBool>,
}

pub(super) fn suggest_signed_copy_name(source: &Path, suffix: &str) -> String {
    let stem = source.file_stem().map_or_else(
        || "document".to_string(),
        |s| s.to_string_lossy().into_owned(),
    );
    format!("{stem}{suffix}.pdf")
}

fn suggest_profile_bundle_name(profile_name: &str) -> String {
    let cleaned: String = profile_name
        .trim()
        .chars()
        .map(|ch| {
            if matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let stem = cleaned.trim_matches([' ', '.']);
    if stem.is_empty() {
        "signature.kadrj-sig.json".to_string()
    } else {
        format!("{stem}.kadrj-sig.json")
    }
}

pub(super) fn write_pdf_stamped_bytes(
    target: &Path,
    bytes: &[u8],
    backup_original_to_trash: bool,
    cancel: &AtomicBool,
) -> Result<u64, PdfEditError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(PdfEditError::Cancelled);
    }
    if backup_original_to_trash {
        let parent = target.parent().unwrap_or_else(|| Path::new(""));
        let tmp_path = next_temp_path(parent);
        let fs_tmp = to_fs_path(&tmp_path);
        if let Err(err) = fs::write(&fs_tmp, bytes) {
            let _ = fs::remove_file(&fs_tmp);
            return Err(PdfEditError::Io(err.to_string()));
        }
        if cancel.load(Ordering::Relaxed) {
            let _ = fs::remove_file(&fs_tmp);
            return Err(PdfEditError::Cancelled);
        }
        if let Err(err) = backup_path_to_trash(target) {
            let _ = fs::remove_file(&fs_tmp);
            return Err(PdfEditError::Io(err));
        }
        commit_temp_file(&tmp_path, target).map_err(|err| PdfEditError::Io(err.to_string()))?;
    } else {
        save_bytes_atomic(bytes, target).map_err(|err| PdfEditError::Io(err.to_string()))?;
    }
    Ok(bytes.len() as u64)
}

fn execute_pdf_sign_save_bg(bg: PdfSignBgJob) -> PdfSignSaveResult {
    let run = || {
        let undo = if bg.in_place {
            snapshot_original_for_undo_cancellable(&bg.source_path, &bg.cancel)
        } else {
            None
        };
        if bg.cancel.load(Ordering::Relaxed) {
            return (None, Err(PdfEditError::Cancelled));
        }
        let stamped_bytes = match &bg.engine {
            PdfSignEngine::Crypto {
                identity,
                flatten_stamp,
            } => {
                let visual = match &bg.visual {
                    PdfSignVisualPayload::Vector(spec) => PdfCryptoVisual::Vector(spec),
                    PdfSignVisualPayload::Raster(img) => PdfCryptoVisual::Raster(img),
                };
                let req = PdfCryptoSignRequest {
                    identity,
                    placement: bg.placement,
                    visual,
                    flatten_stamp: *flatten_stamp,
                    signing_time_local: None,
                    reason: None,
                    location: None,
                };
                sign_pdf_file_with_progress(&bg.source_path, &req, &bg.cancel, |pct| {
                    let scaled = (u16::from(pct) * 80 / 100) as u8;
                    bg.percent.store(scaled.min(80), Ordering::Relaxed);
                })
                .map(|out| out.bytes)
            }
            PdfSignEngine::VisualOnly => match &bg.visual {
                PdfSignVisualPayload::Vector(spec) => stamp_pdf_vector_file_with_progress(
                    &bg.source_path,
                    &[(bg.placement, spec)],
                    &bg.cancel,
                    |pct| {
                        let scaled = (u16::from(pct) * 80 / 100) as u8;
                        bg.percent.store(scaled.min(80), Ordering::Relaxed);
                    },
                )
                .map(|out| out.bytes),
                PdfSignVisualPayload::Raster(img) => stamp_pdf_file_with_progress(
                    &bg.source_path,
                    &[(bg.placement, img)],
                    &bg.cancel,
                    |pct| {
                        let scaled = (u16::from(pct) * 80 / 100) as u8;
                        bg.percent.store(scaled.min(80), Ordering::Relaxed);
                    },
                )
                .map(|out| out.bytes),
            },
        };
        match stamped_bytes {
            Ok(bytes) => {
                let write_res = write_pdf_stamped_bytes(
                    &bg.target_path,
                    &bytes,
                    bg.in_place && bg.backup_original_to_trash,
                    &bg.cancel,
                );
                if write_res.is_ok() {
                    bg.percent.store(100, Ordering::Relaxed);
                }
                (undo, write_res)
            }
            Err(err) => (None, Err(err)),
        }
    };
    let (undo_snapshot, outcome) = if bg.in_place {
        with_file_save_lock(&bg.target_path, run)
    } else {
        run()
    };
    drop(bg.pause_guard);
    PdfSignSaveResult {
        generation: bg.generation,
        page_index: bg.placement.page_index,
        target_path: bg.target_path,
        in_place: bg.in_place,
        outcome,
        undo_snapshot,
    }
}

impl KadrjApp {
    pub(crate) const fn is_pdf_sign_open(&self) -> bool {
        self.pdf_sign.open
    }

    pub(crate) fn active_profile_uses_signing_date(&self) -> bool {
        self.pdf_sign
            .active_profile_id
            .as_deref()
            .and_then(|id| self.pdf_sign.store.get(id))
            .and_then(|p| p.stamp.as_ref())
            .is_some_and(|s| s.include_signed_date)
    }

    pub(crate) fn active_profile_has_pfx(&self) -> bool {
        self.pdf_sign
            .active_profile_id
            .as_deref()
            .and_then(|id| self.pdf_sign.store.get(id))
            .is_some_and(|p| p.pfx_path.is_some())
    }

    fn active_frame_for_profile(&self, profile_id: &str) -> Option<&RgbaFrame> {
        if self.pdf_sign.active_profile_id.as_deref() == Some(profile_id)
            && let Some(dynamic) = self.pdf_sign.active_stamp_frame.as_ref()
        {
            return Some(dynamic);
        }
        self.pdf_sign.frames.get(profile_id)
    }

    pub(crate) fn active_pdf_stamp_overlay(&self) -> Option<PdfPlacedStampOverlay<'_>> {
        if !self.pdf_sign.open {
            return None;
        }
        let placed = self.pdf_sign.placed.as_ref()?;
        let handle = if self.pdf_sign.active_profile_id.as_deref()
            == Some(placed.profile_id.as_str())
            && let Some(dynamic) = self.pdf_sign.active_stamp_handle.as_ref()
        {
            dynamic
        } else {
            self.pdf_sign.handles.get(&placed.profile_id)?
        };
        Some(PdfPlacedStampOverlay {
            page_index: placed.page_index,
            rect: placed.rect,
            handle,
        })
    }

    pub(crate) fn stamp_aspect_for(
        &self,
        page_index: usize,
        profile_id: &str,
    ) -> Option<StampAspect> {
        let metric = self.pdf_info.as_ref()?.pages.get(page_index).copied()?;
        let frame = self.active_frame_for_profile(profile_id)?;
        Some(StampAspect::new(
            metric.width_pt,
            metric.height_pt,
            frame.width,
            frame.height,
        ))
    }

    fn ensure_signature_store_loaded(&mut self) {
        if self.pdf_sign.store_loaded {
            return;
        }
        self.pdf_sign.store = SignatureStore::load_default();
        self.pdf_sign.frames.clear();
        self.pdf_sign.facsimiles.clear();
        self.pdf_sign.handles.clear();
        let items: Vec<(String, PathBuf, Option<PathBuf>)> = self
            .pdf_sign
            .store
            .profiles()
            .iter()
            .map(|p| {
                (
                    p.id.clone(),
                    self.pdf_sign.store.profile_image_path(p),
                    self.pdf_sign.store.profile_facsimile_path(p),
                )
            })
            .collect();
        for (id, img_path, fac_path) in items {
            if let Ok(frame) = load_signature_png(&img_path) {
                self.pdf_sign.cache_profile_frame(&id, frame);
            }
            if let Some(path) = fac_path
                && let Ok(fac_frame) = load_signature_png(&path)
            {
                self.pdf_sign.facsimiles.insert(id, fac_frame);
            }
        }
        self.pdf_sign.store_loaded = true;
    }

    fn resolve_initial_sign_profile(&self) -> Option<String> {
        if let Some(last) = self.config.signatures.last_profile_id.as_deref()
            && self.pdf_sign.store.get(last).is_some()
        {
            return Some(last.to_string());
        }
        self.pdf_sign.store.profiles().first().map(|p| p.id.clone())
    }

    fn refresh_active_dynamic_stamp(&mut self, reset_timestamp: bool) {
        let Some(profile_id) = self.pdf_sign.active_profile_id.clone() else {
            self.pdf_sign.active_stamp_frame = None;
            self.pdf_sign.active_stamp_handle = None;
            self.pdf_sign.signing_date_input.clear();
            return;
        };
        let Some(mut fields) = self
            .pdf_sign
            .store
            .get(&profile_id)
            .and_then(|p| p.stamp.clone())
            .filter(|s| s.include_signed_date)
        else {
            self.pdf_sign.active_stamp_frame = None;
            self.pdf_sign.active_stamp_handle = None;
            self.pdf_sign.signing_date_input.clear();
            return;
        };
        if reset_timestamp {
            self.pdf_sign.signing_date_input = current_signing_timestamp();
        }
        fields
            .signed_date
            .clone_from(&self.pdf_sign.signing_date_input);
        let labels = match self.config.resolved_language() {
            ResolvedLanguage::Ru => StampLabels::RU,
            ResolvedLanguage::En => StampLabels::EN,
        };
        let facsimile = self.pdf_sign.facsimiles.get(&profile_id);
        if let Ok(frame) = render_stamp_rgba(&fields, labels, facsimile) {
            let handle = ImageHandle::from_rgba(frame.width, frame.height, frame.to_pixels_vec());
            self.pdf_sign.active_stamp_frame = Some(frame);
            self.pdf_sign.active_stamp_handle = Some(handle);
        }
    }

    fn sync_placed_rect_aspect(&mut self) {
        if let Some(placed) = self.pdf_sign.placed.as_ref()
            && let Some(aspect) = self.stamp_aspect_for(placed.page_index, &placed.profile_id)
        {
            let next = placed.rect.transfer_to_page(aspect);
            if let Some(slot) = self.pdf_sign.placed.as_mut() {
                slot.rect = next;
            }
        }
    }

    pub(crate) fn place_signature_for_profile(&mut self, profile_id: &str, page_index: usize) {
        if self.pdf_sign.active_profile_id.as_deref() == Some(profile_id) {
            self.refresh_active_dynamic_stamp(true);
        }
        let Some(aspect) = self.stamp_aspect_for(page_index, profile_id) else {
            return;
        };
        let width_ratio = self
            .pdf_sign
            .store
            .get(profile_id)
            .map_or(self.config.signatures.default_width_ratio, |p| {
                p.default_width_ratio
            });
        let rect = if let Some(prev) = self.pdf_sign.placed.as_ref() {
            prev.rect.transfer_to_page(aspect)
        } else if self.config.signatures.remember_last_position
            && let Some(saved) = self.pdf_sign.last_rect
        {
            saved.transfer_to_page(aspect)
        } else {
            NormalizedStampRect::centered_at(0.74, 0.84, width_ratio, aspect)
        };
        self.pdf_sign.placed = Some(PlacedSignature {
            page_index,
            profile_id: profile_id.to_string(),
            rect,
        });
    }

    pub(crate) fn open_pdf_sign_panel(&mut self) -> Task<Message> {
        if !self.is_pdf_active() || self.is_non_rotate_save_busy() || self.pdf_info.is_none() {
            return Task::none();
        }
        self.close_all_menus_and_popovers();
        self.compress.close_panel();
        self.pdf_tools.clear_selection();
        self.pdf_tools.text_tool_active = false;
        self.ensure_signature_store_loaded();
        self.pdf_sign.open = true;
        if self.pdf_sign.active_profile_id.is_none()
            || self
                .pdf_sign
                .active_profile_id
                .as_deref()
                .is_none_or(|id| self.pdf_sign.store.get(id).is_none())
        {
            self.pdf_sign.active_profile_id = self.resolve_initial_sign_profile();
        }
        if let Some(active_id) = self.pdf_sign.active_profile_id.clone() {
            self.place_signature_for_profile(&active_id, self.current_page);
        }
        Task::none()
    }

    pub(crate) fn toggle_pdf_sign_panel(&mut self) -> Task<Message> {
        if self.pdf_sign.open {
            self.pdf_sign.close_panel();
            Task::none()
        } else {
            self.open_pdf_sign_panel()
        }
    }

    pub(crate) fn handle_pdf_sign_escape(&mut self) {
        if self.pdf_sign.pfx_prompt.take().is_some() {
            return;
        }
        if self.pdf_sign.batch.open {
            self.pdf_sign.batch.open = false;
            return;
        }
        if self.pdf_sign.creator.take().is_some() {
            return;
        }
        if self.pdf_sign.pending_delete_id.take().is_some() {
            return;
        }
        if self.pdf_sign.placed.take().is_none() {
            self.pdf_sign.close_panel();
        }
    }

    pub(crate) fn handle_pdf_stamp_place_at(
        &mut self,
        page_index: usize,
        center_u: f32,
        center_v: f32,
    ) {
        if !self.pdf_sign.open || self.pdf_sign.is_busy() {
            return;
        }
        let Some(profile_id) = self.pdf_sign.active_profile_id.clone() else {
            return;
        };
        let Some(aspect) = self.stamp_aspect_for(page_index, &profile_id) else {
            return;
        };
        let width_ratio = self
            .pdf_sign
            .placed
            .as_ref()
            .map(|p| p.rect.width)
            .or_else(|| {
                self.config
                    .signatures
                    .remember_last_position
                    .then(|| self.pdf_sign.last_rect.map(|r| r.width))
                    .flatten()
            })
            .or_else(|| {
                self.pdf_sign
                    .store
                    .get(&profile_id)
                    .map(|p| p.default_width_ratio)
            })
            .unwrap_or(self.config.signatures.default_width_ratio);
        let rect = NormalizedStampRect::centered_at(center_u, center_v, width_ratio, aspect);
        self.pdf_sign.placed = Some(PlacedSignature {
            page_index,
            profile_id,
            rect,
        });
        if self.config.signatures.remember_last_position {
            self.pdf_sign.last_rect = Some(rect);
        }
    }

    pub(crate) fn handle_pdf_stamp_drag_update(
        &mut self,
        page_index: usize,
        handle: SignDragHandle,
        start_uv: (f32, f32),
        current_uv: (f32, f32),
        orig_rect: NormalizedStampRect,
    ) {
        if !self.pdf_sign.open || self.pdf_sign.is_busy() {
            return;
        }
        let Some(profile_id) = self
            .pdf_sign
            .placed
            .as_ref()
            .filter(|p| p.page_index == page_index)
            .map(|p| p.profile_id.clone())
        else {
            return;
        };
        let next = if handle == SignDragHandle::Move {
            orig_rect.moved_by(current_uv.0 - start_uv.0, current_uv.1 - start_uv.1)
        } else if let Some(aspect) = self.stamp_aspect_for(page_index, &profile_id) {
            orig_rect.resized_by_corner(handle, current_uv.0, current_uv.1, aspect)
        } else {
            return;
        };
        if let Some(placed) = self.pdf_sign.placed.as_mut() {
            placed.rect = next;
        }
    }

    pub(crate) fn handle_pdf_stamp_drag_end(&mut self) {
        if self.config.signatures.remember_last_position
            && let Some(placed) = self.pdf_sign.placed.as_ref()
        {
            self.pdf_sign.last_rect = Some(placed.rect);
        }
    }

    fn start_import_signature_image(&mut self) -> Task<Message> {
        if self.pdf_sign.is_busy() {
            return Task::none();
        }
        let generation = self.media_generation;
        self.pdf_sign.dialog_generation = Some(generation);
        Task::perform(
            async move {
                rfd::AsyncFileDialog::new()
                    .add_filter("Images", &["png", "jpg", "jpeg", "webp", "bmp"])
                    .pick_file()
                    .await
                    .map(|handle| handle.path().to_path_buf())
            },
            move |picked| Message::PdfSign(PdfSignMessage::ImportImagePicked(generation, picked)),
        )
    }

    fn handle_import_signature_picked(&mut self, generation: u64, picked: Option<PathBuf>) {
        if self.pdf_sign.dialog_generation == Some(generation) {
            self.pdf_sign.dialog_generation = None;
        }
        let Some(src_path) = picked else {
            return;
        };
        let frame =
            match prepare_image_signature_rgba(&src_path, self.pdf_sign.import_remove_white_bg) {
                Ok(rgba) => rgba,
                Err(err) => {
                    self.show_toast(
                        ToastTone::Warning,
                        t!("sign.import_failed"),
                        Some(err.to_string()),
                    );
                    return;
                }
            };
        let id = generate_signature_id();
        let image_file = format!("{id}.png");
        let name = src_path
            .file_stem()
            .map_or_else(|| id.clone(), |s| s.to_string_lossy().into_owned());
        let profile = SignatureProfile {
            id: id.clone(),
            name,
            kind: SignatureKind::Image,
            image_file,
            facsimile_file: None,
            default_width_ratio: self.config.signatures.default_width_ratio,
            stamp: None,
            pfx_path: None,
        };
        let dest_png = self.pdf_sign.store.profile_image_path(&profile);
        if let Err(err) = save_signature_png(&dest_png, &frame)
            .map_err(|e| e.to_string())
            .and_then(|()| {
                self.pdf_sign
                    .store
                    .upsert(profile)
                    .map_err(|e| e.to_string())
            })
        {
            self.show_toast(ToastTone::Danger, t!("edit.save_failed"), Some(err));
            return;
        }
        self.pdf_sign.cache_profile_frame(&id, frame);
        self.pdf_sign.active_profile_id = Some(id.clone());
        self.config.signatures.last_profile_id = Some(id.clone());
        self.persist();
        self.place_signature_for_profile(&id, self.current_page);
    }

    fn start_export_signature_profile(&mut self, profile_id: String) -> Task<Message> {
        if self.pdf_sign.is_busy() {
            return Task::none();
        }
        let Some(profile) = self.pdf_sign.store.get(&profile_id) else {
            return Task::none();
        };
        let generation = self.media_generation;
        self.pdf_sign.dialog_generation = Some(generation);
        let suggested = suggest_profile_bundle_name(&profile.name);
        Task::perform(
            async move {
                rfd::AsyncFileDialog::new()
                    .add_filter("KadrJ Signature", &["json"])
                    .set_file_name(suggested)
                    .save_file()
                    .await
                    .map(|handle| handle.path().to_path_buf())
            },
            move |picked| {
                Message::PdfSign(PdfSignMessage::ExportProfilePicked(
                    generation, profile_id, picked,
                ))
            },
        )
    }

    fn handle_export_signature_profile_picked(
        &mut self,
        generation: u64,
        profile_id: &str,
        picked: Option<PathBuf>,
    ) {
        if self.pdf_sign.dialog_generation == Some(generation) {
            self.pdf_sign.dialog_generation = None;
        }
        let Some(dest_path) = picked else {
            return;
        };
        match self
            .pdf_sign
            .store
            .export_profile_bundle(profile_id, &dest_path)
        {
            Ok(()) => {
                let file_name = dest_path
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                self.notify_toast(
                    ToastNotice::new(
                        NotificationCategory::Editing,
                        ToastTone::Success,
                        t!("sign.profile_exported_toast"),
                    )
                    .with_body(file_name),
                );
            }
            Err(err) => {
                self.notify_toast(
                    ToastNotice::new(
                        NotificationCategory::Alerts,
                        ToastTone::Danger,
                        t!("edit.save_failed"),
                    )
                    .with_body(err.to_string()),
                );
            }
        }
    }

    fn start_import_signature_profile(&mut self) -> Task<Message> {
        if self.pdf_sign.is_busy() {
            return Task::none();
        }
        let generation = self.media_generation;
        self.pdf_sign.dialog_generation = Some(generation);
        Task::perform(
            async move {
                rfd::AsyncFileDialog::new()
                    .add_filter("KadrJ Signature", &["json"])
                    .pick_file()
                    .await
                    .map(|handle| handle.path().to_path_buf())
            },
            move |picked| Message::PdfSign(PdfSignMessage::ImportProfilePicked(generation, picked)),
        )
    }

    fn handle_import_signature_profile_picked(&mut self, generation: u64, picked: Option<PathBuf>) {
        if self.pdf_sign.dialog_generation == Some(generation) {
            self.pdf_sign.dialog_generation = None;
        }
        let Some(src_path) = picked else {
            return;
        };
        let new_id = generate_signature_id();
        let profile = match self.pdf_sign.store.import_profile_bundle(&src_path, new_id) {
            Ok(imported) => imported,
            Err(err) => {
                self.notify_toast(
                    ToastNotice::new(
                        NotificationCategory::Editing,
                        ToastTone::Warning,
                        t!("sign.import_profile_failed"),
                    )
                    .with_body(err.to_string()),
                );
                return;
            }
        };
        let img_path = self.pdf_sign.store.profile_image_path(&profile);
        let Ok(frame) = load_signature_png(&img_path) else {
            let _ = self.pdf_sign.store.remove(&profile.id);
            self.notify_toast(ToastNotice::new(
                NotificationCategory::Editing,
                ToastTone::Warning,
                t!("sign.import_profile_failed"),
            ));
            return;
        };
        if let Some(fac_path) = self.pdf_sign.store.profile_facsimile_path(&profile)
            && let Ok(fac_frame) = load_signature_png(&fac_path)
        {
            self.pdf_sign
                .facsimiles
                .insert(profile.id.clone(), fac_frame);
        }
        let id = profile.id.clone();
        self.pdf_sign.cache_profile_frame(&id, frame);
        self.pdf_sign.active_profile_id = Some(id.clone());
        self.config.signatures.last_profile_id = Some(id.clone());
        self.persist();
        self.place_signature_for_profile(&id, self.current_page);
        self.notify_toast(
            ToastNotice::new(
                NotificationCategory::Editing,
                ToastTone::Success,
                t!("sign.profile_imported_toast"),
            )
            .with_body(profile.name),
        );
    }

    fn start_save_copy_dialog(&mut self) -> Task<Message> {
        if self.pdf_sign.is_busy() || self.pdf_sign.placed.is_none() {
            return Task::none();
        }
        let Some(source) = self.active_path.as_deref() else {
            return Task::none();
        };
        let generation = self.media_generation;
        self.pdf_sign.dialog_generation = Some(generation);
        let start_dir = source.parent().map(Path::to_path_buf);
        let lang = self.config.resolved_language();
        let suffix = self.config.signatures.effective_copy_suffix(lang);
        let suggested = suggest_signed_copy_name(source, suffix);
        Task::perform(
            async move {
                let mut dialog = rfd::AsyncFileDialog::new()
                    .add_filter("PDF", &["pdf"])
                    .set_file_name(suggested);
                if let Some(dir) = start_dir {
                    dialog = dialog.set_directory(dir);
                }
                dialog
                    .save_file()
                    .await
                    .map(|handle| handle.path().to_path_buf())
            },
            move |picked| {
                Message::PdfSign(PdfSignMessage::SaveCopyDialogPicked(generation, picked))
            },
        )
    }

    pub(crate) fn commit_pdf_sign_default(&mut self) -> Task<Message> {
        if self.config.signatures.auto_save_on_place {
            self.spawn_pdf_sign_save(None)
        } else {
            self.start_save_copy_dialog()
        }
    }

    pub(super) fn resolve_pfx_for_profile(
        &mut self,
        profile: &SignatureProfile,
        action: PfxPasswordAction,
    ) -> Result<Option<PfxIdentity>, Task<Message>> {
        let Some(pfx_path) = self.pdf_sign.store.profile_pfx_path(profile) else {
            return Ok(None);
        };
        let pfx_bytes = match fs::read(&pfx_path) {
            Ok(bytes) => bytes,
            Err(err) => {
                self.notify_toast(
                    ToastNotice::new(
                        NotificationCategory::Alerts,
                        ToastTone::Danger,
                        t!("sign.pfx_missing_error"),
                    )
                    .with_body(err.to_string()),
                );
                return Err(Task::none());
            }
        };
        if let Some(cached_pw) = self.pdf_sign.pfx_passwords.get(&profile.id).cloned() {
            match load_pfx_identity(&pfx_bytes, &cached_pw) {
                Ok(identity) => return Ok(Some(identity)),
                Err(CryptoError::WrongPassword) => {
                    self.pdf_sign.pfx_passwords.remove(&profile.id);
                }
                Err(err) => {
                    self.notify_toast(
                        ToastNotice::new(
                            NotificationCategory::Alerts,
                            ToastTone::Danger,
                            t!("edit.save_failed"),
                        )
                        .with_body(err.to_string()),
                    );
                    return Err(Task::none());
                }
            }
        }
        match load_pfx_identity(&pfx_bytes, "") {
            Ok(identity) => {
                self.pdf_sign
                    .pfx_passwords
                    .insert(profile.id.clone(), String::new());
                Ok(Some(identity))
            }
            Err(CryptoError::WrongPassword) => {
                self.pdf_sign.pfx_prompt = Some(PfxPasswordPrompt {
                    profile_id: profile.id.clone(),
                    profile_name: profile.name.clone(),
                    pfx_path,
                    action,
                    input: String::new(),
                    wrong_password: false,
                });
                Err(operation::focus(pfx_password_input_id()))
            }
            Err(err) => {
                self.notify_toast(
                    ToastNotice::new(
                        NotificationCategory::Alerts,
                        ToastTone::Danger,
                        t!("edit.save_failed"),
                    )
                    .with_body(err.to_string()),
                );
                Err(Task::none())
            }
        }
    }

    pub(crate) fn submit_pfx_password_prompt(&mut self) -> Task<Message> {
        let Some(prompt) = self.pdf_sign.pfx_prompt.as_ref() else {
            return Task::none();
        };
        if prompt.input.is_empty() {
            return Task::none();
        }
        let profile_id = prompt.profile_id.clone();
        let pfx_path = prompt.pfx_path.clone();
        let password = prompt.input.clone();
        let action = prompt.action.clone();
        let pfx_bytes = match fs::read(&pfx_path) {
            Ok(bytes) => bytes,
            Err(err) => {
                self.pdf_sign.pfx_prompt = None;
                self.notify_toast(
                    ToastNotice::new(
                        NotificationCategory::Alerts,
                        ToastTone::Danger,
                        t!("sign.pfx_missing_error"),
                    )
                    .with_body(err.to_string()),
                );
                return Task::none();
            }
        };
        match load_pfx_identity(&pfx_bytes, &password) {
            Ok(identity) => {
                self.pdf_sign.pfx_passwords.insert(profile_id, password);
                self.pdf_sign.pfx_prompt = None;
                match action {
                    PfxPasswordAction::Single(copy_target) => {
                        self.spawn_pdf_sign_bg_job(copy_target, Some(identity))
                    }
                    PfxPasswordAction::Batch => self.spawn_batch_sign_bg_job(Some(identity)),
                }
            }
            Err(CryptoError::WrongPassword) => {
                if let Some(slot) = self.pdf_sign.pfx_prompt.as_mut() {
                    slot.wrong_password = true;
                    slot.input.clear();
                }
                operation::focus(pfx_password_input_id())
            }
            Err(err) => {
                self.pdf_sign.pfx_prompt = None;
                self.notify_toast(
                    ToastNotice::new(
                        NotificationCategory::Alerts,
                        ToastTone::Danger,
                        t!("edit.save_failed"),
                    )
                    .with_body(err.to_string()),
                );
                Task::none()
            }
        }
    }

    pub(super) fn build_sign_visual_payload(
        &mut self,
        profile: &SignatureProfile,
        is_crypto: bool,
    ) -> Option<PdfSignVisualPayload> {
        if let Some(mut fields) = profile.stamp.clone() {
            if fields.include_signed_date {
                if is_crypto {
                    let now_stamp = current_signing_timestamp();
                    self.pdf_sign.signing_date_input.clone_from(&now_stamp);
                    fields.signed_date = now_stamp;
                } else if self.pdf_sign.signing_date_input.trim().is_empty() {
                    fields.signed_date = current_signing_timestamp();
                } else {
                    fields
                        .signed_date
                        .clone_from(&self.pdf_sign.signing_date_input);
                }
            }
            let labels = match self.config.resolved_language() {
                ResolvedLanguage::Ru => StampLabels::RU,
                ResolvedLanguage::En => StampLabels::EN,
            };
            let facsimile = self.pdf_sign.facsimiles.get(&profile.id);
            let spec = build_vector_stamp_spec(&fields, labels, facsimile);
            return Some(PdfSignVisualPayload::Vector(spec));
        }
        let frame = self.active_frame_for_profile(&profile.id)?;
        let img = PdfStampImage::new(frame.width, frame.height, frame.to_pixels_vec()).ok()?;
        Some(PdfSignVisualPayload::Raster(img))
    }

    fn spawn_pdf_sign_save(&mut self, copy_target: Option<PathBuf>) -> Task<Message> {
        if self.pdf_sign.is_busy() {
            return Task::none();
        }
        let (Some(source_path), Some(placed)) =
            (self.active_path.clone(), self.pdf_sign.placed.clone())
        else {
            return Task::none();
        };
        if self.session_pdf_password(&source_path).is_some() {
            self.notify_toast(ToastNotice::new(
                NotificationCategory::Editing,
                ToastTone::Info,
                t!("sign.blocked_pdf_encrypted"),
            ));
            return Task::none();
        }
        let Some(profile) = self.pdf_sign.store.get(&placed.profile_id).cloned() else {
            return Task::none();
        };
        match self.resolve_pfx_for_profile(&profile, PfxPasswordAction::Single(copy_target.clone()))
        {
            Ok(identity) => self.spawn_pdf_sign_bg_job(copy_target, identity),
            Err(task) => task,
        }
    }

    fn spawn_pdf_sign_bg_job(
        &mut self,
        copy_target: Option<PathBuf>,
        identity: Option<PfxIdentity>,
    ) -> Task<Message> {
        if self.pdf_sign.is_busy() {
            return Task::none();
        }
        let (Some(source_path), Some(placed)) =
            (self.active_path.clone(), self.pdf_sign.placed.clone())
        else {
            return Task::none();
        };
        let Some(profile) = self.pdf_sign.store.get(&placed.profile_id).cloned() else {
            return Task::none();
        };
        let Some(visual) = self.build_sign_visual_payload(&profile, identity.is_some()) else {
            return Task::none();
        };
        let in_place = copy_target.is_none();
        let target_path = copy_target.unwrap_or_else(|| source_path.clone());
        let generation = self.media_generation;
        let pause_guard = in_place
            .then(|| self.watcher.as_ref().map(FolderWatcher::pause))
            .flatten();
        if in_place {
            self.edit.last_self_saved = Some((target_path.clone(), Instant::now()));
            self.pdf_cache.close_document();
        }
        let progress = ActiveProgress::start(ProgressKind::Signing);
        let percent = Arc::clone(&progress.percent);
        let cancel = Arc::clone(&progress.cancel_flag);
        self.pdf_sign.committing = true;
        self.pdf_sign.save_progress = Some(progress);
        let engine = identity.map_or(PdfSignEngine::VisualOnly, |pfx_id| PdfSignEngine::Crypto {
            identity: Box::new(pfx_id),
            flatten_stamp: self.config.signatures.flatten_crypto_stamp,
        });

        let bg = PdfSignBgJob {
            generation,
            source_path,
            target_path,
            in_place,
            placement: placed.rect.to_pdf_placement(placed.page_index),
            visual,
            engine,
            backup_original_to_trash: self.config.viewer.backup_original_to_trash,
            pause_guard,
            percent,
            cancel,
        };
        Task::perform(async move { execute_pdf_sign_save_bg(bg) }, |res| {
            Message::PdfSign(PdfSignMessage::SaveCompleted(res))
        })
    }

    fn handle_pdf_sign_save_completed(&mut self, result: PdfSignSaveResult) -> Task<Message> {
        self.pdf_sign.committing = false;
        self.pdf_sign.save_progress = None;
        if result.generation != self.media_generation {
            if result.in_place && result.outcome.is_ok() {
                self.edit.last_self_saved = Some((result.target_path.clone(), Instant::now()));
                if let Some(snapshot) = result.undo_snapshot {
                    self.compress.push_disk_undo(DiskReplaceUndo {
                        active_path: result.target_path.clone(),
                        original_path: result.target_path.clone(),
                        snapshot,
                        replaced_in_place: true,
                    });
                }
            }
            return Task::none();
        }
        match result.outcome {
            Ok(_) => {
                if let Some(placed) = self.pdf_sign.placed.take()
                    && self.config.signatures.remember_last_position
                {
                    self.pdf_sign.last_rect = Some(placed.rect);
                }
                if !result.in_place {
                    self.notify_toast(
                        ToastNotice::new(
                            NotificationCategory::Editing,
                            ToastTone::Success,
                            t!("sign.copy_saved_toast"),
                        )
                        .with_body(
                            result
                                .target_path
                                .file_name()
                                .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
                        ),
                    );
                    return Task::none();
                }
                self.edit.last_self_saved = Some((result.target_path.clone(), Instant::now()));
                if let Some(snapshot) = result.undo_snapshot {
                    self.compress.push_disk_undo(DiskReplaceUndo {
                        active_path: result.target_path.clone(),
                        original_path: result.target_path.clone(),
                        snapshot,
                        replaced_in_place: true,
                    });
                }
                self.pdf_rendered_widths.remove(&result.page_index);
                self.pdf_rendered_sizes.remove(&result.page_index);
                self.pdf_allocating
                    .retain(|key| key.page_index != result.page_index);
                self.pdf_regions.remove(&result.page_index);
                self.pdf_region_allocs.remove(&result.page_index);
                self.pdf_thumbs.remove(&result.page_index);
                self.pdf_last_request.clear();
                self.pdf_last_region_request.clear();
                self.pdf_tools.invalidate_page(result.page_index);
                if result.page_index == 0 {
                    self.file_thumbs.remove(&result.target_path);
                }
                self.reopen_pdf_handle_silently();
                self.notify_toast(
                    ToastNotice::new(
                        NotificationCategory::Editing,
                        ToastTone::Success,
                        t!("sign.applied_toast"),
                    )
                    .with_body(t!("sign.undo_hint")),
                );
                let props_path = result.target_path;
                let generation = result.generation;
                Task::perform(
                    async move { read_properties(&props_path).ok() },
                    move |props| Message::PropertiesLoaded { generation, props },
                )
            }
            Err(err) => {
                if result.in_place {
                    self.reopen_pdf_handle_silently();
                }
                if err == PdfEditError::Encrypted {
                    self.notify_toast(ToastNotice::new(
                        NotificationCategory::Editing,
                        ToastTone::Info,
                        t!("sign.blocked_pdf_encrypted"),
                    ));
                } else if err != PdfEditError::Cancelled {
                    self.notify_toast(
                        ToastNotice::new(
                            NotificationCategory::Alerts,
                            ToastTone::Danger,
                            t!("edit.save_failed"),
                        )
                        .with_body(err.to_string())
                        .background(),
                    );
                }
                Task::none()
            }
        }
    }

    fn delete_signature_profile(&mut self, id: &str) {
        self.pdf_sign.pending_delete_id = None;
        if self.pdf_sign.store.remove(id).is_ok() {
            self.pdf_sign.frames.remove(id);
            self.pdf_sign.facsimiles.remove(id);
            self.pdf_sign.handles.remove(id);
            self.pdf_sign.pfx_passwords.remove(id);
            if self
                .pdf_sign
                .pfx_prompt
                .as_ref()
                .is_some_and(|p| p.profile_id == id)
            {
                self.pdf_sign.pfx_prompt = None;
            }
            if self
                .pdf_sign
                .placed
                .as_ref()
                .is_some_and(|p| p.profile_id == id)
            {
                self.pdf_sign.placed = None;
            }
            if self.pdf_sign.active_profile_id.as_deref() == Some(id) {
                self.pdf_sign.active_profile_id = self.resolve_initial_sign_profile();
                self.refresh_active_dynamic_stamp(true);
            }
            if self.config.signatures.last_profile_id.as_deref() == Some(id) {
                self.config.signatures.last_profile_id = self.pdf_sign.active_profile_id.clone();
                self.persist();
            }
        }
    }

    fn select_signature_profile(&mut self, id: &str) {
        self.pdf_sign.pending_delete_id = None;
        if self.pdf_sign.store.get(id).is_some() {
            self.pdf_sign.active_profile_id = Some(id.to_string());
            self.config.signatures.last_profile_id = Some(id.to_string());
            self.persist();
            let page = self
                .pdf_sign
                .placed
                .as_ref()
                .map_or(self.current_page, |p| p.page_index);
            self.place_signature_for_profile(id, page);
        }
    }

    fn set_placed_signature_width_percent(&mut self, pct: u8) {
        if let Some(placed) = self.pdf_sign.placed.as_ref()
            && let Some(aspect) = self.stamp_aspect_for(placed.page_index, &placed.profile_id)
        {
            let width_ratio = f32::from(pct.clamp(6, 85)) / 100.0;
            let center_u = placed.rect.left + placed.rect.width * 0.5;
            let center_v = placed.rect.top + placed.rect.height * 0.5;
            let next = NormalizedStampRect::centered_at(center_u, center_v, width_ratio, aspect);
            if let Some(slot) = self.pdf_sign.placed.as_mut() {
                slot.rect = next;
            }
        }
    }

    pub(crate) fn handle_pdf_sign_message(&mut self, msg: PdfSignMessage) -> Task<Message> {
        match msg {
            PdfSignMessage::Close => {
                self.pdf_sign.close_panel();
                Task::none()
            }
            PdfSignMessage::OpenCreator => {
                self.pdf_sign.pending_delete_id = None;
                self.open_pdf_sign_creator();
                Task::none()
            }
            PdfSignMessage::EditProfile(id) => {
                self.pdf_sign.pending_delete_id = None;
                self.open_pdf_sign_editor(&id);
                Task::none()
            }
            PdfSignMessage::Creator(creator_msg) => {
                self.handle_pdf_sign_creator_message(creator_msg)
            }
            PdfSignMessage::SelectProfile(id) => {
                self.select_signature_profile(&id);
                Task::none()
            }
            PdfSignMessage::RequestDeleteProfile(id) => {
                self.pdf_sign.pending_delete_id = Some(id);
                Task::none()
            }
            PdfSignMessage::CancelDeleteProfile => {
                self.pdf_sign.pending_delete_id = None;
                Task::none()
            }
            PdfSignMessage::ConfirmDeleteProfile(id) => {
                self.delete_signature_profile(&id);
                Task::none()
            }
            PdfSignMessage::ImportImageStart => self.start_import_signature_image(),
            PdfSignMessage::ImportImagePicked(gen_id, picked) => {
                self.handle_import_signature_picked(gen_id, picked);
                Task::none()
            }
            PdfSignMessage::ToggleImportRemoveWhiteBg => {
                self.pdf_sign.import_remove_white_bg = !self.pdf_sign.import_remove_white_bg;
                Task::none()
            }
            PdfSignMessage::ExportProfileStart(id) => self.start_export_signature_profile(id),
            PdfSignMessage::ExportProfilePicked(gen_id, id, picked) => {
                self.handle_export_signature_profile_picked(gen_id, &id, picked);
                Task::none()
            }
            PdfSignMessage::ImportProfileStart => self.start_import_signature_profile(),
            PdfSignMessage::ImportProfilePicked(gen_id, picked) => {
                self.handle_import_signature_profile_picked(gen_id, picked);
                Task::none()
            }
            PdfSignMessage::PlaceOnCurrentPage => {
                if let Some(active_id) = self.pdf_sign.active_profile_id.clone() {
                    self.pdf_sign.placed = None;
                    self.place_signature_for_profile(&active_id, self.current_page);
                }
                Task::none()
            }
            PdfSignMessage::ClearPlacement => {
                self.pdf_sign.placed = None;
                Task::none()
            }
            PdfSignMessage::SetWidthPercent(pct) => {
                self.set_placed_signature_width_percent(pct);
                Task::none()
            }
            PdfSignMessage::SigningDateChanged(val) => {
                self.pdf_sign.signing_date_input = val;
                self.refresh_active_dynamic_stamp(false);
                self.sync_placed_rect_aspect();
                Task::none()
            }
            PdfSignMessage::RefreshSigningDate => {
                self.refresh_active_dynamic_stamp(true);
                self.sync_placed_rect_aspect();
                Task::none()
            }
            PdfSignMessage::CommitInPlace => self.spawn_pdf_sign_save(None),
            PdfSignMessage::CommitSaveCopy => self.start_save_copy_dialog(),
            PdfSignMessage::SaveCopyDialogPicked(gen_id, picked) => {
                if self.pdf_sign.dialog_generation == Some(gen_id) {
                    self.pdf_sign.dialog_generation = None;
                }
                if let Some(path) = picked {
                    return self.spawn_pdf_sign_save(Some(path));
                }
                Task::none()
            }
            PdfSignMessage::PfxPasswordChanged(val) => {
                if let Some(prompt) = self.pdf_sign.pfx_prompt.as_mut() {
                    prompt.input = val;
                    prompt.wrong_password = false;
                }
                Task::none()
            }
            PdfSignMessage::PfxPasswordSubmit => self.submit_pfx_password_prompt(),
            PdfSignMessage::PfxPasswordCancel => {
                self.pdf_sign.pfx_prompt = None;
                Task::none()
            }
            PdfSignMessage::Batch(batch_msg) => self.handle_batch_sign_message(batch_msg),
            PdfSignMessage::SaveCompleted(res) => self.handle_pdf_sign_save_completed(res),
        }
    }
}
