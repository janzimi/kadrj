//! Interactive signature profile creator modal (`Stamp` with 4 templates and live preview +
//! freehand `Draw` canvas) saving `PNG` assets into `SignatureStore`.

mod cert_view;
mod draw_view;
mod stamp_view;

use std::path::PathBuf;

use iced::alignment::Vertical;
use iced::widget::image::Handle as ImageHandle;
use iced::widget::{row, text};
use iced::{Element, Size, Task};
use kadrj_platform::{
    DEFAULT_STAMP_FONT_SCALE_PCT, MAX_STAMP_FONT_SCALE_PCT, MIN_STAMP_FONT_SCALE_PCT,
    ResolvedLanguage, SignatureKind, SignatureProfile, StampFields, StampTemplate,
    current_signing_timestamp,
};
use kadrj_resizer::{
    CertInfo, CryptoError, SelfSignedCertParams, generate_pfx_bundle, load_pfx_identity,
    parse_cms_signature_bytes,
};
use kadrj_ui::{
    ButtonTone, IconName, ModalDialogSpec, SegmentedOption, UiTheme, action_button,
    modal_dialog_custom, segmented_control,
};
use kadrj_viewer::{
    DEFAULT_STROKE_MIN_DIST, RgbaFrame, SIGNATURE_COLOR_PRESETS, StampLabels, StrokeBuffer,
    generate_signature_id, load_signature_png, normalize_signature_color,
    prepare_image_signature_rgba, render_drawn_strokes_rgba, render_stamp_rgba, save_signature_png,
};
use rust_i18n::t;

use self::draw_view::view_draw_tab;
use self::stamp_view::{labeled_field, view_stamp_tab};
use super::PdfSignMessage;
use crate::app::{KadrjApp, Message};

const DRAW_CANVAS_ASPECT: f32 = 2.4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreatorTab {
    Stamp,
    Draw,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CertPanelMode {
    None,
    CreatePfx,
    ImportPfxPassword,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StampPreset {
    CopyTrue,
    Approved,
    Agreed,
    SimpleSign,
}

impl StampPreset {
    const ALL: &'static [Self] = &[
        Self::CopyTrue,
        Self::Approved,
        Self::Agreed,
        Self::SimpleSign,
    ];

    const fn label_key(self) -> &'static str {
        match self {
            Self::CopyTrue => "sign.preset_copy",
            Self::Approved => "sign.preset_approved",
            Self::Agreed => "sign.preset_agreed",
            Self::SimpleSign => "sign.preset_simple",
        }
    }

    const fn header_lines(self, lang: ResolvedLanguage) -> (&'static str, &'static str) {
        match (self, lang) {
            (Self::CopyTrue, ResolvedLanguage::Ru) => ("КОПИЯ ВЕРНА", ""),
            (Self::CopyTrue, ResolvedLanguage::En) => ("CERTIFIED COPY", ""),
            (Self::Approved, ResolvedLanguage::Ru) => ("УТВЕРЖДЕНО", ""),
            (Self::Approved, ResolvedLanguage::En) => ("APPROVED", ""),
            (Self::Agreed, ResolvedLanguage::Ru) => ("СОГЛАСОВАНО", ""),
            (Self::Agreed, ResolvedLanguage::En) => ("AGREED", ""),
            (Self::SimpleSign, ResolvedLanguage::Ru) => {
                ("ДОКУМЕНТ ПОДПИСАН", "ЭЛЕКТРОННОЙ ПОДПИСЬЮ")
            }
            (Self::SimpleSign, ResolvedLanguage::En) => {
                ("DOCUMENT SIGNED", "WITH ELECTRONIC SIGNATURE")
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StampFontPreset {
    Small,
    Normal,
    Large,
}

impl StampFontPreset {
    const fn scale_pct(self) -> u8 {
        match self {
            Self::Small => 85,
            Self::Normal => 100,
            Self::Large => 120,
        }
    }

    const fn from_scale_pct(pct: u8) -> Self {
        if pct == 0 {
            Self::Normal
        } else if pct <= 92 {
            Self::Small
        } else if pct >= 112 {
            Self::Large
        } else {
            Self::Normal
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StampFieldToggle {
    Owner,
    Position,
    Organization,
    Date,
    Certificate,
    Validity,
    Issuer,
    Note,
}

impl StampFieldToggle {
    const ROW_MAIN: &'static [Self] =
        &[Self::Owner, Self::Position, Self::Organization, Self::Date];
    const ROW_META: &'static [Self] =
        &[Self::Certificate, Self::Validity, Self::Issuer, Self::Note];

    const fn label_key(self) -> &'static str {
        match self {
            Self::Owner => "sign.chip_owner",
            Self::Position => "sign.chip_position",
            Self::Organization => "sign.chip_organization",
            Self::Date => "sign.chip_date",
            Self::Certificate => "sign.chip_certificate",
            Self::Validity => "sign.chip_validity",
            Self::Issuer => "sign.chip_issuer",
            Self::Note => "sign.chip_note",
        }
    }
}

#[derive(Debug, Clone)]
pub enum PdfSignCreatorMessage {
    Close,
    SetTab(CreatorTab),
    ApplyPreset(StampPreset),
    NameChanged(String),
    TitleTopChanged(String),
    TitleSubChanged(String),
    OwnerChanged(String),
    PositionChanged(String),
    OrganizationChanged(String),
    CertificateChanged(String),
    ValidityChanged(String),
    IssuerChanged(String),
    NoteChanged(String),
    ToggleField(StampFieldToggle),
    ToggleExtraFields,
    SetColorHex(String),
    SetColorHexInput(String),
    SetFontPreset(StampFontPreset),
    SetTemplate(StampTemplate),
    PickFacsimileStart,
    PickFacsimilePicked(u64, Option<PathBuf>),
    ClearFacsimile,
    SetDrawWidth(u8),
    DrawStart(f32, f32),
    DrawMove(f32, f32),
    DrawEnd,
    UndoStroke,
    ClearStrokes,
    OpenCertWizard,
    CancelCertPanel,
    CertOrgUnitChanged(String),
    CertValidityYearsChanged(u32),
    CertPasswordChanged(String),
    CertPasswordConfirmChanged(String),
    GeneratePfxConfirm,
    PickPfxStart,
    PickPfxPicked(u64, Option<PathBuf>),
    UnlockPickedPfx,
    PickSigInfoStart,
    PickSigInfoPicked(u64, Option<PathBuf>),
    DetachCert,
    Save,
}

#[derive(Debug, Clone)]
pub(crate) struct PdfSignCreatorState {
    pub(crate) editing_id: Option<String>,
    pub(crate) tab: CreatorTab,
    pub(crate) active_preset: Option<StampPreset>,
    pub(crate) profile_name: String,
    pub(crate) title_top: String,
    pub(crate) title_sub: String,
    pub(crate) owner: String,
    pub(crate) position: String,
    pub(crate) organization: String,
    pub(crate) certificate: String,
    pub(crate) validity: String,
    pub(crate) issuer: String,
    pub(crate) include_signed_date: bool,
    pub(crate) preview_signed_date: String,
    pub(crate) note: String,
    pub(crate) show_owner: bool,
    pub(crate) show_position: bool,
    pub(crate) show_organization: bool,
    pub(crate) show_certificate: bool,
    pub(crate) show_issuer: bool,
    pub(crate) show_validity: bool,
    pub(crate) show_note: bool,
    pub(crate) show_extra_fields: bool,
    pub(crate) color_hex: String,
    pub(crate) color_hex_input: String,
    pub(crate) font_scale_pct: u8,
    pub(crate) template: StampTemplate,
    pub(crate) strokes: StrokeBuffer,
    pub(crate) draw_width: u8,
    pub(crate) imported_facsimile: Option<RgbaFrame>,
    pub(crate) cert_mode: CertPanelMode,
    pub(crate) attached_pfx_bytes: Option<Vec<u8>>,
    pub(crate) attached_pfx_password: Option<String>,
    pub(crate) keep_existing_pfx: bool,
    pub(crate) cert_summary: Option<String>,
    pub(crate) pending_import_pfx_bytes: Option<Vec<u8>>,
    pub(crate) cert_pass: String,
    pub(crate) cert_pass_confirm: String,
    pub(crate) cert_org_unit: String,
    pub(crate) cert_validity_years: u32,
    pub(crate) cert_error: Option<String>,
    pub(crate) preview_handle: Option<ImageHandle>,
    pub(crate) error: Option<String>,
}

fn active_stamp_labels(lang: ResolvedLanguage) -> StampLabels<'static> {
    match lang {
        ResolvedLanguage::Ru => StampLabels::RU,
        ResolvedLanguage::En => StampLabels::EN,
    }
}

fn parse_exact_hex_color(raw: &str) -> Option<String> {
    let clean = raw.trim().trim_start_matches('#');
    if clean.len() == 6 && clean.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(format!("#{}", clean.to_ascii_uppercase()))
    } else {
        None
    }
}

fn format_cert_summary(info: &CertInfo) -> String {
    if info.owner_name.trim().is_empty() {
        format!("PFX · {}", info.serial_hex)
    } else {
        format!("PFX · {}", info.owner_name.trim())
    }
}

impl PdfSignCreatorState {
    #[must_use]
    pub(crate) fn new_for_language(lang: ResolvedLanguage) -> Self {
        let preset = StampPreset::CopyTrue;
        let (title_top, title_sub) = preset.header_lines(lang);
        let default_color = SIGNATURE_COLOR_PRESETS[0].0.to_string();
        let mut state = Self {
            editing_id: None,
            tab: CreatorTab::Stamp,
            active_preset: Some(preset),
            profile_name: String::new(),
            title_top: title_top.to_string(),
            title_sub: title_sub.to_string(),
            owner: String::new(),
            position: String::new(),
            organization: String::new(),
            certificate: String::new(),
            validity: String::new(),
            issuer: String::new(),
            include_signed_date: false,
            preview_signed_date: current_signing_timestamp(),
            note: String::new(),
            show_owner: true,
            show_position: true,
            show_organization: true,
            show_certificate: true,
            show_issuer: true,
            show_validity: true,
            show_note: true,
            show_extra_fields: false,
            color_hex_input: default_color.clone(),
            color_hex: default_color,
            font_scale_pct: DEFAULT_STAMP_FONT_SCALE_PCT,
            template: StampTemplate::Classic,
            strokes: StrokeBuffer::new(),
            draw_width: 7,
            imported_facsimile: None,
            cert_mode: CertPanelMode::None,
            attached_pfx_bytes: None,
            attached_pfx_password: None,
            keep_existing_pfx: false,
            cert_summary: None,
            pending_import_pfx_bytes: None,
            cert_pass: String::new(),
            cert_pass_confirm: String::new(),
            cert_org_unit: String::new(),
            cert_validity_years: 3,
            cert_error: None,
            preview_handle: None,
            error: None,
        };
        state.refresh_stamp_preview(lang);
        state
    }

    #[must_use]
    pub(crate) fn from_existing_profile(
        profile: &SignatureProfile,
        facsimile: Option<RgbaFrame>,
        lang: ResolvedLanguage,
    ) -> Option<Self> {
        let fields = profile.stamp.as_ref()?;
        let mut header_lines = fields.header.lines();
        let title_top = header_lines.next().unwrap_or_default().trim().to_string();
        let title_sub = header_lines.next().unwrap_or_default().trim().to_string();
        let active_preset = StampPreset::ALL.iter().copied().find(|preset| {
            let (top, sub) = preset.header_lines(lang);
            top == title_top && sub == title_sub
        });
        let include_signed_date =
            fields.include_signed_date || !fields.signed_date.trim().is_empty();
        let preview_signed_date = if fields.signed_date.trim().is_empty() {
            current_signing_timestamp()
        } else {
            fields.signed_date.clone()
        };
        let normalized_color = normalize_signature_color(&fields.color_hex);
        let font_scale_pct = if fields.font_scale_pct == 0 {
            DEFAULT_STAMP_FONT_SCALE_PCT
        } else {
            fields
                .font_scale_pct
                .clamp(MIN_STAMP_FONT_SCALE_PCT, MAX_STAMP_FONT_SCALE_PCT)
        };
        let keep_existing_pfx = profile.pfx_path.is_some();
        let cert_summary = keep_existing_pfx.then(|| {
            if fields.owner.trim().is_empty() {
                "PFX".to_string()
            } else {
                format!("PFX · {}", fields.owner.trim())
            }
        });
        let mut state = Self {
            editing_id: Some(profile.id.clone()),
            tab: CreatorTab::Stamp,
            active_preset,
            profile_name: profile.name.clone(),
            title_top,
            title_sub,
            owner: fields.owner.clone(),
            position: fields.position.clone(),
            organization: fields.organization.clone(),
            certificate: fields.certificate.clone(),
            validity: fields.validity.clone(),
            issuer: fields.issuer.clone(),
            include_signed_date,
            preview_signed_date,
            note: fields.note.clone(),
            show_owner: fields.show_owner,
            show_position: fields.show_position,
            show_organization: fields.show_organization,
            show_certificate: fields.show_certificate,
            show_issuer: fields.show_issuer,
            show_validity: fields.show_validity,
            show_note: fields.show_note,
            show_extra_fields: false,
            color_hex_input: normalized_color.clone(),
            color_hex: normalized_color,
            font_scale_pct,
            template: fields.template,
            strokes: StrokeBuffer::new(),
            draw_width: 7,
            imported_facsimile: facsimile,
            cert_mode: CertPanelMode::None,
            attached_pfx_bytes: None,
            attached_pfx_password: None,
            keep_existing_pfx,
            cert_summary,
            pending_import_pfx_bytes: None,
            cert_pass: String::new(),
            cert_pass_confirm: String::new(),
            cert_org_unit: String::new(),
            cert_validity_years: 3,
            cert_error: None,
            preview_handle: None,
            error: None,
        };
        state.show_extra_fields = state.extra_fields_filled_count() > 0;
        state.refresh_stamp_preview(lang);
        Some(state)
    }

    pub(crate) const fn has_attached_pfx(&self) -> bool {
        self.attached_pfx_bytes.is_some() || self.keep_existing_pfx
    }

    pub(crate) fn apply_cert_info(&mut self, info: &CertInfo, lang: ResolvedLanguage) {
        let (top, sub) = StampPreset::SimpleSign.header_lines(lang);
        self.title_top = top.to_string();
        self.title_sub = sub.to_string();
        self.active_preset = Some(StampPreset::SimpleSign);
        self.certificate.clone_from(&info.serial_hex);
        self.owner.clone_from(&info.owner_name);
        self.position = info.display_position().to_string();
        self.organization.clone_from(&info.organization);
        self.issuer.clone_from(&info.issuer_name);
        self.validity.clone_from(&info.validity_gost);
        self.include_signed_date = true;
        self.preview_signed_date = current_signing_timestamp();
        self.show_extra_fields = self.extra_fields_filled_count() > 0;
    }

    fn extra_fields_filled_count(&self) -> usize {
        usize::from(!self.organization.trim().is_empty())
            + usize::from(!self.certificate.trim().is_empty())
            + usize::from(!self.validity.trim().is_empty())
            + usize::from(!self.issuer.trim().is_empty())
            + usize::from(!self.note.trim().is_empty())
    }

    const fn is_field_visible(&self, field: StampFieldToggle) -> bool {
        match field {
            StampFieldToggle::Owner => self.show_owner,
            StampFieldToggle::Position => self.show_position,
            StampFieldToggle::Organization => self.show_organization,
            StampFieldToggle::Date => self.include_signed_date,
            StampFieldToggle::Certificate => self.show_certificate,
            StampFieldToggle::Validity => self.show_validity,
            StampFieldToggle::Issuer => self.show_issuer,
            StampFieldToggle::Note => self.show_note,
        }
    }

    #[must_use]
    pub(crate) fn stamp_fields(&self) -> StampFields {
        let header = if self.title_sub.trim().is_empty() {
            self.title_top.trim().to_string()
        } else {
            format!("{}\n{}", self.title_top.trim(), self.title_sub.trim())
        };
        StampFields {
            header,
            owner: self.owner.clone(),
            position: self.position.clone(),
            organization: self.organization.clone(),
            signed_date: String::new(),
            note: self.note.clone(),
            certificate: self.certificate.clone(),
            issuer: self.issuer.clone(),
            validity: self.validity.clone(),
            color_hex: normalize_signature_color(&self.color_hex),
            template: self.template,
            include_signed_date: self.include_signed_date,
            font_scale_pct: self.font_scale_pct,
            show_owner: self.show_owner,
            show_position: self.show_position,
            show_organization: self.show_organization,
            show_certificate: self.show_certificate,
            show_issuer: self.show_issuer,
            show_validity: self.show_validity,
            show_note: self.show_note,
        }
    }

    fn preview_stamp_fields(&self) -> StampFields {
        let mut fields = self.stamp_fields();
        if self.include_signed_date {
            fields.signed_date.clone_from(&self.preview_signed_date);
        }
        fields
    }

    fn render_optional_facsimile(&self) -> Option<RgbaFrame> {
        if self.template != StampTemplate::Combined {
            return None;
        }
        if let Some(frame) = &self.imported_facsimile {
            return Some(frame.clone());
        }
        if self.strokes.is_empty() {
            return None;
        }
        render_drawn_strokes_rgba(
            self.strokes.as_slice(),
            &self.color_hex,
            f32::from(self.draw_width),
            DRAW_CANVAS_ASPECT,
        )
        .ok()
    }

    pub(crate) fn refresh_stamp_preview(&mut self, lang: ResolvedLanguage) {
        let fields = self.preview_stamp_fields();
        let facsimile = self.render_optional_facsimile();
        if let Ok(frame) = render_stamp_rgba(&fields, active_stamp_labels(lang), facsimile.as_ref())
        {
            self.preview_handle = Some(ImageHandle::from_rgba(
                frame.width,
                frame.height,
                frame.into_pixels_vec(),
            ));
        }
    }
}

pub(super) fn wrap_msg(msg: PdfSignCreatorMessage) -> Message {
    Message::PdfSign(PdfSignMessage::Creator(msg))
}

fn msg_name(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::NameChanged(val))
}

fn view_creator_body<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
    modal_height: f32,
    busy: bool,
) -> Element<'a, Message> {
    let tab_opts = [
        SegmentedOption::new(CreatorTab::Stamp, t!("sign.tab_stamp")),
        SegmentedOption::new(CreatorTab::Draw, t!("sign.tab_draw")),
    ];
    let name_ph = t!("sign.profile_name_ph").into_owned();
    let active_body = match creator.tab {
        CreatorTab::Stamp => view_stamp_tab(creator, ui, modal_height, busy),
        CreatorTab::Draw => view_draw_tab(creator, ui, modal_height),
    };
    let mut content = iced::widget::Column::new().spacing(10);
    if creator.editing_id.is_none() || creator.template == StampTemplate::Combined {
        content = content.push(segmented_control(ui, &tab_opts, &creator.tab, |tab| {
            wrap_msg(PdfSignCreatorMessage::SetTab(tab))
        }));
    }
    content = content
        .push(labeled_field(
            ui,
            "sign.profile_name",
            &creator.profile_name,
            &name_ph,
            msg_name,
        ))
        .push(active_body);
    if let Some(err) = &creator.error {
        content = content.push(
            text(err)
                .size(ui.tokens.text.caption)
                .color(ui.palette.danger.to_iced()),
        );
    }
    content.into()
}

#[must_use]
pub fn view_pdf_sign_creator_dialog<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
    window_size: Size,
    busy: bool,
) -> Element<'a, Message> {
    let modal_width = ui
        .tokens
        .scaled(600.0)
        .min((window_size.width - 32.0).max(320.0));
    let modal_height = ui
        .tokens
        .scaled(640.0)
        .min((window_size.height - 32.0).max(260.0));
    let content = view_creator_body(creator, ui, modal_height, busy);
    let (title_key, primary_key, primary_icon) = if creator.editing_id.is_some() {
        ("sign.editor_title", "file.save", IconName::Save)
    } else {
        (
            "sign.creator_title",
            "sign.create_action_btn",
            IconName::Check,
        )
    };
    let header_actions = row![
        action_button(
            ui,
            t!("edit.cancel"),
            None,
            ButtonTone::Secondary,
            Some(wrap_msg(PdfSignCreatorMessage::Close)),
        ),
        action_button(
            ui,
            t!(primary_key),
            Some(primary_icon),
            ButtonTone::Primary,
            Some(wrap_msg(PdfSignCreatorMessage::Save)),
        ),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    modal_dialog_custom(
        ui,
        ModalDialogSpec {
            title: t!(title_key).into_owned(),
            title_icon: Some(IconName::Check),
            header_actions: Some(header_actions.into()),
            body: content,
            footer: None,
            on_close: Some((
                wrap_msg(PdfSignCreatorMessage::Close),
                t!("btn.close").into_owned(),
            )),
            max_width: Some(modal_width),
            max_height: Some(modal_height),
        },
    )
}

fn apply_draw_message(creator: &mut PdfSignCreatorState, msg: &PdfSignCreatorMessage) {
    match msg {
        PdfSignCreatorMessage::SetDrawWidth(width) => {
            creator.draw_width = (*width).clamp(2, 20);
        }
        PdfSignCreatorMessage::DrawStart(norm_x, norm_y) => {
            creator.imported_facsimile = None;
            creator.strokes.start_stroke(*norm_x, *norm_y);
        }
        PdfSignCreatorMessage::DrawMove(norm_x, norm_y) => {
            creator
                .strokes
                .push_point(*norm_x, *norm_y, DEFAULT_STROKE_MIN_DIST);
        }
        PdfSignCreatorMessage::UndoStroke => {
            creator.strokes.undo();
        }
        PdfSignCreatorMessage::ClearStrokes => {
            creator.strokes.clear();
        }
        _ => {}
    }
}

fn toggle_stamp_field(creator: &mut PdfSignCreatorState, field: StampFieldToggle) {
    match field {
        StampFieldToggle::Owner => creator.show_owner = !creator.show_owner,
        StampFieldToggle::Position => creator.show_position = !creator.show_position,
        StampFieldToggle::Organization => creator.show_organization = !creator.show_organization,
        StampFieldToggle::Date => {
            creator.include_signed_date = !creator.include_signed_date;
            if creator.include_signed_date {
                creator.preview_signed_date = current_signing_timestamp();
            }
        }
        StampFieldToggle::Certificate => creator.show_certificate = !creator.show_certificate,
        StampFieldToggle::Validity => creator.show_validity = !creator.show_validity,
        StampFieldToggle::Issuer => creator.show_issuer = !creator.show_issuer,
        StampFieldToggle::Note => creator.show_note = !creator.show_note,
    }
}

fn generate_pfx_in_creator(creator: &mut PdfSignCreatorState, lang: ResolvedLanguage) -> bool {
    if creator.owner.trim().is_empty() {
        creator.cert_error = Some(t!("sign.cert_err_empty_owner").into_owned());
        return false;
    }
    if creator.cert_pass != creator.cert_pass_confirm {
        creator.cert_error = Some(t!("sign.cert_err_pass_mismatch").into_owned());
        return false;
    }
    let params = SelfSignedCertParams {
        common_name: creator.owner.trim().to_string(),
        title: creator.position.trim().to_string(),
        organization: creator.organization.trim().to_string(),
        organizational_unit: creator.cert_org_unit.trim().to_string(),
        validity_years: creator.cert_validity_years.clamp(1, 10),
        ..SelfSignedCertParams::default()
    };
    match generate_pfx_bundle(&params, &creator.cert_pass) {
        Ok((pfx_bytes, identity)) => {
            creator.apply_cert_info(&identity.info, lang);
            creator.attached_pfx_bytes = Some(pfx_bytes);
            creator.attached_pfx_password = Some(creator.cert_pass.clone());
            creator.keep_existing_pfx = false;
            creator.cert_summary = Some(format_cert_summary(&identity.info));
            creator.cert_mode = CertPanelMode::None;
            creator.cert_pass.clear();
            creator.cert_pass_confirm.clear();
            creator.cert_error = None;
            true
        }
        Err(err) => {
            creator.cert_error = Some(err.to_string());
            false
        }
    }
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
            creator.keep_existing_pfx = false;
            creator.cert_summary = Some(format_cert_summary(&identity.info));
            creator.pending_import_pfx_bytes = None;
            creator.cert_mode = CertPanelMode::None;
            creator.cert_pass.clear();
            creator.cert_error = None;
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

fn apply_cert_message(
    creator: &mut PdfSignCreatorState,
    msg: &PdfSignCreatorMessage,
    lang: ResolvedLanguage,
) -> Option<bool> {
    match msg {
        PdfSignCreatorMessage::OpenCertWizard => {
            creator.cert_mode = CertPanelMode::CreatePfx;
            creator.cert_pass.clear();
            creator.cert_pass_confirm.clear();
            creator.cert_error = None;
            Some(false)
        }
        PdfSignCreatorMessage::CancelCertPanel => {
            creator.cert_mode = CertPanelMode::None;
            creator.pending_import_pfx_bytes = None;
            creator.cert_pass.clear();
            creator.cert_pass_confirm.clear();
            creator.cert_error = None;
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
        PdfSignCreatorMessage::GeneratePfxConfirm => Some(generate_pfx_in_creator(creator, lang)),
        PdfSignCreatorMessage::UnlockPickedPfx => Some(unlock_picked_pfx_in_creator(creator, lang)),
        PdfSignCreatorMessage::DetachCert => {
            creator.attached_pfx_bytes = None;
            creator.attached_pfx_password = None;
            creator.keep_existing_pfx = false;
            creator.cert_summary = None;
            creator.cert_mode = CertPanelMode::None;
            creator.cert_error = None;
            Some(false)
        }
        _ => None,
    }
}

fn apply_creator_field_message(
    creator: &mut PdfSignCreatorState,
    msg: PdfSignCreatorMessage,
    lang: ResolvedLanguage,
) -> bool {
    if let Some(refresh) = apply_cert_message(creator, &msg, lang) {
        return refresh;
    }
    match msg {
        PdfSignCreatorMessage::SetTab(tab) => {
            creator.tab = tab;
            tab == CreatorTab::Stamp
        }
        PdfSignCreatorMessage::ApplyPreset(preset) => {
            let (top, sub) = preset.header_lines(lang);
            creator.title_top = top.to_string();
            creator.title_sub = sub.to_string();
            creator.active_preset = Some(preset);
            true
        }
        PdfSignCreatorMessage::NameChanged(val) => {
            creator.profile_name = val;
            false
        }
        PdfSignCreatorMessage::TitleTopChanged(val) => {
            creator.title_top = val;
            creator.active_preset = None;
            true
        }
        PdfSignCreatorMessage::TitleSubChanged(val) => {
            creator.title_sub = val;
            creator.active_preset = None;
            true
        }
        PdfSignCreatorMessage::OwnerChanged(val) => {
            creator.owner = val;
            true
        }
        PdfSignCreatorMessage::PositionChanged(val) => {
            creator.position = val;
            true
        }
        PdfSignCreatorMessage::OrganizationChanged(val) => {
            creator.organization = val;
            true
        }
        PdfSignCreatorMessage::CertificateChanged(val) => {
            creator.certificate = val;
            true
        }
        PdfSignCreatorMessage::ValidityChanged(val) => {
            creator.validity = val;
            true
        }
        PdfSignCreatorMessage::IssuerChanged(val) => {
            creator.issuer = val;
            true
        }
        PdfSignCreatorMessage::NoteChanged(val) => {
            creator.note = val;
            true
        }
        PdfSignCreatorMessage::ToggleField(field) => {
            toggle_stamp_field(creator, field);
            true
        }
        PdfSignCreatorMessage::ToggleExtraFields => {
            creator.show_extra_fields = !creator.show_extra_fields;
            false
        }
        PdfSignCreatorMessage::SetColorHex(hex) => {
            creator.color_hex_input.clone_from(&hex);
            creator.color_hex = hex;
            creator.tab == CreatorTab::Stamp
        }
        PdfSignCreatorMessage::SetColorHexInput(raw) => {
            creator.color_hex_input = raw.chars().take(7).collect();
            if let Some(valid) = parse_exact_hex_color(&creator.color_hex_input) {
                creator.color_hex = valid;
                return creator.tab == CreatorTab::Stamp;
            }
            false
        }
        PdfSignCreatorMessage::SetFontPreset(preset) => {
            creator.font_scale_pct = preset.scale_pct();
            true
        }
        PdfSignCreatorMessage::SetTemplate(tpl) => {
            creator.template = tpl;
            true
        }
        PdfSignCreatorMessage::ClearFacsimile => {
            if creator.imported_facsimile.take().is_none() {
                creator.strokes.clear();
            }
            true
        }
        PdfSignCreatorMessage::SetDrawWidth(_)
        | PdfSignCreatorMessage::DrawStart(_, _)
        | PdfSignCreatorMessage::DrawMove(_, _)
        | PdfSignCreatorMessage::UndoStroke
        | PdfSignCreatorMessage::ClearStrokes => {
            apply_draw_message(creator, &msg);
            false
        }
        _ => false,
    }
}

struct CreatorOutput {
    frame: RgbaFrame,
    kind: SignatureKind,
    stamp: Option<StampFields>,
    facsimile: Option<RgbaFrame>,
    fallback_name: String,
}

fn render_creator_output(
    creator: &PdfSignCreatorState,
    lang: ResolvedLanguage,
) -> Result<CreatorOutput, String> {
    if creator.editing_id.is_some() || creator.tab == CreatorTab::Stamp {
        let fields = creator.stamp_fields();
        let facsimile = creator.render_optional_facsimile();
        let rendered = render_stamp_rgba(&fields, active_stamp_labels(lang), facsimile.as_ref())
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
        return Ok(CreatorOutput {
            frame: rendered,
            kind: SignatureKind::Stamp,
            stamp: Some(fields),
            facsimile,
            fallback_name: auto_name,
        });
    }
    if creator.strokes.is_empty() {
        return Err(t!("sign.err_empty_draw").into_owned());
    }
    let rendered = render_drawn_strokes_rgba(
        creator.strokes.as_slice(),
        &creator.color_hex,
        f32::from(creator.draw_width),
        DRAW_CANVAS_ASPECT,
    )
    .map_err(|err| err.to_string())?;
    Ok(CreatorOutput {
        frame: rendered,
        kind: SignatureKind::Drawn,
        stamp: None,
        facsimile: None,
        fallback_name: t!("sign.default_drawn_name").into_owned(),
    })
}

impl KadrjApp {
    pub(crate) fn open_pdf_sign_creator(&mut self) {
        let lang = self.config.resolved_language();
        self.pdf_sign.creator = Some(PdfSignCreatorState::new_for_language(lang));
    }

    pub(crate) fn open_pdf_sign_editor(&mut self, profile_id: &str) {
        let lang = self.config.resolved_language();
        let Some(profile) = self.pdf_sign.store.get(profile_id).cloned() else {
            return;
        };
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
        if let Some(editor) = PdfSignCreatorState::from_existing_profile(&profile, facsimile, lang)
        {
            self.pdf_sign.creator = Some(editor);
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

    fn save_pdf_sign_creator(&mut self) {
        let lang = self.config.resolved_language();
        let Some(creator) = self.pdf_sign.creator.as_ref() else {
            return;
        };
        let output = match render_creator_output(creator, lang) {
            Ok(out) => out,
            Err(err) => {
                if let Some(slot) = self.pdf_sign.creator.as_mut() {
                    slot.error = Some(err);
                }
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
        let (id, image_file, old_facsimile_file, default_width_ratio, old_pfx_path) =
            if let Some(existing_id) = creator.editing_id.clone() {
                let existing = self.pdf_sign.store.get(&existing_id);
                let img_file = existing
                    .filter(|p| !p.image_file.is_empty())
                    .map_or_else(|| format!("{existing_id}.png"), |p| p.image_file.clone());
                let ratio = existing.map_or(self.config.signatures.default_width_ratio, |p| {
                    p.default_width_ratio
                });
                let old_fac = existing.and_then(|p| p.facsimile_file.clone());
                let pfx = existing.and_then(|p| p.pfx_path.clone());
                (existing_id, img_file, old_fac, ratio, pfx)
            } else {
                let new_id = generate_signature_id();
                let img_file = format!("{new_id}.png");
                (
                    new_id,
                    img_file,
                    None,
                    self.config.signatures.default_width_ratio,
                    None,
                )
            };
        let facsimile_file = match self.persist_profile_facsimile(
            &id,
            old_facsimile_file.as_deref(),
            output.facsimile,
        ) {
            Ok(file) => file,
            Err(err) => {
                if let Some(slot) = self.pdf_sign.creator.as_mut() {
                    slot.error = Some(err);
                }
                return;
            }
        };
        let pfx_path = match self.persist_profile_pfx(
            &id,
            old_pfx_path,
            attached_pfx_bytes,
            attached_pfx_password,
            keep_existing_pfx,
        ) {
            Ok(path) => path,
            Err(err) => {
                if let Some(slot) = self.pdf_sign.creator.as_mut() {
                    slot.error = Some(err);
                }
                return;
            }
        };
        let profile = SignatureProfile {
            id: id.clone(),
            name,
            kind: output.kind,
            image_file,
            facsimile_file,
            default_width_ratio,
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
            if let Some(slot) = self.pdf_sign.creator.as_mut() {
                slot.error = Some(err);
            }
            return;
        }
        let target_page = self
            .pdf_sign
            .placed
            .as_ref()
            .map_or(self.current_page, |p| p.page_index);
        self.pdf_sign.cache_profile_frame(&id, output.frame);
        self.pdf_sign.active_profile_id = Some(id.clone());
        self.config.signatures.last_profile_id = Some(id.clone());
        self.persist();
        self.pdf_sign.creator = None;
        self.place_signature_for_profile(&id, target_page);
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
                creator.keep_existing_pfx = false;
                creator.cert_summary = Some(format_cert_summary(&identity.info));
                creator.cert_mode = CertPanelMode::None;
                creator.cert_error = None;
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

    pub(crate) fn handle_pdf_sign_creator_message(
        &mut self,
        msg: PdfSignCreatorMessage,
    ) -> Task<Message> {
        let lang = self.config.resolved_language();
        match msg {
            PdfSignCreatorMessage::Close => {
                self.pdf_sign.creator = None;
                return Task::none();
            }
            PdfSignCreatorMessage::Save => {
                self.save_pdf_sign_creator();
                return Task::none();
            }
            PdfSignCreatorMessage::PickFacsimileStart => {
                if self.pdf_sign.is_busy() {
                    return Task::none();
                }
                let generation = self.media_generation;
                self.pdf_sign.dialog_generation = Some(generation);
                return Task::perform(
                    async move {
                        rfd::AsyncFileDialog::new()
                            .add_filter("Images", &["png", "jpg", "jpeg", "webp", "bmp"])
                            .pick_file()
                            .await
                            .map(|handle| handle.path().to_path_buf())
                    },
                    move |picked| {
                        wrap_msg(PdfSignCreatorMessage::PickFacsimilePicked(
                            generation, picked,
                        ))
                    },
                );
            }
            PdfSignCreatorMessage::PickFacsimilePicked(gen_id, picked) => {
                if self.pdf_sign.dialog_generation == Some(gen_id) {
                    self.pdf_sign.dialog_generation = None;
                }
                if let Some(src_path) = picked {
                    let remove_bg = self.pdf_sign.import_remove_white_bg;
                    match prepare_image_signature_rgba(&src_path, remove_bg) {
                        Ok(frame) => {
                            if let Some(creator) = self.pdf_sign.creator.as_mut() {
                                creator.imported_facsimile = Some(frame);
                                creator.error = None;
                                creator.refresh_stamp_preview(lang);
                            }
                        }
                        Err(err) => {
                            if let Some(creator) = self.pdf_sign.creator.as_mut() {
                                creator.error = Some(err.to_string());
                            }
                        }
                    }
                }
                return Task::none();
            }
            PdfSignCreatorMessage::PickPfxStart => {
                if self.pdf_sign.is_busy() {
                    return Task::none();
                }
                let generation = self.media_generation;
                self.pdf_sign.dialog_generation = Some(generation);
                return Task::perform(
                    async move {
                        rfd::AsyncFileDialog::new()
                            .add_filter("PKCS#12 (*.pfx, *.p12)", &["pfx", "p12"])
                            .pick_file()
                            .await
                            .map(|handle| handle.path().to_path_buf())
                    },
                    move |picked| {
                        wrap_msg(PdfSignCreatorMessage::PickPfxPicked(generation, picked))
                    },
                );
            }
            PdfSignCreatorMessage::PickPfxPicked(gen_id, picked) => {
                self.handle_pick_pfx_picked(gen_id, picked, lang);
                return Task::none();
            }
            PdfSignCreatorMessage::PickSigInfoStart => {
                if self.pdf_sign.is_busy() {
                    return Task::none();
                }
                let generation = self.media_generation;
                self.pdf_sign.dialog_generation = Some(generation);
                return Task::perform(
                    async move {
                        rfd::AsyncFileDialog::new()
                            .add_filter("Signature (*.sig, *.p7s)", &["sig", "p7s"])
                            .pick_file()
                            .await
                            .map(|handle| handle.path().to_path_buf())
                    },
                    move |picked| {
                        wrap_msg(PdfSignCreatorMessage::PickSigInfoPicked(generation, picked))
                    },
                );
            }
            PdfSignCreatorMessage::PickSigInfoPicked(gen_id, picked) => {
                self.handle_pick_sig_info_picked(gen_id, picked, lang);
                return Task::none();
            }
            other => {
                let Some(creator) = self.pdf_sign.creator.as_mut() else {
                    return Task::none();
                };
                creator.error = None;
                if apply_creator_field_message(creator, other, lang) {
                    creator.refresh_stamp_preview(lang);
                }
            }
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use kadrj_platform::{ResolvedLanguage, SignatureKind, SignatureProfile, StampTemplate};
    use kadrj_viewer::RgbaFrame;

    use super::{
        PdfSignCreatorState, StampFieldToggle, StampFontPreset, StampPreset, parse_exact_hex_color,
        toggle_stamp_field,
    };

    #[test]
    fn creator_builds_localized_stamp_fields_and_preview() {
        let mut state = PdfSignCreatorState::new_for_language(ResolvedLanguage::Ru);
        assert!(state.preview_handle.is_some());
        let (top, sub) = StampPreset::SimpleSign.header_lines(ResolvedLanguage::Ru);
        state.title_top = top.to_string();
        state.title_sub = sub.to_string();
        state.owner = "Иванов Иван Иванович".to_string();
        state.position = "Руководитель".to_string();
        state.certificate = "1a111aaa000000000011".to_string();
        toggle_stamp_field(&mut state, StampFieldToggle::Date);
        toggle_stamp_field(&mut state, StampFieldToggle::Position);
        state.font_scale_pct = StampFontPreset::Large.scale_pct();
        state.color_hex = parse_exact_hex_color("2a4b8d").unwrap();
        state.template = StampTemplate::Gost;
        let fields = state.stamp_fields();
        assert!(fields.header.contains("ДОКУМЕНТ ПОДПИСАН"));
        assert!(fields.header.contains("ЭЛЕКТРОННОЙ ПОДПИСЬЮ"));
        assert!(!fields.header.contains("ПРОСТОЙ"));
        assert_eq!(fields.owner, "Иванов Иван Иванович");
        assert_eq!(fields.position, "Руководитель");
        assert_eq!(fields.signed_date, "");
        assert!(fields.include_signed_date);
        assert!(!fields.show_position);
        assert!(fields.show_owner);
        assert_eq!(fields.font_scale_pct, 120);
        assert_eq!(StampFontPreset::from_scale_pct(85), StampFontPreset::Small);
        assert_eq!(
            StampFontPreset::from_scale_pct(100),
            StampFontPreset::Normal
        );
        assert_eq!(StampFontPreset::from_scale_pct(130), StampFontPreset::Large);
        assert_eq!(fields.color_hex, "#2A4B8D");
        assert_eq!(parse_exact_hex_color("#123"), None);
        assert_eq!(fields.certificate, "1a111aaa000000000011");
        assert_eq!(fields.template, StampTemplate::Gost);
        let preview_fields = state.preview_stamp_fields();
        assert_ne!(preview_fields.signed_date, "");
    }

    #[test]
    fn editor_restores_existing_stamp_profile_and_expands_extra_fields() {
        let mut draft = PdfSignCreatorState::new_for_language(ResolvedLanguage::Ru);
        draft.owner = "Петров П.П.".to_string();
        draft.organization = "Организация № 2".to_string();
        draft.certificate = "abcdef012345".to_string();
        draft.validity = "с 01.01.2026 по 01.01.2027".to_string();
        draft.include_signed_date = true;
        draft.show_organization = false;
        draft.font_scale_pct = 130;
        let fields = draft.stamp_fields();
        let profile = SignatureProfile {
            id: "sig_existing".to_string(),
            name: "Организация 2".to_string(),
            kind: SignatureKind::Stamp,
            image_file: "sig_existing.png".to_string(),
            facsimile_file: Some("sig_existing_facsimile.png".to_string()),
            default_width_ratio: 0.32,
            stamp: Some(fields),
            pfx_path: None,
        };
        let fac = RgbaFrame::new(4, 4, [20u8, 60, 180, 255].repeat(16)).unwrap();
        let loaded =
            PdfSignCreatorState::from_existing_profile(&profile, Some(fac), ResolvedLanguage::Ru)
                .unwrap();
        assert_eq!(loaded.editing_id.as_deref(), Some("sig_existing"));
        assert_eq!(loaded.profile_name, "Организация 2");
        assert_eq!(loaded.owner, "Петров П.П.");
        assert_eq!(loaded.organization, "Организация № 2");
        assert_eq!(loaded.certificate, "abcdef012345");
        assert_eq!(loaded.validity, "с 01.01.2026 по 01.01.2027");
        assert!(loaded.include_signed_date);
        assert!(!loaded.show_organization);
        assert_eq!(loaded.font_scale_pct, 130);
        assert!(loaded.show_extra_fields);
        assert!(loaded.imported_facsimile.is_some());
        assert_eq!(loaded.active_preset, Some(StampPreset::CopyTrue));
        assert!(loaded.preview_handle.is_some());
    }
}
