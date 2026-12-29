//! Unified controller for exporting open `PDF` and multi-page `TIFF` pages to raster images
//! (`JPG`/`PNG`/`WebP`/`AVIF`) through `PdfPageCache` / `kadrj-resizer::tiff_io`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use iced::Task;
use kadrj_pdf::{MAX_RENDER_DIM, MIN_RENDER_DIM};
use kadrj_platform::NotificationCategory;
use kadrj_resizer::{
    OutputFormat, TiffToImagesRequest, TiffToImagesTarget, export_tiff_to_images_with_progress,
};
use kadrj_ui::ToastTone;
use kadrj_viewer::{
    DecodedMedia, DocExportKind, FolderWatcher, MAX_PDF_COMPRESS_DPI, MIN_PDF_COMPRESS_DPI,
    PdfExportOutcome, PdfExportRunConfig, PdfExportScope, PdfExportSession, PdfExportSizeMode,
    PdfExportTarget, consume_pdf_export_stream, format_bytes_compact, format_quick_badge,
    with_file_save_lock,
};

use crate::app::{KadrjApp, Message};
use crate::compress_flow::{format_filter_spec, resizer_locale};
use crate::edit_flow::sanitize_numeric_input;
use crate::notifications::ToastNotice;
use crate::progress::{ActiveProgress, ProgressKind};
use crate::rotate_flow::AfterRotateFlush;

const PDF_EXPORT_CHANNEL_CAP: usize = 6;

#[derive(Debug)]
pub(crate) struct PdfExportPanelState {
    pub(crate) session: PdfExportSession,
    pub(crate) dpi_text: String,
    pub(crate) px_text: String,
    pub(crate) exporting: bool,
    pub(crate) progress: Option<ActiveProgress>,
    pub(crate) dialog_generation: Option<u64>,
}

impl PdfExportPanelState {
    pub(crate) fn cancel(&mut self) {
        if let Some(prog) = self.progress.take() {
            prog.cancel();
        }
        self.exporting = false;
        self.dialog_generation = None;
    }
}

#[derive(Debug, Clone)]
pub struct PdfExportCompletedResult {
    pub generation: u64,
    pub kind: DocExportKind,
    pub outcome: Result<Option<PdfExportOutcome>, String>,
}

impl KadrjApp {
    pub(crate) fn open_pdf_export_panel(&mut self) -> Task<Message> {
        self.close_all_menus_and_popovers();
        if !self.is_pdf_active() || self.compress.is_busy() || self.active_path.is_none() {
            return Task::none();
        }
        if self
            .compress
            .pdf_export
            .as_ref()
            .is_some_and(|panel| panel.session.kind() == DocExportKind::Pdf)
        {
            return Task::none();
        }
        let session = PdfExportSession::new(self.total_pages(), &self.config.resizer);
        let dpi_text = session.dpi().to_string();
        let px_text = session.target_size().to_string();
        self.compress.close_panel();
        self.compress.pdf_export = Some(PdfExportPanelState {
            session,
            dpi_text,
            px_text,
            exporting: false,
            progress: None,
            dialog_generation: None,
        });
        self.maybe_auto_open_sidebar_for_edit()
    }

    pub(crate) fn open_tiff_export_panel(&mut self) -> Task<Message> {
        self.close_all_menus_and_popovers();
        if !matches!(
            self.active_media.as_deref(),
            Some(DecodedMedia::MultiPageTiff(_))
        ) || self.is_non_rotate_save_busy()
            || self.active_path.is_none()
        {
            return Task::none();
        }
        if let Some(task) = self.flush_rotation_before(AfterRotateFlush::OpenTiffExport) {
            return task;
        }
        if self.edit.active_tool.is_none()
            && self
                .compress
                .pdf_export
                .as_ref()
                .is_some_and(|panel| panel.session.kind() == DocExportKind::Tiff)
        {
            return Task::none();
        }
        let restore_task = self.discard_active_edit_tool_for_switch();
        let session = PdfExportSession::new_for_kind(
            DocExportKind::Tiff,
            self.total_pages(),
            &self.config.resizer,
        );
        let dpi_text = session.dpi().to_string();
        let px_text = session.target_size().to_string();
        self.compress.close_panel();
        self.compress.pdf_export = Some(PdfExportPanelState {
            session,
            dpi_text,
            px_text,
            exporting: false,
            progress: None,
            dialog_generation: None,
        });
        self.fit_for_edit_tool();
        let sidebar_task = self.maybe_auto_open_sidebar_for_edit();
        Task::batch([restore_task, sidebar_task])
    }

    fn pdf_export_dpi_changed(&mut self, raw: &str) {
        if let Some(panel) = self.compress.pdf_export.as_mut() {
            let digits = sanitize_numeric_input(raw, false, 3);
            panel.dpi_text.clone_from(&digits);
            if let Ok(val) = digits.parse::<u32>()
                && (MIN_PDF_COMPRESS_DPI..=MAX_PDF_COMPRESS_DPI).contains(&val)
            {
                panel.session.set_dpi(val);
            }
        }
    }

    fn pdf_export_px_changed(&mut self, raw: &str) {
        if let Some(panel) = self.compress.pdf_export.as_mut() {
            if panel.session.size_mode() == PdfExportSizeMode::Original {
                panel.session.set_size_mode(PdfExportSizeMode::Pixels);
            }
            let digits = sanitize_numeric_input(raw, false, 4);
            panel.px_text.clone_from(&digits);
            if let Ok(val) = digits.parse::<u32>()
                && (MIN_RENDER_DIM..=MAX_RENDER_DIM).contains(&val)
            {
                panel.session.set_target_size(val);
            }
        }
    }

    fn pdf_export_save_defaults(&mut self) {
        let Some(panel) = self.compress.pdf_export.as_mut() else {
            return;
        };
        panel.session.apply_to_config(&mut self.config.resizer);
        panel
            .session
            .sync_defaults_from_config(&self.config.resizer);
        self.settings_resizer_width = self.config.resizer.target_width.to_string();
        self.settings_pdf_export_dpi = self.config.resizer.pdf_export_dpi.to_string();
        let locale = resizer_locale(self.config.resolved_language());
        let badge = if panel.session.size_mode() == PdfExportSizeMode::Dpi {
            let fmt_name = match panel.session.format() {
                OutputFormat::Jpg => "JPG",
                OutputFormat::Png => "PNG",
                OutputFormat::Webp => "WebP",
                OutputFormat::Avif => "AVIF",
            };
            let dpi = self.config.resizer.pdf_export_dpi;
            if panel.session.supports_quality() {
                format!("{fmt_name} · {dpi} DPI · {}%", self.config.resizer.quality)
            } else {
                format!("{fmt_name} · {dpi} DPI")
            }
        } else {
            format_quick_badge(&self.config.resizer)
        };
        self.persist();
        self.notify_toast(
            ToastNotice::new(
                NotificationCategory::Compression,
                ToastTone::Success,
                locale.pick(
                    "Параметры PDF/TIFF → IMG сохранены",
                    "PDF/TIFF → IMG defaults saved",
                ),
            )
            .with_body(badge),
        );
    }

    fn pdf_export_reset(&mut self) {
        if let Some(panel) = self.compress.pdf_export.as_mut() {
            panel.session.reset();
            panel.dpi_text = panel.session.dpi().to_string();
            panel.px_text = panel.session.target_size().to_string();
        }
    }

    pub(crate) fn pdf_export_commit(&mut self) -> Task<Message> {
        if self.compress.is_busy() {
            return Task::none();
        }
        let Some(source_path) = self.active_path.clone() else {
            return Task::none();
        };
        let Some((kind, save_next, use_subfolder)) = self.compress.pdf_export.as_ref().map(|p| {
            (
                p.session.kind(),
                p.session.save_next_to_source(),
                p.session.use_subfolder(),
            )
        }) else {
            return Task::none();
        };
        let active_ok = match kind {
            DocExportKind::Pdf => self.is_pdf_active(),
            DocExportKind::Tiff => matches!(
                self.active_media.as_deref(),
                Some(DecodedMedia::MultiPageTiff(_))
            ),
        };
        if !active_ok {
            return Task::none();
        }
        if save_next {
            let base_dir = source_path
                .parent()
                .map_or_else(PathBuf::new, Path::to_path_buf);
            return self.spawn_pdf_export(PdfExportTarget::Directory {
                base_dir,
                use_subfolder,
            });
        }
        self.open_pdf_export_target_dialog(&source_path)
    }

    fn open_pdf_export_target_dialog(&mut self, source_path: &Path) -> Task<Message> {
        let generation = self.media_generation;
        let start_dir = source_path.parent().map(Path::to_path_buf);
        let Some(panel) = self.compress.pdf_export.as_mut() else {
            return Task::none();
        };
        panel.dialog_generation = Some(generation);
        if panel.session.is_multipage_export() {
            return Task::perform(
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
                Message::PdfExportTargetPicked,
            );
        }
        let format = panel.session.format();
        let (filter_name, filter_exts) = format_filter_spec(format);
        let suggested = panel
            .session
            .suggested_single_file_name(source_path, self.current_page);
        Task::perform(
            async move {
                let mut dialog = rfd::AsyncFileDialog::new()
                    .set_file_name(suggested)
                    .add_filter(filter_name, filter_exts);
                if let Some(dir) = start_dir {
                    dialog = dialog.set_directory(dir);
                }
                dialog
                    .save_file()
                    .await
                    .map(|handle| handle.path().to_path_buf())
            },
            Message::PdfExportTargetPicked,
        )
    }

    fn handle_pdf_export_target_picked(&mut self, picked: Option<PathBuf>) -> Task<Message> {
        let expected = self
            .compress
            .pdf_export
            .as_mut()
            .and_then(|p| p.dialog_generation.take());
        let Some(mut chosen) = picked else {
            return Task::none();
        };
        if expected != Some(self.media_generation) {
            return Task::none();
        }
        let target = {
            let Some(panel) = self.compress.pdf_export.as_ref() else {
                return Task::none();
            };
            if panel.session.is_multipage_export() {
                PdfExportTarget::Directory {
                    base_dir: chosen,
                    use_subfolder: panel.session.use_subfolder(),
                }
            } else {
                if chosen.extension().is_none() {
                    chosen.set_extension(panel.session.format().extension());
                }
                PdfExportTarget::SingleFile(chosen)
            }
        };
        self.spawn_pdf_export(target)
    }

    fn spawn_tiff_images_export(&mut self, target: PdfExportTarget) -> Task<Message> {
        let Some(DecodedMedia::MultiPageTiff(doc)) = self.active_media.as_deref().cloned() else {
            return Task::none();
        };
        let generation = self.media_generation;
        let locale = resizer_locale(self.config.resolved_language());
        let pause_guard = self.watcher.as_ref().map(FolderWatcher::pause);
        let Some(panel) = self.compress.pdf_export.as_mut() else {
            return Task::none();
        };
        let single_page_index = matches!(panel.session.scope(), PdfExportScope::CurrentPage)
            .then_some(self.current_page);
        let format = panel.session.format();
        let quality = panel.session.quality();
        let resize_target = (panel.session.size_mode() == PdfExportSizeMode::Pixels)
            .then(|| (panel.session.target_size(), panel.session.resize_mode()));
        let tiff_target = match target {
            PdfExportTarget::SingleFile(path) => TiffToImagesTarget::SingleFile(path),
            PdfExportTarget::Directory {
                base_dir,
                use_subfolder,
            } => TiffToImagesTarget::Directory {
                base_dir,
                use_subfolder,
            },
        };
        let progress = ActiveProgress::start(ProgressKind::Exporting);
        let percent = Arc::clone(&progress.percent);
        let cancel = Arc::clone(&progress.cancel_flag);
        panel.exporting = true;
        panel.progress = Some(progress);
        let source_path = doc.path().to_path_buf();

        Task::perform(
            async move {
                let req = TiffToImagesRequest {
                    source_path: &source_path,
                    single_page_index,
                    target: tiff_target,
                    format,
                    quality,
                    resize_target,
                    locale,
                };
                let outcome = with_file_save_lock(&source_path, || {
                    export_tiff_to_images_with_progress(&req, &cancel, |pct| {
                        percent.store(pct, Ordering::Relaxed);
                    })
                })
                .map(|opt| {
                    opt.map(|out| PdfExportOutcome {
                        output_location: out.output_location,
                        pages_exported: out.pages_exported,
                        output_bytes: out.output_bytes,
                    })
                });
                drop(pause_guard);
                PdfExportCompletedResult {
                    generation,
                    kind: DocExportKind::Tiff,
                    outcome,
                }
            },
            Message::PdfExportCompleted,
        )
    }

    fn spawn_pdf_export(&mut self, target: PdfExportTarget) -> Task<Message> {
        if self
            .compress
            .pdf_export
            .as_ref()
            .is_some_and(|panel| panel.session.kind() == DocExportKind::Tiff)
        {
            return self.spawn_tiff_images_export(target);
        }
        let Some(source_path) = self.active_path.clone() else {
            return Task::none();
        };
        let Some(pages) = self.pdf_info.as_ref().map(|info| info.pages.clone()) else {
            return Task::none();
        };
        let generation = self.media_generation;
        let locale = resizer_locale(self.config.resolved_language());
        let pause_guard = self.watcher.as_ref().map(FolderWatcher::pause);
        let Some(panel) = self.compress.pdf_export.as_mut() else {
            return Task::none();
        };
        let page_jobs = panel.session.build_page_jobs(&pages, self.current_page);
        if page_jobs.is_empty() {
            return Task::none();
        }
        let expected_pages = page_jobs.len();
        let progress = ActiveProgress::start(ProgressKind::Exporting);
        let percent = Arc::clone(&progress.percent);
        let cancel = Arc::clone(&progress.cancel_flag);
        panel.exporting = true;
        panel.progress = Some(progress);

        let run_cfg = PdfExportRunConfig {
            source_path,
            total_doc_pages: pages.len(),
            expected_pages,
            format: panel.session.format(),
            quality: panel.session.quality(),
            size_mode: panel.session.size_mode(),
            target_size: panel.session.target_size(),
            resize_mode: panel.session.resize_mode(),
            target,
            locale,
        };
        let rx = self.pdf_cache.request_export_pages(
            self.pdf_generation,
            page_jobs,
            Arc::clone(&cancel),
            PDF_EXPORT_CHANNEL_CAP,
        );
        Task::perform(
            async move {
                let outcome = consume_pdf_export_stream(rx, &run_cfg, &cancel, |pct| {
                    percent.store(pct, Ordering::Relaxed);
                });
                drop(pause_guard);
                PdfExportCompletedResult {
                    generation,
                    kind: DocExportKind::Pdf,
                    outcome,
                }
            },
            Message::PdfExportCompleted,
        )
    }

    fn handle_pdf_export_completed(&mut self, res: PdfExportCompletedResult) {
        let locale = resizer_locale(self.config.resolved_language());
        if res.generation == self.media_generation
            && let Some(panel) = self.compress.pdf_export.as_mut()
        {
            panel.exporting = false;
            panel.progress = None;
        }
        match res.outcome {
            Ok(Some(out)) => {
                let name = out
                    .output_location
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                let size_str = format_bytes_compact(out.output_bytes, locale);
                let body = format!(
                    "{name} · {} {} · {size_str}",
                    out.pages_exported,
                    locale.pick("стр.", "p.")
                );
                let title = match res.kind {
                    DocExportKind::Pdf => {
                        locale.pick("Страницы PDF экспортированы", "PDF pages exported")
                    }
                    DocExportKind::Tiff => {
                        locale.pick("Страницы TIFF экспортированы", "TIFF pages exported")
                    }
                };
                self.notify_toast(
                    ToastNotice::new(NotificationCategory::Compression, ToastTone::Success, title)
                        .with_body(body)
                        .background(),
                );
                if let Some(dir) = self.catalog.dir().map(Path::to_path_buf) {
                    self.spawn_folder_scan(dir, self.active_path.clone());
                }
            }
            Ok(None) => {}
            Err(err) => {
                let title = match res.kind {
                    DocExportKind::Pdf => locale.pick("Ошибка экспорта PDF", "PDF export failed"),
                    DocExportKind::Tiff => {
                        locale.pick("Ошибка экспорта TIFF", "TIFF export failed")
                    }
                };
                self.notify_toast(
                    ToastNotice::new(NotificationCategory::Alerts, ToastTone::Danger, title)
                        .with_body(err)
                        .background(),
                );
            }
        }
    }

    fn update_pdf_export_param(&mut self, message: &Message) -> bool {
        let Some(panel) = self.compress.pdf_export.as_mut() else {
            return false;
        };
        match message {
            Message::PdfExportSetFormat(fmt) => panel.session.set_format(*fmt),
            Message::PdfExportSetQuality(q) => panel.session.set_quality(*q),
            Message::PdfExportSetSizeMode(mode) => panel.session.set_size_mode(*mode),
            Message::PdfExportApplyDpiPreset(dpi) => {
                panel.session.set_dpi(*dpi);
                panel.dpi_text = panel.session.dpi().to_string();
            }
            Message::PdfExportApplyPxTarget(Some(px)) => {
                panel.session.set_size_mode(PdfExportSizeMode::Pixels);
                panel.session.set_target_size(*px);
                panel.px_text = panel.session.target_size().to_string();
            }
            Message::PdfExportApplyPxTarget(None) => {
                panel.session.set_size_mode(PdfExportSizeMode::Original);
            }
            Message::PdfExportSetResizeMode(mode) => panel.session.set_resize_mode(*mode),
            Message::PdfExportSetScope(scope) => panel.session.set_scope(*scope),
            Message::PdfExportToggleSaveNextTo => {
                let next = !panel.session.save_next_to_source();
                panel.session.set_save_next_to_source(next);
            }
            Message::PdfExportToggleSubfolder => {
                let next = !panel.session.use_subfolder();
                panel.session.set_use_subfolder(next);
            }
            _ => return false,
        }
        true
    }

    pub(crate) fn try_update_pdf_export_message(
        &mut self,
        slot: &mut Option<Message>,
    ) -> Option<Task<Message>> {
        let message = slot.take()?;
        if self.update_pdf_export_param(&message) {
            return Some(Task::none());
        }
        match message {
            Message::OpenPdfCompress => Some(self.open_pdf_compress_panel()),
            Message::OpenPdfExport => Some(self.open_pdf_export_panel()),
            Message::PdfExportDpiChanged(raw) => {
                self.pdf_export_dpi_changed(&raw);
                Some(Task::none())
            }
            Message::PdfExportPxChanged(raw) => {
                self.pdf_export_px_changed(&raw);
                Some(Task::none())
            }
            Message::PdfExportSaveDefaults => {
                self.pdf_export_save_defaults();
                Some(Task::none())
            }
            Message::PdfExportReset => {
                self.pdf_export_reset();
                Some(Task::none())
            }
            Message::PdfExportCommit => Some(self.pdf_export_commit()),
            Message::PdfExportTargetPicked(picked) => {
                Some(self.handle_pdf_export_target_picked(picked))
            }
            Message::PdfExportCompleted(res) => {
                self.handle_pdf_export_completed(res);
                Some(Task::none())
            }
            other => {
                *slot = Some(other);
                None
            }
        }
    }
}
