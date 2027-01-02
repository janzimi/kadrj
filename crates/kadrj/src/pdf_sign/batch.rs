//! Batch PDF signing modal dialog, file queue state, and background execution with progress,
//! cancellation, and physical-size stamp transfer across different page sizes and orientations.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Instant, SystemTime};

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{Column, Row, Space, column, container, row, scrollable, text};
use iced::{Background, Border, Element, Length, Padding, Size, Task};
use kadrj_platform::{
    NotificationCategory, ResolvedLanguage, StampFields, current_signing_timestamp,
    normalize_file_state_key,
};
use kadrj_resizer::fs_ops::to_fs_path;
use kadrj_resizer::{
    PdfCryptoSignRequest, PdfCryptoVisual, PdfEditError, PdfStampImage, PfxIdentity,
    VectorStampSpec, format_signing_timestamp_gost, pdf_page_sizes_pt_from_bytes,
    sign_pdf_bytes_with_progress, stamp_pdf_bytes_with_progress,
    stamp_pdf_vector_bytes_with_progress,
};
use kadrj_ui::{
    ButtonTone, IconName, ModalDialogSpec, SegmentedOption, ToastTone, UiTheme, action_button,
    hairline_h, icon, icon_button, modal_dialog_custom, segmented_control, text_field,
};
use kadrj_viewer::{
    BatchSignPageTarget, FolderWatcher, NormalizedStampRect, RgbaFrame, StampLabels,
    WatchPauseGuard, build_vector_stamp_spec, read_properties, with_file_save_lock,
};
use rust_i18n::t;

use super::PdfSignMessage;
use super::flow::{
    PdfSignEngine, PfxPasswordAction, suggest_signed_copy_name, write_pdf_stamped_bytes,
};
use crate::app::{KadrjApp, Message};
use crate::notifications::ToastNotice;
use crate::progress::{ActiveProgress, ProgressKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BatchPageMode {
    #[default]
    First,
    Last,
    Specific,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BatchSaveMode {
    #[default]
    Copies,
    Overwrite,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatchSkipReason {
    Encrypted,
    Error(String),
}

#[derive(Debug, Clone)]
pub struct BatchSignResult {
    pub signed_count: usize,
    pub skipped: Vec<(String, BatchSkipReason)>,
    pub remaining_files: Vec<PathBuf>,
    pub cancelled: bool,
    pub overwrote_active: bool,
    pub closed_active_handle: bool,
}

#[derive(Debug, Clone)]
pub enum BatchSignMessage {
    Open,
    Close,
    AddFilesStart,
    AddActiveFile,
    AddFilesPicked(u64, Vec<PathBuf>),
    RemoveFile(usize),
    ClearFiles,
    SetPageMode(BatchPageMode),
    PageNumberChanged(String),
    SetSaveMode(BatchSaveMode),
    PickOutputDirStart,
    PickOutputDirPicked(u64, Option<PathBuf>),
    ClearOutputDir,
    Start,
    Completed(BatchSignResult),
}

#[derive(Debug, Clone)]
pub(crate) struct BatchSignState {
    pub(crate) open: bool,
    pub(crate) files: Vec<PathBuf>,
    pub(crate) page_mode: BatchPageMode,
    pub(crate) page_number_input: String,
    pub(crate) save_mode: BatchSaveMode,
    pub(crate) output_dir: Option<PathBuf>,
}

impl Default for BatchSignState {
    fn default() -> Self {
        Self {
            open: false,
            files: Vec::new(),
            page_mode: BatchPageMode::First,
            page_number_input: "1".to_string(),
            save_mode: BatchSaveMode::Copies,
            output_dir: None,
        }
    }
}

impl BatchSignState {
    pub(crate) fn resolved_page_target(&self) -> BatchSignPageTarget {
        match self.page_mode {
            BatchPageMode::First => BatchSignPageTarget::First,
            BatchPageMode::Last => BatchSignPageTarget::Last,
            BatchPageMode::Specific => {
                let num = self.page_number_input.parse::<usize>().unwrap_or(1).max(1);
                BatchSignPageTarget::PageNumber(num)
            }
        }
    }

    pub(crate) fn push_unique_pdfs(&mut self, incoming: Vec<PathBuf>) {
        let mut existing: HashSet<String> = self
            .files
            .iter()
            .map(|p| normalize_file_state_key(p))
            .collect();
        for path in incoming {
            let is_pdf = path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"));
            if !is_pdf {
                continue;
            }
            let key = normalize_file_state_key(&path);
            if existing.insert(key) {
                self.files.push(path);
            }
        }
    }
}

enum BatchVisualSource {
    Stamp {
        fields: Box<StampFields>,
        lang: ResolvedLanguage,
        facsimile: Option<RgbaFrame>,
        manual_date: String,
    },
    Raster(PdfStampImage),
}

enum BatchVisualResolved<'a> {
    Vector(VectorStampSpec),
    Raster(&'a PdfStampImage),
}

struct BatchSignBgJob {
    files: Vec<PathBuf>,
    active_path: Option<PathBuf>,
    closed_active_handle: bool,
    ref_rect: NormalizedStampRect,
    ref_page_pt: (f32, f32),
    page_target: BatchSignPageTarget,
    save_mode: BatchSaveMode,
    output_dir: Option<PathBuf>,
    copy_suffix: String,
    backup_original_to_trash: bool,
    visual: BatchVisualSource,
    engine: PdfSignEngine,
    pause_guard: Option<WatchPauseGuard>,
    percent: Arc<AtomicU8>,
    cancel: Arc<AtomicBool>,
}

fn wrap_batch(msg: BatchSignMessage) -> Message {
    Message::PdfSign(PdfSignMessage::Batch(msg))
}

fn resolve_batch_copy_dest(
    source_path: &Path,
    output_dir: Option<&Path>,
    suffix: &str,
    used_targets: &mut HashSet<String>,
) -> PathBuf {
    let target_dir = output_dir
        .or_else(|| source_path.parent())
        .unwrap_or_else(|| Path::new("."));
    let base_name = suggest_signed_copy_name(source_path, suffix);
    let first = target_dir.join(&base_name);
    let first_key = normalize_file_state_key(&first);
    if !to_fs_path(&first).exists() && used_targets.insert(first_key) {
        return first;
    }
    let stem = source_path.file_stem().map_or_else(
        || "document".to_string(),
        |s| s.to_string_lossy().into_owned(),
    );
    let mut seq = 2u32;
    loop {
        let candidate = target_dir.join(format!("{stem}{suffix}_{seq}.pdf"));
        let key = normalize_file_state_key(&candidate);
        if !to_fs_path(&candidate).exists() && used_targets.insert(key) {
            return candidate;
        }
        seq = seq.saturating_add(1);
    }
}

fn resolve_batch_visual(
    source: &BatchVisualSource,
    crypto_time: Option<SystemTime>,
) -> BatchVisualResolved<'_> {
    match source {
        BatchVisualSource::Stamp {
            fields,
            lang,
            facsimile,
            manual_date,
        } => {
            let mut resolved = fields.as_ref().clone();
            if resolved.include_signed_date {
                if let Some(ts) = crypto_time {
                    resolved.signed_date = format_signing_timestamp_gost(ts);
                } else if manual_date.trim().is_empty() {
                    resolved.signed_date = current_signing_timestamp();
                } else {
                    resolved.signed_date.clone_from(manual_date);
                }
            }
            let labels = match lang {
                ResolvedLanguage::Ru => StampLabels::RU,
                ResolvedLanguage::En => StampLabels::EN,
            };
            let spec = build_vector_stamp_spec(&resolved, labels, facsimile.as_ref());
            BatchVisualResolved::Vector(spec)
        }
        BatchVisualSource::Raster(img) => BatchVisualResolved::Raster(img),
    }
}

fn sign_single_batch_file(
    source_path: &Path,
    bg: &BatchSignBgJob,
    file_idx: usize,
    total_files: usize,
    used_targets: &mut HashSet<String>,
) -> Result<(), PdfEditError> {
    let raw_bytes =
        fs::read(to_fs_path(source_path)).map_err(|err| PdfEditError::Io(err.to_string()))?;
    let page_sizes = pdf_page_sizes_pt_from_bytes(&raw_bytes)?;
    if page_sizes.is_empty() {
        return Err(PdfEditError::InvalidDocument(
            "PDF has no pages".to_string(),
        ));
    }
    let page_index = bg.page_target.resolve_index(page_sizes.len());
    let target_rect = bg
        .ref_rect
        .transfer_preserving_physical_size(bg.ref_page_pt, page_sizes[page_index]);
    let placement = target_rect.to_pdf_placement(page_index);

    let base_pct = file_idx * 100 / total_files;
    let span_pct = (100 / total_files).max(1);
    let update_pct = |sub: u8| {
        let combined = base_pct + (usize::from(sub) * span_pct / 100);
        bg.percent.store(combined.min(99) as u8, Ordering::Relaxed);
    };

    let signing_time = matches!(bg.engine, PdfSignEngine::Crypto { .. }).then(SystemTime::now);
    let resolved_visual = resolve_batch_visual(&bg.visual, signing_time);

    let signed_bytes = match &bg.engine {
        PdfSignEngine::Crypto {
            identity,
            flatten_stamp,
        } => {
            let visual = match &resolved_visual {
                BatchVisualResolved::Vector(spec) => PdfCryptoVisual::Vector(spec),
                BatchVisualResolved::Raster(img) => PdfCryptoVisual::Raster(img),
            };
            let req = PdfCryptoSignRequest {
                identity,
                placement,
                visual,
                flatten_stamp: *flatten_stamp,
                signing_time_local: signing_time,
                reason: None,
                location: None,
            };
            sign_pdf_bytes_with_progress(&raw_bytes, &req, &bg.cancel, update_pct)
                .map(|out| out.bytes)?
        }
        PdfSignEngine::VisualOnly => match &resolved_visual {
            BatchVisualResolved::Vector(spec) => stamp_pdf_vector_bytes_with_progress(
                &raw_bytes,
                &[(placement, spec)],
                &bg.cancel,
                update_pct,
            )
            .map(|out| out.bytes)?,
            BatchVisualResolved::Raster(img) => stamp_pdf_bytes_with_progress(
                &raw_bytes,
                &[(placement, img)],
                &bg.cancel,
                update_pct,
            )
            .map(|out| out.bytes)?,
        },
    };

    match bg.save_mode {
        BatchSaveMode::Overwrite => {
            with_file_save_lock(source_path, || {
                write_pdf_stamped_bytes(
                    source_path,
                    &signed_bytes,
                    bg.backup_original_to_trash,
                    &bg.cancel,
                )
            })?;
        }
        BatchSaveMode::Copies => {
            let dest_path = resolve_batch_copy_dest(
                source_path,
                bg.output_dir.as_deref(),
                &bg.copy_suffix,
                used_targets,
            );
            write_pdf_stamped_bytes(&dest_path, &signed_bytes, false, &bg.cancel)?;
        }
    }
    Ok(())
}

fn execute_batch_sign_bg(bg: BatchSignBgJob) -> BatchSignResult {
    let total_files = bg.files.len().max(1);
    let active_key = bg.active_path.as_deref().map(normalize_file_state_key);
    let mut used_targets = HashSet::new();
    let mut signed_count = 0usize;
    let mut skipped = Vec::new();
    let mut remaining_files = Vec::new();
    let mut cancelled = false;
    let mut overwrote_active = false;

    for (idx, source_path) in bg.files.iter().enumerate() {
        if bg.cancel.load(Ordering::Relaxed) {
            cancelled = true;
            remaining_files.extend(bg.files[idx..].iter().cloned());
            break;
        }
        let file_name = source_path.file_name().map_or_else(
            || source_path.to_string_lossy().into_owned(),
            |n| n.to_string_lossy().into_owned(),
        );
        match sign_single_batch_file(source_path, &bg, idx, total_files, &mut used_targets) {
            Ok(()) => {
                signed_count += 1;
                if bg.save_mode == BatchSaveMode::Overwrite
                    && active_key.as_deref() == Some(normalize_file_state_key(source_path).as_str())
                {
                    overwrote_active = true;
                }
            }
            Err(PdfEditError::Cancelled) => {
                cancelled = true;
                remaining_files.extend(bg.files[idx..].iter().cloned());
                break;
            }
            Err(PdfEditError::Encrypted) => {
                skipped.push((file_name, BatchSkipReason::Encrypted));
                remaining_files.push(source_path.clone());
            }
            Err(err) => {
                skipped.push((file_name, BatchSkipReason::Error(err.to_string())));
                remaining_files.push(source_path.clone());
            }
        }
    }
    if !cancelled {
        bg.percent.store(100, Ordering::Relaxed);
    }
    drop(bg.pause_guard);
    BatchSignResult {
        signed_count,
        skipped,
        remaining_files,
        cancelled,
        overwrote_active,
        closed_active_handle: bg.closed_active_handle,
    }
}

fn view_batch_profile_banner<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Option<Element<'a, Message>> {
    let profile_id = app
        .pdf_sign
        .placed
        .as_ref()
        .map(|p| p.profile_id.as_str())
        .or(app.pdf_sign.active_profile_id.as_deref())?;
    let profile = app.pdf_sign.store.get(profile_id)?;
    let has_pfx = profile.pfx_path.is_some();
    let bg = ui.palette.surface_raised.to_iced();
    let border_col = if has_pfx {
        ui.palette.accent_border.to_iced()
    } else {
        ui.palette.border.to_iced()
    };
    let mode_color = if has_pfx {
        ui.palette.accent_fg.to_iced()
    } else {
        ui.palette.text_muted.to_iced()
    };
    let mode_key = if has_pfx {
        "sign.batch_mode_crypto"
    } else {
        "sign.batch_mode_visual"
    };
    let radius = ui.tokens.radius.sm;
    Some(
        container(
            row![
                icon(IconName::Check, ui.tokens.scaled(13.0), mode_color),
                text(format!("{}:", t!("sign.batch_active_profile")))
                    .size(ui.tokens.text.micro)
                    .color(ui.palette.text_muted.to_iced()),
                text(&profile.name)
                    .size(ui.tokens.text.caption)
                    .font(ui.tokens.fonts.semibold)
                    .color(ui.palette.text_primary.to_iced()),
                Space::new().width(Length::Fill),
                text(t!(mode_key).into_owned())
                    .size(ui.tokens.text.micro)
                    .color(mode_color),
            ]
            .spacing(6)
            .align_y(Vertical::Center),
        )
        .width(Length::Fill)
        .padding(Padding::from([6.0, 10.0]))
        .style(move |_| container::Style {
            background: Some(Background::Color(bg)),
            border: Border {
                color: border_col,
                width: 1.0,
                radius: radius.into(),
            },
            ..container::Style::default()
        })
        .into(),
    )
}

fn view_batch_files_section<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    busy: bool,
) -> Element<'a, Message> {
    let batch = &app.pdf_sign.batch;
    let list_bg = ui.palette.surface_sunken.to_iced();
    let border_col = ui.palette.border.to_iced();
    let radius = ui.tokens.radius.sm;
    let can_add_active = app.active_path.as_deref().is_some_and(|active| {
        let key = normalize_file_state_key(active);
        !batch
            .files
            .iter()
            .any(|item| normalize_file_state_key(item) == key)
    });

    let mut toolbar = row![action_button(
        ui,
        t!("sign.batch_add_files_btn"),
        Some(IconName::Plus),
        ButtonTone::Secondary,
        (!busy).then(|| wrap_batch(BatchSignMessage::AddFilesStart)),
    ),]
    .spacing(6)
    .align_y(Vertical::Center);
    if can_add_active {
        toolbar = toolbar.push(action_button(
            ui,
            t!("sign.batch_add_current_btn"),
            Some(IconName::FilePdf),
            ButtonTone::Secondary,
            (!busy).then(|| wrap_batch(BatchSignMessage::AddActiveFile)),
        ));
    }
    if !batch.files.is_empty() {
        toolbar = toolbar.push(action_button(
            ui,
            t!("sign.clear_btn"),
            None,
            ButtonTone::Secondary,
            (!busy).then(|| wrap_batch(BatchSignMessage::ClearFiles)),
        ));
    }
    toolbar = toolbar.push(Space::new().width(Length::Fill)).push(
        text(format!(
            "{}: {}",
            t!("sign.batch_files_count"),
            batch.files.len()
        ))
        .size(ui.tokens.text.micro)
        .font(ui.tokens.fonts.tabular)
        .color(ui.palette.text_muted.to_iced()),
    );

    let mut list_col = Column::new().spacing(4);
    if batch.files.is_empty() {
        list_col = list_col.push(
            container(
                text(t!("sign.batch_empty_hint").into_owned())
                    .size(ui.tokens.text.caption)
                    .color(ui.palette.text_muted.to_iced()),
            )
            .width(Length::Fill)
            .padding(Padding::from([16.0, 8.0]))
            .align_x(Horizontal::Center),
        );
    } else {
        for (idx, path) in batch.files.iter().enumerate() {
            let file_name = path.file_name().map_or_else(
                || path.to_string_lossy().into_owned(),
                |n| n.to_string_lossy().into_owned(),
            );
            let row_item = row![
                text(file_name)
                    .size(ui.tokens.text.caption)
                    .color(ui.palette.text_primary.to_iced())
                    .width(Length::Fill),
                icon_button(
                    ui,
                    IconName::Close,
                    ButtonTone::Ghost,
                    (!busy).then(|| wrap_batch(BatchSignMessage::RemoveFile(idx))),
                ),
            ]
            .spacing(6)
            .align_y(Vertical::Center);
            list_col = list_col.push(row_item);
        }
    }

    let list_box = container(
        scrollable(container(list_col).padding(Padding {
            top: 6.0,
            right: 12.0,
            bottom: 6.0,
            left: 8.0,
        }))
        .height(Length::Fixed(ui.tokens.scaled(168.0))),
    )
    .width(Length::Fill)
    .style(move |_| container::Style {
        background: Some(Background::Color(list_bg)),
        border: Border {
            color: border_col,
            width: 1.0,
            radius: radius.into(),
        },
        ..container::Style::default()
    });

    column![toolbar, list_box].spacing(8).into()
}

fn view_batch_options_section<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    busy: bool,
) -> Element<'a, Message> {
    let batch = &app.pdf_sign.batch;
    let page_opts = [
        SegmentedOption::new(BatchPageMode::First, t!("sign.batch_page_first")),
        SegmentedOption::new(BatchPageMode::Last, t!("sign.batch_page_last")),
        SegmentedOption::new(BatchPageMode::Specific, t!("sign.batch_page_specific")),
    ];
    let save_opts = [
        SegmentedOption::new(BatchSaveMode::Copies, t!("sign.batch_mode_copies")),
        SegmentedOption::new(BatchSaveMode::Overwrite, t!("sign.batch_mode_overwrite")),
    ];

    let mut page_col = column![
        text(t!("sign.batch_target_page").into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.text_muted.to_iced()),
        segmented_control(ui, &page_opts, &batch.page_mode, |mode| {
            wrap_batch(BatchSignMessage::SetPageMode(mode))
        }),
    ]
    .spacing(5);

    if batch.page_mode == BatchPageMode::Specific {
        page_col = page_col.push(
            row![
                text(t!("sign.batch_page_num_label").into_owned())
                    .size(ui.tokens.text.caption)
                    .color(ui.palette.text_secondary.to_iced()),
                Space::new().width(Length::Fill),
                text_field(
                    ui,
                    "1",
                    &batch.page_number_input,
                    Length::Fixed(ui.tokens.scaled(84.0)),
                    ui.tokens.fonts.tabular,
                    |val| wrap_batch(BatchSignMessage::PageNumberChanged(val)),
                ),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
        );
    }

    let mut save_col = column![
        text(t!("sign.batch_save_mode").into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.text_muted.to_iced()),
        segmented_control(ui, &save_opts, &batch.save_mode, |mode| {
            wrap_batch(BatchSignMessage::SetSaveMode(mode))
        }),
    ]
    .spacing(5);

    if batch.save_mode == BatchSaveMode::Copies {
        let suffix = app
            .config
            .signatures
            .effective_copy_suffix(app.config.resolved_language());
        let folder_label = batch.output_dir.as_ref().map_or_else(
            || format!("{} (*{suffix}.pdf)", t!("sign.batch_same_folder")),
            |dir| dir.to_string_lossy().into_owned(),
        );
        let mut dir_row = row![
            text(folder_label)
                .size(ui.tokens.text.micro)
                .color(ui.palette.text_secondary.to_iced())
                .width(Length::Fill),
            action_button(
                ui,
                t!("sign.batch_choose_folder_btn"),
                Some(IconName::FolderOpen),
                ButtonTone::Secondary,
                (!busy).then(|| wrap_batch(BatchSignMessage::PickOutputDirStart)),
            ),
        ]
        .spacing(6)
        .align_y(Vertical::Center);
        if batch.output_dir.is_some() {
            dir_row = dir_row.push(icon_button(
                ui,
                IconName::Close,
                ButtonTone::Ghost,
                (!busy).then(|| wrap_batch(BatchSignMessage::ClearOutputDir)),
            ));
        }
        save_col = save_col.push(dir_row);
    } else {
        save_col = save_col.push(
            text(t!("sign.batch_overwrite_note").into_owned())
                .size(ui.tokens.text.micro)
                .color(ui.palette.text_muted.to_iced()),
        );
    }

    column![page_col, hairline_h(ui), save_col]
        .spacing(10)
        .into()
}

#[must_use]
pub(crate) fn view_batch_sign_dialog<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let batch = &app.pdf_sign.batch;
    let busy = app.pdf_sign.is_busy();
    let has_placed = app.pdf_sign.placed.is_some();
    let can_start = !batch.files.is_empty() && has_placed && !busy;
    let window_size: Size = app.window_size;
    let modal_width = ui
        .tokens
        .scaled(560.0)
        .min((window_size.width - 32.0).max(320.0));
    let modal_height = ui
        .tokens
        .scaled(560.0)
        .min((window_size.height - 32.0).max(260.0));

    let mut body = Column::new().spacing(10);
    if let Some(banner) = view_batch_profile_banner(app, ui) {
        body = body.push(banner);
    }
    body = body
        .push(view_batch_files_section(app, ui, busy))
        .push(hairline_h(ui))
        .push(view_batch_options_section(app, ui, busy));
    if !has_placed {
        body = body.push(
            text(t!("sign.batch_need_placement").into_owned())
                .size(ui.tokens.text.caption)
                .color(ui.palette.danger.to_iced()),
        );
    }

    let start_label = if batch.files.is_empty() {
        t!("sign.apply_btn").into_owned()
    } else {
        format!("{} ({})", t!("sign.apply_btn"), batch.files.len())
    };
    let footer = Row::new()
        .spacing(8)
        .align_y(Vertical::Center)
        .push(action_button(
            ui,
            t!("edit.cancel"),
            None,
            ButtonTone::Secondary,
            Some(wrap_batch(BatchSignMessage::Close)),
        ))
        .push(action_button(
            ui,
            start_label,
            Some(IconName::Check),
            ButtonTone::Primary,
            can_start.then(|| wrap_batch(BatchSignMessage::Start)),
        ));

    modal_dialog_custom(
        ui,
        ModalDialogSpec {
            title: t!("sign.batch_title").into_owned(),
            title_icon: Some(IconName::Copy),
            header_actions: None,
            body: body.into(),
            footer: Some(footer.into()),
            on_close: Some((
                wrap_batch(BatchSignMessage::Close),
                t!("btn.close").into_owned(),
            )),
            max_width: Some(modal_width),
            max_height: Some(modal_height),
        },
    )
}

impl KadrjApp {
    fn build_batch_visual_source(&self, profile_id: &str) -> Option<BatchVisualSource> {
        let profile = self.pdf_sign.store.get(profile_id)?;
        if let Some(fields) = profile.stamp.clone() {
            return Some(BatchVisualSource::Stamp {
                fields: Box::new(fields),
                lang: self.config.resolved_language(),
                facsimile: self.pdf_sign.facsimiles.get(profile_id).cloned(),
                manual_date: self.pdf_sign.signing_date_input.clone(),
            });
        }
        let frame = self.pdf_sign.frames.get(profile_id)?;
        let img = PdfStampImage::new(frame.width, frame.height, frame.to_pixels_vec()).ok()?;
        Some(BatchVisualSource::Raster(img))
    }

    pub(super) fn spawn_batch_sign_bg_job(
        &mut self,
        identity: Option<PfxIdentity>,
    ) -> Task<Message> {
        if self.pdf_sign.is_busy() || self.pdf_sign.batch.files.is_empty() {
            return Task::none();
        }
        let Some(placed) = self.pdf_sign.placed.clone() else {
            return Task::none();
        };
        let Some(visual) = self.build_batch_visual_source(&placed.profile_id) else {
            self.notify_toast(ToastNotice::new(
                NotificationCategory::Alerts,
                ToastTone::Danger,
                t!("edit.save_failed"),
            ));
            return Task::none();
        };
        let ref_page_pt = self
            .pdf_info
            .as_ref()
            .and_then(|info| info.pages.get(placed.page_index))
            .map_or((595.0, 842.0), |m| (m.width_pt, m.height_pt));
        let files = self.pdf_sign.batch.files.clone();
        let save_mode = self.pdf_sign.batch.save_mode;
        let touches_active = save_mode == BatchSaveMode::Overwrite
            && self.active_path.as_deref().is_some_and(|active| {
                let active_key = normalize_file_state_key(active);
                files
                    .iter()
                    .any(|item| normalize_file_state_key(item) == active_key)
            });
        let pause_guard = touches_active
            .then(|| self.watcher.as_ref().map(FolderWatcher::pause))
            .flatten();
        if touches_active {
            if let Some(active) = self.active_path.clone() {
                self.edit.last_self_saved = Some((active, Instant::now()));
            }
            self.pdf_cache.close_document();
        }
        let lang = self.config.resolved_language();
        let copy_suffix = self
            .config
            .signatures
            .effective_copy_suffix(lang)
            .to_string();
        let progress = ActiveProgress::start(ProgressKind::Signing);
        let percent = Arc::clone(&progress.percent);
        let cancel = Arc::clone(&progress.cancel_flag);
        self.pdf_sign.committing = true;
        self.pdf_sign.save_progress = Some(progress);
        self.pdf_sign.batch.open = false;
        let engine = identity.map_or(PdfSignEngine::VisualOnly, |pfx_id| PdfSignEngine::Crypto {
            identity: Box::new(pfx_id),
            flatten_stamp: self.config.signatures.flatten_crypto_stamp,
        });
        let bg = BatchSignBgJob {
            files,
            active_path: self.active_path.clone(),
            closed_active_handle: touches_active,
            ref_rect: placed.rect,
            ref_page_pt,
            page_target: self.pdf_sign.batch.resolved_page_target(),
            save_mode,
            output_dir: self.pdf_sign.batch.output_dir.clone(),
            copy_suffix,
            backup_original_to_trash: self.config.viewer.backup_original_to_trash,
            visual,
            engine,
            pause_guard,
            percent,
            cancel,
        };
        Task::perform(async move { execute_batch_sign_bg(bg) }, |res| {
            wrap_batch(BatchSignMessage::Completed(res))
        })
    }

    fn start_batch_sign(&mut self) -> Task<Message> {
        if self.pdf_sign.is_busy() || self.pdf_sign.batch.files.is_empty() {
            return Task::none();
        }
        let Some(placed) = self.pdf_sign.placed.clone() else {
            return Task::none();
        };
        let Some(profile) = self.pdf_sign.store.get(&placed.profile_id).cloned() else {
            return Task::none();
        };
        match self.resolve_pfx_for_profile(&profile, PfxPasswordAction::Batch) {
            Ok(identity) => self.spawn_batch_sign_bg_job(identity),
            Err(task) => task,
        }
    }

    fn handle_batch_sign_completed(&mut self, result: &BatchSignResult) -> Task<Message> {
        self.pdf_sign.committing = false;
        self.pdf_sign.save_progress = None;
        self.pdf_sign
            .batch
            .files
            .clone_from(&result.remaining_files);

        let mut post_task = Task::none();
        if result.overwrote_active {
            if let Some(active) = self.active_path.clone() {
                self.compress.clear_disk_undo_for_path(&active);
                self.edit.last_self_saved = Some((active.clone(), Instant::now()));
                self.pdf_rendered_widths.clear();
                self.pdf_rendered_sizes.clear();
                self.pdf_allocating.clear();
                self.pdf_regions.clear();
                self.pdf_region_allocs.clear();
                self.pdf_thumbs.clear();
                self.pdf_last_request.clear();
                self.pdf_last_region_request.clear();
                self.pdf_tools.clear_all();
                self.file_thumbs.remove(&active);
                self.reopen_pdf_handle_silently();
                let generation = self.media_generation;
                post_task =
                    Task::perform(async move { read_properties(&active).ok() }, move |props| {
                        Message::PropertiesLoaded { generation, props }
                    });
            }
        } else if result.closed_active_handle {
            self.reopen_pdf_handle_silently();
        }

        if result.cancelled {
            self.notify_toast(
                ToastNotice::new(
                    NotificationCategory::Editing,
                    ToastTone::Info,
                    t!("sign.batch_cancelled_toast"),
                )
                .with_body(format!(
                    "{}: {}",
                    t!("sign.batch_signed_count"),
                    result.signed_count
                )),
            );
        } else if result.skipped.is_empty() {
            self.notify_toast(
                ToastNotice::new(
                    NotificationCategory::Editing,
                    ToastTone::Success,
                    format!("{}: {}", t!("sign.batch_done_toast"), result.signed_count),
                )
                .background(),
            );
        } else {
            let first_detail = result.skipped.first().map(|(name, reason)| {
                let text_reason = match reason {
                    BatchSkipReason::Encrypted => t!("sign.blocked_pdf_encrypted").into_owned(),
                    BatchSkipReason::Error(msg) => msg.clone(),
                };
                format!("{name}: {text_reason}")
            });
            let mut notice = ToastNotice::new(
                NotificationCategory::Alerts,
                ToastTone::Warning,
                format!(
                    "{}: {} · {}: {}",
                    t!("sign.batch_signed_count"),
                    result.signed_count,
                    t!("sign.batch_skipped_count"),
                    result.skipped.len()
                ),
            )
            .background();
            if let Some(detail) = first_detail {
                notice = notice.with_body(detail);
            }
            self.notify_toast(notice);
        }
        post_task
    }

    fn start_batch_add_files_dialog(&mut self) -> Task<Message> {
        if self.pdf_sign.is_busy() {
            return Task::none();
        }
        let generation = self.media_generation;
        self.pdf_sign.dialog_generation = Some(generation);
        let start_dir = self
            .active_path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf);
        Task::perform(
            async move {
                let mut dialog = rfd::AsyncFileDialog::new().add_filter("PDF", &["pdf"]);
                if let Some(dir) = start_dir {
                    dialog = dialog.set_directory(dir);
                }
                dialog
                    .pick_files()
                    .await
                    .unwrap_or_default()
                    .into_iter()
                    .map(|h| h.path().to_path_buf())
                    .collect()
            },
            move |picked| wrap_batch(BatchSignMessage::AddFilesPicked(generation, picked)),
        )
    }

    fn start_batch_pick_output_dir(&mut self) -> Task<Message> {
        if self.pdf_sign.is_busy() {
            return Task::none();
        }
        let generation = self.media_generation;
        self.pdf_sign.dialog_generation = Some(generation);
        let start_dir = self.pdf_sign.batch.output_dir.clone().or_else(|| {
            self.active_path
                .as_deref()
                .and_then(Path::parent)
                .map(Path::to_path_buf)
        });
        Task::perform(
            async move {
                let mut dialog = rfd::AsyncFileDialog::new();
                if let Some(dir) = start_dir {
                    dialog = dialog.set_directory(dir);
                }
                dialog
                    .pick_folder()
                    .await
                    .map(|handle| handle.path().to_path_buf())
            },
            move |picked| wrap_batch(BatchSignMessage::PickOutputDirPicked(generation, picked)),
        )
    }

    pub(super) fn handle_batch_sign_message(&mut self, msg: BatchSignMessage) -> Task<Message> {
        match msg {
            BatchSignMessage::Open => {
                self.pdf_sign.pending_delete_id = None;
                self.pdf_sign.batch.open = true;
                Task::none()
            }
            BatchSignMessage::Close => {
                self.pdf_sign.batch.open = false;
                Task::none()
            }
            BatchSignMessage::AddFilesStart => self.start_batch_add_files_dialog(),
            BatchSignMessage::AddActiveFile => {
                if let Some(active) = self.active_path.clone() {
                    self.pdf_sign.batch.push_unique_pdfs(vec![active]);
                }
                Task::none()
            }
            BatchSignMessage::AddFilesPicked(gen_id, picked) => {
                if self.pdf_sign.dialog_generation == Some(gen_id) {
                    self.pdf_sign.dialog_generation = None;
                }
                self.pdf_sign.batch.push_unique_pdfs(picked);
                Task::none()
            }
            BatchSignMessage::RemoveFile(idx) => {
                if idx < self.pdf_sign.batch.files.len() {
                    self.pdf_sign.batch.files.remove(idx);
                }
                Task::none()
            }
            BatchSignMessage::ClearFiles => {
                self.pdf_sign.batch.files.clear();
                Task::none()
            }
            BatchSignMessage::SetPageMode(mode) => {
                self.pdf_sign.batch.page_mode = mode;
                Task::none()
            }
            BatchSignMessage::PageNumberChanged(raw) => {
                self.pdf_sign.batch.page_number_input =
                    raw.chars().filter(char::is_ascii_digit).take(4).collect();
                Task::none()
            }
            BatchSignMessage::SetSaveMode(mode) => {
                self.pdf_sign.batch.save_mode = mode;
                Task::none()
            }
            BatchSignMessage::PickOutputDirStart => self.start_batch_pick_output_dir(),
            BatchSignMessage::PickOutputDirPicked(gen_id, picked) => {
                if self.pdf_sign.dialog_generation == Some(gen_id) {
                    self.pdf_sign.dialog_generation = None;
                }
                if let Some(dir) = picked {
                    self.pdf_sign.batch.output_dir = Some(dir);
                }
                Task::none()
            }
            BatchSignMessage::ClearOutputDir => {
                self.pdf_sign.batch.output_dir = None;
                Task::none()
            }
            BatchSignMessage::Start => self.start_batch_sign(),
            BatchSignMessage::Completed(res) => self.handle_batch_sign_completed(&res),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};

    use super::{BatchSignState, resolve_batch_copy_dest};

    #[test]
    fn batch_copy_dest_disambiguates_colliding_filenames_in_shared_folder() {
        let mut used = HashSet::new();
        let out_dir = Path::new("/tmp/signed_out");
        let first = resolve_batch_copy_dest(
            Path::new("/a/order.pdf"),
            Some(out_dir),
            "_signed",
            &mut used,
        );
        let second = resolve_batch_copy_dest(
            Path::new("/b/order.pdf"),
            Some(out_dir),
            "_signed",
            &mut used,
        );
        assert_eq!(first, out_dir.join("order_signed.pdf"));
        assert_eq!(second, out_dir.join("order_signed_2.pdf"));

        let real_dir =
            std::env::temp_dir().join(format!("kadrj_batch_dest_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&real_dir);
        std::fs::create_dir_all(&real_dir).unwrap();
        std::fs::write(real_dir.join("doc_signed.pdf"), b"existing").unwrap();
        let mut disk_used = HashSet::new();
        let avoided = resolve_batch_copy_dest(
            Path::new("/in/doc.pdf"),
            Some(&real_dir),
            "_signed",
            &mut disk_used,
        );
        assert_eq!(avoided, real_dir.join("doc_signed_2.pdf"));
        let _ = std::fs::remove_dir_all(&real_dir);
    }

    #[test]
    fn push_unique_pdfs_filters_non_pdfs_and_deduplicates() {
        let mut state = BatchSignState::default();
        state.push_unique_pdfs(vec![
            PathBuf::from("/docs/one.pdf"),
            PathBuf::from("/docs/photo.jpg"),
            PathBuf::from("/docs/one.pdf"),
            PathBuf::from("/docs/two.PDF"),
        ]);
        assert_eq!(state.files.len(), 2);
    }
}
