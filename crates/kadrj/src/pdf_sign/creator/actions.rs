//! Asynchronous certificate operations (`.pfx` generation/import, `.sig`/`.p7s` inspection)
//! and signature profile persistence for the signature creator modal.

use std::path::PathBuf;

use iced::Task;
use kadrj_platform::{ResolvedLanguage, SignatureKind, SignatureProfile, StampFields};
use kadrj_resizer::{
    CryptoError, SelfSignedCertParams, generate_pfx_bundle, load_pfx_identity,
    parse_cms_signature_bytes,
};
use kadrj_viewer::{
    RgbaFrame, generate_signature_id, load_signature_png, prepare_image_signature_rgba,
    render_drawn_strokes_rgba, render_stamp_rgba, save_signature_png,
};
use rust_i18n::t;

use super::{
    CertPanelMode, CreatorScenario, CreatorTab, DRAW_CANVAS_ASPECT, GeneratedPfxResult,
    PdfSignCreatorMessage, PdfSignCreatorState, WizardStep, active_stamp_labels,
    apply_creator_field_message, format_cert_summary, wrap_msg,
};
use crate::app::{KadrjApp, Message};

struct CreatorOutput {
    frame: RgbaFrame,
    kind: SignatureKind,
    stamp: Option<StampFields>,
    facsimile: Option<RgbaFrame>,
    fallback_name: String,
}

struct CreatorSaveTarget {
    id: String,
    image_file: String,
    old_facsimile_file: Option<String>,
    default_width_ratio: f32,
    old_pfx_path: Option<PathBuf>,
}

fn unlock_picked_pfx_in_creator(creator: &mut PdfSignCreatorState, lang: ResolvedLanguage) -> bool {
    let Some(bytes) = creator.pending_import_pfx_bytes.clone() else {
        return false;
    };
    match load_pfx_identity(&bytes, &creator.cert_pass) {
        Ok(identity) => {
            creator.apply_cert_info(&identity.info, lang);
            creator.attached_pfx_bytes = Some(bytes);
            creator.attached_pfx_password = Some(creator.cert_pass.clone());
            creator.pending_create_pfx = false;
            creator.keep_existing_pfx = false;
            creator.cert_summary = Some(format_cert_summary(&identity.info));
            creator.close_cert_panel();
            true
        }
        Err(CryptoError::WrongPassword) => {
            creator.cert_error = Some(t!("sign.cert_err_wrong_pass").into_owned());
            false
        }
        Err(err) => {
            creator.cert_error = Some(err.to_string());
            false
        }
    }
}

pub(super) fn apply_cert_message(
    creator: &mut PdfSignCreatorState,
    msg: &PdfSignCreatorMessage,
    lang: ResolvedLanguage,
) -> Option<bool> {
    match msg {
        PdfSignCreatorMessage::OpenCertWizard => {
            creator.cert_mode = CertPanelMode::CreatePfx;
            creator.pending_create_pfx = true;
            if creator.owner.trim().is_empty() && !creator.profile_name.trim().is_empty() {
                creator.owner.clone_from(&creator.profile_name);
            }
            creator.cert_pass.clear();
            creator.cert_pass_confirm.clear();
            creator.cert_error = None;
            Some(false)
        }
        PdfSignCreatorMessage::CancelCertPanel => {
            if !creator.generating_pfx {
                creator.pending_create_pfx = false;
                creator.close_cert_panel();
            }
            Some(false)
        }
        PdfSignCreatorMessage::CertOrgUnitChanged(val) => {
            creator.cert_org_unit.clone_from(val);
            Some(false)
        }
        PdfSignCreatorMessage::CertValidityYearsChanged(yrs) => {
            creator.cert_validity_years = (*yrs).clamp(1, 10);
            Some(false)
        }
        PdfSignCreatorMessage::CertPasswordChanged(val) => {
            creator.cert_pass.clone_from(val);
            creator.cert_error = None;
            Some(false)
        }
        PdfSignCreatorMessage::CertPasswordConfirmChanged(val) => {
            creator.cert_pass_confirm.clone_from(val);
            creator.cert_error = None;
            Some(false)
        }
        PdfSignCreatorMessage::UnlockPickedPfx => Some(unlock_picked_pfx_in_creator(creator, lang)),
        PdfSignCreatorMessage::DetachCert => {
            creator.attached_pfx_bytes = None;
            creator.attached_pfx_password = None;
            creator.pending_create_pfx = false;
            creator.keep_existing_pfx = false;
            creator.cert_summary = None;
            creator.close_cert_panel();
            Some(false)
        }
        _ => None,
    }
}

fn validate_new_pfx_fields(creator: &PdfSignCreatorState) -> Result<(), String> {
    if creator.owner.trim().is_empty() {
        return Err(t!("sign.cert_err_empty_owner").into_owned());
    }
    if creator.cert_pass != creator.cert_pass_confirm {
        return Err(t!("sign.cert_err_pass_mismatch").into_owned());
    }
    Ok(())
}

fn start_generate_pfx(creator: &mut PdfSignCreatorState) -> Task<Message> {
    if creator.generating_pfx {
        return Task::none();
    }
    if let Err(err) = validate_new_pfx_fields(creator) {
        creator.cert_error = Some(err.clone());
        creator.error = Some(err);
        return Task::none();
    }
    let params = SelfSignedCertParams {
        common_name: creator.owner.trim().to_string(),
        title: creator.position.trim().to_string(),
        organization: creator.organization.trim().to_string(),
        organizational_unit: creator.cert_org_unit.trim().to_string(),
        validity_years: creator.cert_validity_years.clamp(1, 10),
        ..SelfSignedCertParams::default()
    };
    let password = creator.cert_pass.clone();
    creator.generating_pfx = true;
    creator.pending_save_after_pfx = true;
    creator.cert_error = None;
    Task::perform(
        async move {
            generate_pfx_bundle(&params, &password)
                .map(|(pfx_bytes, identity)| {
                    Box::new(GeneratedPfxResult {
                        pfx_bytes,
                        info: identity.info,
                        password,
                    })
                })
                .map_err(|err| err.to_string())
        },
        |res| wrap_msg(PdfSignCreatorMessage::PfxGenerated(res)),
    )
}

fn render_creator_output(
    creator: &PdfSignCreatorState,
    lang: ResolvedLanguage,
) -> Result<CreatorOutput, String> {
    match creator.tab {
        CreatorTab::Stamp => {
            let fields = creator.stamp_fields();
            let facsimile = creator.render_optional_facsimile();
            let rendered =
                render_stamp_rgba(&fields, active_stamp_labels(lang), facsimile.as_ref())
                    .map_err(|err| err.to_string())?;
            let auto_name = if !creator.owner.trim().is_empty() {
                creator.owner.trim().to_string()
            } else if !creator.organization.trim().is_empty() {
                creator.organization.trim().to_string()
            } else if !creator.title_top.trim().is_empty() {
                creator.title_top.trim().to_string()
            } else {
                t!("sign.default_stamp_name").into_owned()
            };
            Ok(CreatorOutput {
                frame: rendered,
                kind: SignatureKind::Stamp,
                stamp: Some(fields),
                facsimile,
                fallback_name: auto_name,
            })
        }
        CreatorTab::Draw => {
            let rendered = if !creator.strokes.is_empty() {
                render_drawn_strokes_rgba(
                    creator.strokes.as_slice(),
                    &creator.color_hex,
                    f32::from(creator.draw_width),
                    DRAW_CANVAS_ASPECT,
                )
                .map_err(|err| err.to_string())?
            } else if let Some(existing) = &creator.existing_drawn_frame {
                existing.clone()
            } else {
                return Err(t!("sign.err_empty_draw").into_owned());
            };
            Ok(CreatorOutput {
                frame: rendered,
                kind: SignatureKind::Drawn,
                stamp: None,
                facsimile: None,
                fallback_name: t!("sign.default_drawn_name").into_owned(),
            })
        }
        CreatorTab::Image => {
            let Some(frame) = creator.imported_image.clone() else {
                return Err(t!("sign.err_empty_image").into_owned());
            };
            Ok(CreatorOutput {
                frame,
                kind: SignatureKind::Image,
                stamp: None,
                facsimile: None,
                fallback_name: t!("sign.default_image_name").into_owned(),
            })
        }
    }
}

fn pick_file_task(
    generation: u64,
    label: &'static str,
    exts: &'static [&'static str],
    wrap: fn(u64, Option<PathBuf>) -> PdfSignCreatorMessage,
) -> Task<Message> {
    Task::perform(
        async move {
            rfd::AsyncFileDialog::new()
                .add_filter(label, exts)
                .pick_file()
                .await
                .map(|handle| handle.path().to_path_buf())
        },
        move |picked| wrap_msg(wrap(generation, picked)),
    )
}

impl KadrjApp {
    pub(crate) fn open_pdf_sign_creator(&mut self) {
        let lang = self.config.resolved_language();
        let mut state = PdfSignCreatorState::new_for_language(lang);
        state.remove_white_bg = self.pdf_sign.import_remove_white_bg;
        self.pdf_sign.creator = Some(state);
    }

    pub(crate) fn open_pdf_sign_editor(&mut self, profile_id: &str) {
        let lang = self.config.resolved_language();
        let Some(profile) = self.pdf_sign.store.get(profile_id).cloned() else {
            return;
        };
        let existing_frame =
            self.pdf_sign.frames.get(profile_id).cloned().or_else(|| {
                load_signature_png(&self.pdf_sign.store.profile_image_path(&profile)).ok()
            });
        let facsimile = self
            .pdf_sign
            .facsimiles
            .get(profile_id)
            .cloned()
            .or_else(|| {
                self.pdf_sign
                    .store
                    .profile_facsimile_path(&profile)
                    .and_then(|path| load_signature_png(&path).ok())
            });
        let mut state =
            PdfSignCreatorState::from_existing_profile(&profile, existing_frame, facsimile, lang);
        state.remove_white_bg = self.pdf_sign.import_remove_white_bg;
        self.pdf_sign.creator = Some(state);
    }

    pub(crate) fn handle_pdf_sign_creator_escape(&mut self) {
        if let Some(creator) = self.pdf_sign.creator.as_mut() {
            if creator.generating_pfx {
                return;
            }
            if creator.cert_mode != CertPanelMode::None {
                if creator.editing_id.is_some() {
                    creator.pending_create_pfx = false;
                }
                creator.close_cert_panel();
                return;
            }
        }
        self.pdf_sign.creator = None;
    }

    fn resolve_creator_save_target(&self, editing_id: Option<&str>) -> CreatorSaveTarget {
        if let Some(existing_id) = editing_id {
            let existing = self.pdf_sign.store.get(existing_id);
            let image_file = existing
                .filter(|p| !p.image_file.is_empty())
                .map_or_else(|| format!("{existing_id}.png"), |p| p.image_file.clone());
            let default_width_ratio = existing
                .map_or(self.config.signatures.default_width_ratio, |p| {
                    p.default_width_ratio
                });
            return CreatorSaveTarget {
                id: existing_id.to_string(),
                image_file,
                old_facsimile_file: existing.and_then(|p| p.facsimile_file.clone()),
                default_width_ratio,
                old_pfx_path: existing.and_then(|p| p.pfx_path.clone()),
            };
        }
        let new_id = generate_signature_id();
        let image_file = format!("{new_id}.png");
        CreatorSaveTarget {
            id: new_id,
            image_file,
            old_facsimile_file: None,
            default_width_ratio: self.config.signatures.default_width_ratio,
            old_pfx_path: None,
        }
    }

    fn persist_profile_facsimile(
        &mut self,
        profile_id: &str,
        old_facsimile_file: Option<&str>,
        facsimile: Option<RgbaFrame>,
    ) -> Result<Option<String>, String> {
        if let Some(fac_frame) = facsimile {
            let file_name = old_facsimile_file
                .filter(|name| !name.is_empty())
                .map_or_else(|| format!("{profile_id}_facsimile.png"), str::to_string);
            let dest = self.pdf_sign.store.dir().join(&file_name);
            save_signature_png(&dest, &fac_frame).map_err(|e| e.to_string())?;
            self.pdf_sign
                .facsimiles
                .insert(profile_id.to_string(), fac_frame);
            return Ok(Some(file_name));
        }
        if let Some(old_name) = old_facsimile_file.filter(|name| !name.is_empty()) {
            let _ = std::fs::remove_file(self.pdf_sign.store.dir().join(old_name));
        }
        self.pdf_sign.facsimiles.remove(profile_id);
        Ok(None)
    }

    fn persist_profile_pfx(
        &mut self,
        profile_id: &str,
        old_pfx_path: Option<PathBuf>,
        attached_bytes: Option<Vec<u8>>,
        attached_password: Option<String>,
        keep_existing: bool,
    ) -> Result<Option<PathBuf>, String> {
        if let Some(bytes) = attached_bytes {
            let rel_path = self
                .pdf_sign
                .store
                .save_profile_pfx(profile_id, &bytes)
                .map_err(|e| e.to_string())?;
            if let Some(pw) = attached_password {
                self.pdf_sign
                    .pfx_passwords
                    .insert(profile_id.to_string(), pw);
            }
            return Ok(Some(rel_path));
        }
        if keep_existing {
            return Ok(old_pfx_path);
        }
        if let Some(old_rel) =
            old_pfx_path.filter(|p| !p.as_os_str().is_empty() && !p.is_absolute())
        {
            let _ = std::fs::remove_file(self.pdf_sign.store.dir().join(old_rel));
        }
        self.pdf_sign.pfx_passwords.remove(profile_id);
        Ok(None)
    }

    fn set_creator_error(&mut self, err: String) {
        if let Some(slot) = self.pdf_sign.creator.as_mut() {
            slot.error = Some(err);
        }
    }

    fn save_pdf_sign_creator(&mut self) -> Task<Message> {
        let lang = self.config.resolved_language();
        let Some(creator) = self.pdf_sign.creator.as_ref() else {
            return Task::none();
        };
        if creator.generating_pfx {
            return Task::none();
        }
        if let Err(err) = render_creator_output(creator, lang) {
            self.set_creator_error(err);
            return Task::none();
        }
        if creator.pending_create_pfx && creator.attached_pfx_bytes.is_none() {
            return self
                .pdf_sign
                .creator
                .as_mut()
                .map_or_else(Task::none, start_generate_pfx);
        }
        self.finish_save_pdf_sign_creator();
        Task::none()
    }

    fn finish_save_pdf_sign_creator(&mut self) {
        let lang = self.config.resolved_language();
        let Some(creator) = self.pdf_sign.creator.as_ref() else {
            return;
        };
        if creator.generating_pfx {
            return;
        }
        let output = match render_creator_output(creator, lang) {
            Ok(out) => out,
            Err(err) => {
                self.set_creator_error(err);
                return;
            }
        };
        let name = if creator.profile_name.trim().is_empty() {
            output.fallback_name
        } else {
            creator.profile_name.trim().to_string()
        };
        let attached_pfx_bytes = creator.attached_pfx_bytes.clone();
        let attached_pfx_password = creator.attached_pfx_password.clone();
        let keep_existing_pfx = creator.keep_existing_pfx;
        let target = self.resolve_creator_save_target(creator.editing_id.as_deref());
        let facsimile_file = match self.persist_profile_facsimile(
            &target.id,
            target.old_facsimile_file.as_deref(),
            output.facsimile,
        ) {
            Ok(file) => file,
            Err(err) => {
                self.set_creator_error(err);
                return;
            }
        };
        let pfx_path = match self.persist_profile_pfx(
            &target.id,
            target.old_pfx_path,
            attached_pfx_bytes,
            attached_pfx_password,
            keep_existing_pfx,
        ) {
            Ok(path) => path,
            Err(err) => {
                self.set_creator_error(err);
                return;
            }
        };
        let profile = SignatureProfile {
            id: target.id.clone(),
            name,
            kind: output.kind,
            image_file: target.image_file,
            facsimile_file,
            default_width_ratio: target.default_width_ratio,
            stamp: output.stamp,
            pfx_path,
        };
        let dest_png = self.pdf_sign.store.profile_image_path(&profile);
        if let Err(err) = save_signature_png(&dest_png, &output.frame)
            .map_err(|e| e.to_string())
            .and_then(|()| {
                self.pdf_sign
                    .store
                    .upsert(profile)
                    .map_err(|e| e.to_string())
            })
        {
            self.set_creator_error(err);
            return;
        }
        let target_page = self
            .pdf_sign
            .placed
            .as_ref()
            .map_or(self.current_page, |p| p.page_index);
        self.pdf_sign.cache_profile_frame(&target.id, output.frame);
        self.pdf_sign.active_profile_id = Some(target.id.clone());
        self.config.signatures.last_profile_id = Some(target.id.clone());
        self.persist();
        self.pdf_sign.creator = None;
        self.place_signature_for_profile(&target.id, target_page);
    }

    fn handle_pick_pfx_picked(
        &mut self,
        gen_id: u64,
        picked: Option<PathBuf>,
        lang: ResolvedLanguage,
    ) {
        if self.pdf_sign.dialog_generation == Some(gen_id) {
            self.pdf_sign.dialog_generation = None;
        }
        let Some(src_path) = picked else {
            return;
        };
        let Some(creator) = self.pdf_sign.creator.as_mut() else {
            return;
        };
        let bytes = match std::fs::read(&src_path) {
            Ok(b) => b,
            Err(err) => {
                creator.cert_error = Some(err.to_string());
                return;
            }
        };
        match load_pfx_identity(&bytes, "") {
            Ok(identity) => {
                creator.apply_cert_info(&identity.info, lang);
                creator.attached_pfx_bytes = Some(bytes);
                creator.attached_pfx_password = Some(String::new());
                creator.pending_create_pfx = false;
                creator.keep_existing_pfx = false;
                creator.cert_summary = Some(format_cert_summary(&identity.info));
                creator.close_cert_panel();
                creator.refresh_stamp_preview(lang);
            }
            Err(CryptoError::WrongPassword) => {
                creator.pending_import_pfx_bytes = Some(bytes);
                creator.cert_mode = CertPanelMode::ImportPfxPassword;
                creator.cert_pass.clear();
                creator.cert_error = None;
            }
            Err(err) => {
                creator.cert_error = Some(err.to_string());
            }
        }
    }

    fn handle_pick_sig_info_picked(
        &mut self,
        gen_id: u64,
        picked: Option<PathBuf>,
        lang: ResolvedLanguage,
    ) {
        if self.pdf_sign.dialog_generation == Some(gen_id) {
            self.pdf_sign.dialog_generation = None;
        }
        let Some(src_path) = picked else {
            return;
        };
        let Some(creator) = self.pdf_sign.creator.as_mut() else {
            return;
        };
        match std::fs::read(&src_path)
            .map_err(|e| e.to_string())
            .and_then(|bytes| parse_cms_signature_bytes(&bytes).map_err(|e| e.to_string()))
        {
            Ok(sig_info) => {
                creator.apply_cert_info(&sig_info.cert, lang);
                creator.cert_error = None;
                creator.refresh_stamp_preview(lang);
            }
            Err(err) => {
                creator.cert_error = Some(err);
            }
        }
    }

    fn handle_pick_facsimile_picked(
        &mut self,
        gen_id: u64,
        picked: Option<PathBuf>,
        lang: ResolvedLanguage,
    ) {
        if self.pdf_sign.dialog_generation == Some(gen_id) {
            self.pdf_sign.dialog_generation = None;
        }
        let Some(src_path) = picked else {
            return;
        };
        let remove_bg = self
            .pdf_sign
            .creator
            .as_ref()
            .map_or(self.pdf_sign.import_remove_white_bg, |c| c.remove_white_bg);
        match prepare_image_signature_rgba(&src_path, remove_bg) {
            Ok(frame) => {
                if let Some(creator) = self.pdf_sign.creator.as_mut() {
                    creator.imported_facsimile = Some(frame);
                    creator.imported_facsimile_path = Some(src_path);
                    creator.strokes.clear();
                    creator.error = None;
                    creator.refresh_stamp_preview(lang);
                }
            }
            Err(err) => self.set_creator_error(err.to_string()),
        }
    }

    fn handle_pick_profile_image_picked(&mut self, gen_id: u64, picked: Option<PathBuf>) {
        if self.pdf_sign.dialog_generation == Some(gen_id) {
            self.pdf_sign.dialog_generation = None;
        }
        let Some(src_path) = picked else {
            return;
        };
        let remove_bg = self
            .pdf_sign
            .creator
            .as_ref()
            .map_or(self.pdf_sign.import_remove_white_bg, |c| c.remove_white_bg);
        match prepare_image_signature_rgba(&src_path, remove_bg) {
            Ok(frame) => {
                if let Some(creator) = self.pdf_sign.creator.as_mut() {
                    creator.set_imported_image(frame);
                    creator.imported_image_path = Some(src_path);
                    creator.error = None;
                }
            }
            Err(err) => self.set_creator_error(err.to_string()),
        }
    }

    fn toggle_creator_remove_white_bg(&mut self, lang: ResolvedLanguage) {
        self.pdf_sign.import_remove_white_bg = !self.pdf_sign.import_remove_white_bg;
        let remove_bg = self.pdf_sign.import_remove_white_bg;
        let Some(creator) = self.pdf_sign.creator.as_mut() else {
            return;
        };
        creator.remove_white_bg = remove_bg;
        if let Some(img_path) = creator.imported_image_path.clone()
            && let Ok(frame) = prepare_image_signature_rgba(&img_path, remove_bg)
        {
            creator.set_imported_image(frame);
        }
        if let Some(fac_path) = creator.imported_facsimile_path.clone()
            && let Ok(frame) = prepare_image_signature_rgba(&fac_path, remove_bg)
        {
            creator.imported_facsimile = Some(frame);
            creator.refresh_stamp_preview(lang);
        }
    }

    fn handle_pfx_generated(
        &mut self,
        result: Result<Box<GeneratedPfxResult>, String>,
        lang: ResolvedLanguage,
    ) {
        let Some(creator) = self.pdf_sign.creator.as_mut() else {
            return;
        };
        creator.generating_pfx = false;
        let finish_save = std::mem::take(&mut creator.pending_save_after_pfx);
        match result {
            Ok(boxed) => {
                let generated = *boxed;
                creator.apply_generated_cert_info(&generated.info, lang);
                creator.attached_pfx_bytes = Some(generated.pfx_bytes);
                creator.attached_pfx_password = Some(generated.password);
                creator.pending_create_pfx = false;
                creator.keep_existing_pfx = false;
                creator.cert_summary = Some(format_cert_summary(&generated.info));
                creator.close_cert_panel();
                creator.refresh_stamp_preview(lang);
                if finish_save {
                    self.finish_save_pdf_sign_creator();
                }
            }
            Err(err) => {
                creator.error = Some(err.clone());
                creator.cert_error = Some(err);
            }
        }
    }

    fn advance_creator_wizard_step(&mut self, lang: ResolvedLanguage) {
        let Some(creator) = self.pdf_sign.creator.as_mut() else {
            return;
        };
        creator.error = None;
        creator.cert_error = None;
        match creator.step {
            WizardStep::Scenario => {
                creator.step = WizardStep::Details;
            }
            WizardStep::Details => {
                if creator.scenario == CreatorScenario::NewPfx
                    && creator.attached_pfx_bytes.is_none()
                    && let Err(err) = validate_new_pfx_fields(creator)
                {
                    creator.cert_error = Some(err.clone());
                    creator.error = Some(err);
                    return;
                }
                creator.step = WizardStep::Appearance;
                creator.refresh_stamp_preview(lang);
            }
            WizardStep::Appearance => {}
        }
    }

    fn step_back_creator_wizard(&mut self) {
        let Some(creator) = self.pdf_sign.creator.as_mut() else {
            return;
        };
        creator.error = None;
        creator.cert_error = None;
        creator.step = match creator.step {
            WizardStep::Scenario | WizardStep::Details => WizardStep::Scenario,
            WizardStep::Appearance => WizardStep::Details,
        };
    }

    fn start_creator_file_picker(
        &mut self,
        label: &'static str,
        exts: &'static [&'static str],
        wrap: fn(u64, Option<PathBuf>) -> PdfSignCreatorMessage,
    ) -> Task<Message> {
        if self.pdf_sign.is_busy() {
            return Task::none();
        }
        let generation = self.media_generation;
        self.pdf_sign.dialog_generation = Some(generation);
        pick_file_task(generation, label, exts, wrap)
    }

    pub(crate) fn handle_pdf_sign_creator_message(
        &mut self,
        msg: PdfSignCreatorMessage,
    ) -> Task<Message> {
        let lang = self.config.resolved_language();
        match msg {
            PdfSignCreatorMessage::Close => {
                if self
                    .pdf_sign
                    .creator
                    .as_ref()
                    .is_none_or(|c| !c.generating_pfx)
                {
                    self.pdf_sign.creator = None;
                }
                Task::none()
            }
            PdfSignCreatorMessage::NextStep => {
                self.advance_creator_wizard_step(lang);
                Task::none()
            }
            PdfSignCreatorMessage::PrevStep => {
                self.step_back_creator_wizard();
                Task::none()
            }
            PdfSignCreatorMessage::ImportBundleFromWizard => {
                self.pdf_sign.creator = None;
                self.start_import_signature_profile()
            }
            PdfSignCreatorMessage::Save => self.save_pdf_sign_creator(),
            PdfSignCreatorMessage::PfxGenerated(result) => {
                self.handle_pfx_generated(result, lang);
                Task::none()
            }
            PdfSignCreatorMessage::PickFacsimileStart => self.start_creator_file_picker(
                "Images",
                &["png", "jpg", "jpeg", "webp", "bmp"],
                PdfSignCreatorMessage::PickFacsimilePicked,
            ),
            PdfSignCreatorMessage::PickFacsimilePicked(gen_id, picked) => {
                self.handle_pick_facsimile_picked(gen_id, picked, lang);
                Task::none()
            }
            PdfSignCreatorMessage::PickProfileImageStart => self.start_creator_file_picker(
                "Images",
                &["png", "jpg", "jpeg", "webp", "bmp"],
                PdfSignCreatorMessage::PickProfileImagePicked,
            ),
            PdfSignCreatorMessage::PickProfileImagePicked(gen_id, picked) => {
                self.handle_pick_profile_image_picked(gen_id, picked);
                Task::none()
            }
            PdfSignCreatorMessage::ToggleRemoveWhiteBg => {
                self.toggle_creator_remove_white_bg(lang);
                Task::none()
            }
            PdfSignCreatorMessage::PickPfxStart => self.start_creator_file_picker(
                "PKCS#12 (*.pfx, *.p12)",
                &["pfx", "p12"],
                PdfSignCreatorMessage::PickPfxPicked,
            ),
            PdfSignCreatorMessage::PickPfxPicked(gen_id, picked) => {
                self.handle_pick_pfx_picked(gen_id, picked, lang);
                Task::none()
            }
            PdfSignCreatorMessage::PickSigInfoStart => self.start_creator_file_picker(
                "Signature (*.sig, *.p7s)",
                &["sig", "p7s"],
                PdfSignCreatorMessage::PickSigInfoPicked,
            ),
            PdfSignCreatorMessage::PickSigInfoPicked(gen_id, picked) => {
                self.handle_pick_sig_info_picked(gen_id, picked, lang);
                Task::none()
            }
            other => {
                if let Some(creator) = self.pdf_sign.creator.as_mut() {
                    creator.error = None;
                    if apply_creator_field_message(creator, other, lang) {
                        creator.refresh_stamp_preview(lang);
                    }
                }
                Task::none()
            }
        }
    }
}
