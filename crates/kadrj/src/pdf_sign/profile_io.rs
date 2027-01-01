//! Signature image import and portable `.kadrj-sig.json` profile bundle export/import handlers.

use std::path::PathBuf;

use iced::Task;
use kadrj_platform::{NotificationCategory, SignatureKind, SignatureProfile};
use kadrj_ui::ToastTone;
use kadrj_viewer::{
    generate_signature_id, load_signature_png, prepare_image_signature_rgba, save_signature_png,
};
use rust_i18n::t;

use super::PdfSignMessage;
use crate::app::{KadrjApp, Message};
use crate::notifications::ToastNotice;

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

impl KadrjApp {
    pub(super) fn start_import_signature_image(&mut self) -> Task<Message> {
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

    pub(super) fn handle_import_signature_picked(
        &mut self,
        generation: u64,
        picked: Option<PathBuf>,
    ) {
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

    pub(super) fn start_export_signature_profile(&mut self, profile_id: String) -> Task<Message> {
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

    pub(super) fn handle_export_signature_profile_picked(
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
                let has_pfx = self
                    .pdf_sign
                    .store
                    .get(profile_id)
                    .is_some_and(|p| p.pfx_path.is_some());
                let body = if has_pfx {
                    format!("{file_name} · {}", t!("sign.profile_with_pfx_note"))
                } else {
                    file_name
                };
                self.notify_toast(
                    ToastNotice::new(
                        NotificationCategory::Editing,
                        ToastTone::Success,
                        t!("sign.profile_exported_toast"),
                    )
                    .with_body(body),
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

    pub(super) fn start_import_signature_profile(&mut self) -> Task<Message> {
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

    pub(super) fn handle_import_signature_profile_picked(
        &mut self,
        generation: u64,
        picked: Option<PathBuf>,
    ) {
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
        let body = if profile.pfx_path.is_some() {
            format!("{} · {}", profile.name, t!("sign.profile_with_pfx_note"))
        } else {
            profile.name
        };
        self.notify_toast(
            ToastNotice::new(
                NotificationCategory::Editing,
                ToastTone::Success,
                t!("sign.profile_imported_toast"),
            )
            .with_body(body),
        );
    }
}
