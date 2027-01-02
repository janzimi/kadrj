//! Interactive signature profile creation wizard (`Scenario` -> `Details` -> `Appearance`) and
//! two-tab profile editor (`Data & Cert` | `Appearance`) saving assets into `SignatureStore`.

mod actions;
mod cert_view;
mod draw_view;
mod stamp_view;

use std::path::PathBuf;

use iced::alignment::Vertical;
use iced::widget::image::Handle as ImageHandle;
use iced::widget::{Column, Row, Space, text};
use iced::{Element, Length, Size};
use kadrj_platform::{
    DEFAULT_STAMP_FONT_SCALE_PCT, MAX_STAMP_FONT_SCALE_PCT, MIN_STAMP_FONT_SCALE_PCT,
    ResolvedLanguage, SignatureKind, SignatureProfile, StampFields, StampTemplate,
    current_signing_timestamp,
};
use kadrj_resizer::CertInfo;
use kadrj_ui::{
    ButtonTone, IconName, ModalDialogSpec, SegmentedOption, UiTheme, action_button,
    modal_dialog_custom, segmented_control,
};
use kadrj_viewer::{
    DEFAULT_STROKE_MIN_DIST, RgbaFrame, SIGNATURE_COLOR_PRESETS, StampLabels, StrokeBuffer,
    normalize_signature_color, render_drawn_strokes_rgba, render_stamp_rgba,
};
use rust_i18n::t;

use self::actions::apply_cert_message;
use self::cert_view::{view_details_step, view_editor_data_tab, view_scenario_step};
use self::stamp_view::view_appearance_screen;
use super::PdfSignMessage;
use crate::app::Message;

pub(super) const DRAW_CANVAS_ASPECT: f32 = 2.4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreatorTab {
    Stamp,
    Draw,
    Image,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreatorScenario {
    NewPfx,
    ImportCert,
    VisualOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WizardStep {
    Scenario,
    Details,
    Appearance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorTab {
    DataAndCert,
    Appearance,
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
pub struct GeneratedPfxResult {
    pub pfx_bytes: Vec<u8>,
    pub info: CertInfo,
    pub password: String,
}

#[derive(Debug, Clone)]
pub enum PdfSignCreatorMessage {
    Close,
    SelectScenario(CreatorScenario),
    NextStep,
    PrevStep,
    SetEditorTab(EditorTab),
    ImportBundleFromWizard,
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
    SetColorHex(String),
    SetColorHexInput(String),
    SetFontPreset(StampFontPreset),
    SetTemplate(StampTemplate),
    PickFacsimileStart,
    PickFacsimilePicked(u64, Option<PathBuf>),
    ClearFacsimile,
    PickProfileImageStart,
    PickProfileImagePicked(u64, Option<PathBuf>),
    ToggleRemoveWhiteBg,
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
    PfxGenerated(Result<Box<GeneratedPfxResult>, String>),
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
    pub(crate) scenario: CreatorScenario,
    pub(crate) step: WizardStep,
    pub(crate) editor_tab: EditorTab,
    pub(crate) tab: CreatorTab,
    pub(crate) active_preset: Option<StampPreset>,
    pub(crate) profile_name: String,
    pub(crate) profile_name_manual: bool,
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
    pub(crate) color_hex: String,
    pub(crate) color_hex_input: String,
    pub(crate) font_scale_pct: u8,
    pub(crate) template: StampTemplate,
    pub(crate) strokes: StrokeBuffer,
    pub(crate) draw_width: u8,
    pub(crate) remove_white_bg: bool,
    pub(crate) imported_facsimile: Option<RgbaFrame>,
    pub(crate) imported_facsimile_path: Option<PathBuf>,
    pub(crate) imported_image: Option<RgbaFrame>,
    pub(crate) imported_image_path: Option<PathBuf>,
    pub(crate) image_preview_handle: Option<ImageHandle>,
    pub(crate) existing_drawn_frame: Option<RgbaFrame>,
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
    pub(crate) pending_create_pfx: bool,
    pub(crate) pending_save_after_pfx: bool,
    pub(crate) generating_pfx: bool,
    pub(crate) preview_handle: Option<ImageHandle>,
    pub(crate) error: Option<String>,
}

pub(super) fn active_stamp_labels(lang: ResolvedLanguage) -> StampLabels<'static> {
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

pub(super) fn format_cert_summary(info: &CertInfo) -> String {
    if info.owner_name.trim().is_empty() {
        format!("PFX · {}", info.serial_hex)
    } else {
        format!("PFX · {}", info.owner_name.trim())
    }
}

pub(super) fn auto_profile_name(owner: &str, organization: &str) -> String {
    let words: Vec<&str> = owner.split_whitespace().collect();
    let short_owner = if words.len() >= 3 {
        let mut out = words[0].to_string();
        if let Some(first_ch) = words[1].chars().next() {
            out.push(' ');
            out.push(first_ch);
            out.push('.');
        }
        if let Some(second_ch) = words[2].chars().next() {
            out.push(second_ch);
            out.push('.');
        }
        out
    } else {
        owner.trim().to_string()
    };
    let org = organization.trim();
    match (short_owner.is_empty(), org.is_empty()) {
        (false, false) => format!("{short_owner} — {org}"),
        (false, true) => short_owner,
        (true, false) => org.to_string(),
        (true, true) => String::new(),
    }
}

fn preview_validity_range(preview_date: &str, years: u32, is_ru: bool) -> String {
    let date_part = preview_date.split_whitespace().next().unwrap_or("");
    if date_part.len() == 10
        && let Ok(start_year) = date_part[6..10].parse::<u32>()
    {
        let end_date = format!("{}{}", &date_part[..6], start_year.saturating_add(years));
        return if is_ru {
            format!("с {date_part} по {end_date}")
        } else {
            format!("{date_part} – {end_date}")
        };
    }
    String::new()
}

impl PdfSignCreatorState {
    #[must_use]
    pub(crate) fn new_for_language(lang: ResolvedLanguage) -> Self {
        let default_color = SIGNATURE_COLOR_PRESETS[0].0.to_string();
        let mut state = Self {
            editing_id: None,
            scenario: CreatorScenario::NewPfx,
            step: WizardStep::Scenario,
            editor_tab: EditorTab::DataAndCert,
            tab: CreatorTab::Stamp,
            active_preset: Some(StampPreset::SimpleSign),
            profile_name: String::new(),
            profile_name_manual: false,
            title_top: String::new(),
            title_sub: String::new(),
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
            color_hex_input: default_color.clone(),
            color_hex: default_color,
            font_scale_pct: DEFAULT_STAMP_FONT_SCALE_PCT,
            template: StampTemplate::Classic,
            strokes: StrokeBuffer::new(),
            draw_width: 7,
            remove_white_bg: true,
            imported_facsimile: None,
            imported_facsimile_path: None,
            imported_image: None,
            imported_image_path: None,
            image_preview_handle: None,
            existing_drawn_frame: None,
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
            pending_create_pfx: true,
            pending_save_after_pfx: false,
            generating_pfx: false,
            preview_handle: None,
            error: None,
        };
        state.apply_scenario(CreatorScenario::NewPfx, lang);
        state.refresh_stamp_preview(lang);
        state
    }

    #[must_use]
    pub(crate) fn from_existing_profile(
        profile: &SignatureProfile,
        existing_frame: Option<RgbaFrame>,
        facsimile: Option<RgbaFrame>,
        lang: ResolvedLanguage,
    ) -> Self {
        let mut state = Self::new_for_language(lang);
        state.editing_id = Some(profile.id.clone());
        state.profile_name.clone_from(&profile.name);
        state.profile_name_manual = !profile.name.trim().is_empty();
        state.editor_tab = EditorTab::DataAndCert;
        state.imported_facsimile = facsimile;
        let keep_existing_pfx = profile.pfx_path.is_some();
        state.keep_existing_pfx = keep_existing_pfx;
        state.pending_create_pfx = false;
        state.scenario = if keep_existing_pfx {
            CreatorScenario::ImportCert
        } else {
            CreatorScenario::VisualOnly
        };
        if let Some(fields) = profile.stamp.as_ref() {
            let mut header_lines = fields.header.lines();
            state.title_top = header_lines.next().unwrap_or_default().trim().to_string();
            state.title_sub = header_lines.next().unwrap_or_default().trim().to_string();
            state.active_preset = StampPreset::ALL.iter().copied().find(|preset| {
                let (top, sub) = preset.header_lines(lang);
                top == state.title_top && sub == state.title_sub
            });
            state.owner.clone_from(&fields.owner);
            state.position.clone_from(&fields.position);
            state.organization.clone_from(&fields.organization);
            state.certificate.clone_from(&fields.certificate);
            state.validity.clone_from(&fields.validity);
            state.issuer.clone_from(&fields.issuer);
            state.include_signed_date =
                fields.include_signed_date || !fields.signed_date.trim().is_empty();
            if !fields.signed_date.trim().is_empty() {
                state.preview_signed_date.clone_from(&fields.signed_date);
            }
            state.note.clone_from(&fields.note);
            state.show_owner = fields.show_owner;
            state.show_position = fields.show_position;
            state.show_organization = fields.show_organization;
            state.show_certificate = fields.show_certificate;
            state.show_issuer = fields.show_issuer;
            state.show_validity = fields.show_validity;
            state.show_note = fields.show_note;
            let normalized_color = normalize_signature_color(&fields.color_hex);
            state.color_hex_input.clone_from(&normalized_color);
            state.color_hex = normalized_color;
            state.font_scale_pct = if fields.font_scale_pct == 0 {
                DEFAULT_STAMP_FONT_SCALE_PCT
            } else {
                fields
                    .font_scale_pct
                    .clamp(MIN_STAMP_FONT_SCALE_PCT, MAX_STAMP_FONT_SCALE_PCT)
            };
            state.template = fields.template;
            state.refresh_stamp_preview(lang);
        }
        state.cert_summary = keep_existing_pfx.then(|| {
            let label = if state.owner.trim().is_empty() {
                profile.name.trim()
            } else {
                state.owner.trim()
            };
            if label.is_empty() {
                "PFX".to_string()
            } else {
                format!("PFX · {label}")
            }
        });
        state.tab = match profile.kind {
            SignatureKind::Stamp => CreatorTab::Stamp,
            SignatureKind::Drawn => {
                state.existing_drawn_frame = existing_frame;
                CreatorTab::Draw
            }
            SignatureKind::Image => {
                if let Some(frame) = existing_frame {
                    state.set_imported_image(frame);
                }
                CreatorTab::Image
            }
        };
        state
    }

    pub(crate) fn apply_scenario(&mut self, scenario: CreatorScenario, lang: ResolvedLanguage) {
        self.scenario = scenario;
        self.pending_create_pfx = scenario == CreatorScenario::NewPfx && !self.has_attached_pfx();
        self.error = None;
        self.cert_error = None;
        self.close_cert_panel();
        match scenario {
            CreatorScenario::NewPfx | CreatorScenario::ImportCert => {
                let (top, sub) = StampPreset::SimpleSign.header_lines(lang);
                self.title_top = top.to_string();
                self.title_sub = sub.to_string();
                self.active_preset = Some(StampPreset::SimpleSign);
                self.template = StampTemplate::Gost;
                self.include_signed_date = true;
                self.show_certificate = true;
                self.show_validity = true;
                self.show_issuer = true;
            }
            CreatorScenario::VisualOnly => {
                let (top, sub) = StampPreset::CopyTrue.header_lines(lang);
                self.title_top = top.to_string();
                self.title_sub = sub.to_string();
                self.active_preset = Some(StampPreset::CopyTrue);
                self.template = StampTemplate::Classic;
                self.include_signed_date = false;
                self.show_certificate = false;
                self.show_validity = false;
                self.show_issuer = false;
            }
        }
    }

    pub(super) fn sync_auto_profile_name(&mut self) {
        if !self.profile_name_manual {
            self.profile_name = auto_profile_name(&self.owner, &self.organization);
        }
    }

    pub(super) fn set_imported_image(&mut self, frame: RgbaFrame) {
        self.image_preview_handle = Some(ImageHandle::from_rgba(
            frame.width,
            frame.height,
            frame.to_pixels_vec(),
        ));
        self.imported_image = Some(frame);
    }

    pub(crate) const fn has_attached_pfx(&self) -> bool {
        self.attached_pfx_bytes.is_some() || self.keep_existing_pfx
    }

    pub(super) fn close_cert_panel(&mut self) {
        self.cert_mode = CertPanelMode::None;
        self.pending_import_pfx_bytes = None;
        self.cert_pass.clear();
        self.cert_pass_confirm.clear();
        self.cert_error = None;
    }

    fn apply_cert_fields(&mut self, info: &CertInfo, lang: ResolvedLanguage) {
        if !info.serial_hex.is_empty() {
            self.certificate.clone_from(&info.serial_hex);
        }
        if !info.owner_name.is_empty() {
            self.owner.clone_from(&info.owner_name);
        }
        if !info.display_position().is_empty() {
            self.position = info.display_position().to_string();
        }
        if !info.organization.is_empty() {
            self.organization.clone_from(&info.organization);
        }
        if !info.issuer_name.is_empty() {
            self.issuer.clone_from(&info.issuer_name);
        }
        let localized_validity = info.validity_localized(lang == ResolvedLanguage::Ru);
        if !localized_validity.is_empty() {
            self.validity = localized_validity;
        }
    }

    pub(crate) fn apply_cert_info(&mut self, info: &CertInfo, lang: ResolvedLanguage) {
        if self.active_preset.is_some()
            || (self.title_top.trim().is_empty() && self.title_sub.trim().is_empty())
        {
            let (top, sub) = StampPreset::SimpleSign.header_lines(lang);
            self.title_top = top.to_string();
            self.title_sub = sub.to_string();
            self.active_preset = Some(StampPreset::SimpleSign);
        }
        self.apply_cert_fields(info, lang);
        self.include_signed_date = true;
        self.preview_signed_date = current_signing_timestamp();
        self.sync_auto_profile_name();
    }

    pub(crate) fn apply_generated_cert_info(&mut self, info: &CertInfo, lang: ResolvedLanguage) {
        self.apply_cert_fields(info, lang);
        if self.include_signed_date {
            self.preview_signed_date = current_signing_timestamp();
        }
        self.sync_auto_profile_name();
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

    pub(super) fn field_has_value(&self, field: StampFieldToggle) -> bool {
        let auto_cert = self.pending_create_pfx && !self.has_attached_pfx();
        match field {
            StampFieldToggle::Owner => !self.owner.trim().is_empty(),
            StampFieldToggle::Position => !self.position.trim().is_empty(),
            StampFieldToggle::Organization => !self.organization.trim().is_empty(),
            StampFieldToggle::Date => true,
            StampFieldToggle::Certificate => auto_cert || !self.certificate.trim().is_empty(),
            StampFieldToggle::Validity => auto_cert || !self.validity.trim().is_empty(),
            StampFieldToggle::Issuer => {
                !self.issuer.trim().is_empty()
                    || (auto_cert
                        && (!self.organization.trim().is_empty() || !self.owner.trim().is_empty()))
            }
            StampFieldToggle::Note => !self.note.trim().is_empty(),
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

    fn preview_stamp_fields(&self, lang: ResolvedLanguage) -> StampFields {
        let mut fields = self.stamp_fields();
        if self.include_signed_date {
            fields.signed_date.clone_from(&self.preview_signed_date);
        }
        if self.pending_create_pfx && !self.has_attached_pfx() {
            if fields.certificate.trim().is_empty() {
                fields.certificate = t!("sign.preview_cert_auto").into_owned();
            }
            if fields.validity.trim().is_empty() {
                fields.validity = preview_validity_range(
                    &self.preview_signed_date,
                    self.cert_validity_years.clamp(1, 10),
                    lang == ResolvedLanguage::Ru,
                );
            }
            if fields.issuer.trim().is_empty() {
                let issuer = self.organization.trim();
                fields.issuer = if issuer.is_empty() {
                    self.owner.trim()
                } else {
                    issuer
                }
                .to_string();
            }
        }
        fields
    }

    pub(super) fn render_optional_facsimile(&self) -> Option<RgbaFrame> {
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
        let fields = self.preview_stamp_fields(lang);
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

fn view_creator_body<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
    busy: bool,
) -> Element<'a, Message> {
    let mut content = Column::new().spacing(10);
    if creator.editing_id.is_some() {
        let editor_opts = [
            SegmentedOption::new(EditorTab::DataAndCert, t!("sign.editor_tab_data")),
            SegmentedOption::new(EditorTab::Appearance, t!("sign.editor_tab_appearance")),
        ];
        content = content.push(segmented_control(
            ui,
            &editor_opts,
            &creator.editor_tab,
            |tab| wrap_msg(PdfSignCreatorMessage::SetEditorTab(tab)),
        ));
        content = content.push(view_editor_data_tab(creator, ui, busy));
    } else {
        content = content.push(match creator.step {
            WizardStep::Scenario => view_scenario_step(creator, ui),
            WizardStep::Details | WizardStep::Appearance => view_details_step(creator, ui, busy),
        });
    }
    if let Some(err) = &creator.error {
        content = content.push(
            text(err)
                .size(ui.tokens.text.caption)
                .color(ui.palette.danger.to_iced()),
        );
    }
    content.into()
}

fn view_creator_footer<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
    busy: bool,
) -> Element<'a, Message> {
    let mut footer = Row::new()
        .width(Length::Fill)
        .spacing(8)
        .align_y(Vertical::Center);
    if creator.editing_id.is_some() {
        let label = if creator.generating_pfx {
            t!("sign.generating_pfx").into_owned()
        } else {
            t!("file.save").into_owned()
        };
        return footer
            .push(Space::new().width(Length::Fill))
            .push(action_button(
                ui,
                label,
                Some(IconName::Save),
                ButtonTone::Primary,
                (!busy).then(|| wrap_msg(PdfSignCreatorMessage::Save)),
            ))
            .into();
    }
    match creator.step {
        WizardStep::Scenario => {
            footer = footer.push(action_button(
                ui,
                t!("sign.wizard_import_pc_btn"),
                Some(IconName::FolderOpen),
                ButtonTone::Secondary,
                (!busy).then(|| wrap_msg(PdfSignCreatorMessage::ImportBundleFromWizard)),
            ));
        }
        WizardStep::Details | WizardStep::Appearance => {
            footer = footer.push(action_button(
                ui,
                t!("sign.wizard_back_btn"),
                Some(IconName::ChevronLeft),
                ButtonTone::Secondary,
                (!busy).then(|| wrap_msg(PdfSignCreatorMessage::PrevStep)),
            ));
        }
    }
    footer = footer.push(Space::new().width(Length::Fill));
    let (primary_label, primary_icon, primary_msg) = match creator.step {
        WizardStep::Scenario | WizardStep::Details => (
            t!("sign.wizard_next_btn").into_owned(),
            Some(IconName::ChevronRight),
            PdfSignCreatorMessage::NextStep,
        ),
        WizardStep::Appearance => (
            if creator.generating_pfx {
                t!("sign.generating_pfx").into_owned()
            } else {
                t!("sign.create_action_btn").into_owned()
            },
            Some(IconName::Check),
            PdfSignCreatorMessage::Save,
        ),
    };
    footer
        .push(action_button(
            ui,
            primary_label,
            primary_icon,
            ButtonTone::Primary,
            (!busy).then(|| wrap_msg(primary_msg)),
        ))
        .into()
}

#[must_use]
pub fn view_pdf_sign_creator_dialog<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
    window_size: Size,
    busy: bool,
) -> Element<'a, Message> {
    let is_appearance = if creator.editing_id.is_some() {
        creator.editor_tab == EditorTab::Appearance
    } else {
        creator.step == WizardStep::Appearance
    };
    let wide_split = is_appearance
        && creator.tab != CreatorTab::Draw
        && window_size.width >= ui.tokens.scaled(820.0);
    let target_width = if wide_split { 860.0 } else { 600.0 };
    let modal_width = ui
        .tokens
        .scaled(target_width)
        .min((window_size.width - 32.0).max(320.0));
    let modal_height = ui
        .tokens
        .scaled(700.0)
        .min((window_size.height - 32.0).max(260.0));
    let content = if is_appearance {
        view_appearance_screen(creator, ui, modal_height, wide_split, busy)
    } else {
        view_creator_body(creator, ui, busy)
    };
    let title = if creator.editing_id.is_some() {
        t!("sign.editor_title").into_owned()
    } else {
        let step_num = match creator.step {
            WizardStep::Scenario => 1,
            WizardStep::Details => 2,
            WizardStep::Appearance => 3,
        };
        format!(
            "{} · {} {step_num}/3",
            t!("sign.creator_title"),
            t!("sign.wizard_step_label")
        )
    };

    let spec = ModalDialogSpec {
        title,
        title_icon: Some(IconName::Check),
        header_actions: None,
        body: content,
        footer: Some(view_creator_footer(creator, ui, busy)),
        on_close: (!creator.generating_pfx).then(|| {
            (
                wrap_msg(PdfSignCreatorMessage::Close),
                t!("btn.close").into_owned(),
            )
        }),
        max_width: Some(modal_width),
        max_height: Some(modal_height),
    };
    if is_appearance {
        spec.view_fixed_body(ui)
    } else {
        modal_dialog_custom(ui, spec)
    }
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

fn apply_stamp_text_message(
    creator: &mut PdfSignCreatorState,
    msg: &PdfSignCreatorMessage,
) -> Option<bool> {
    match msg {
        PdfSignCreatorMessage::NameChanged(val) => {
            creator.profile_name_manual = !val.trim().is_empty();
            creator.profile_name.clone_from(val);
            Some(false)
        }
        PdfSignCreatorMessage::TitleTopChanged(val) => {
            creator.title_top.clone_from(val);
            creator.active_preset = None;
            Some(true)
        }
        PdfSignCreatorMessage::TitleSubChanged(val) => {
            creator.title_sub.clone_from(val);
            creator.active_preset = None;
            Some(true)
        }
        PdfSignCreatorMessage::OwnerChanged(val) => {
            creator.owner.clone_from(val);
            creator.sync_auto_profile_name();
            Some(true)
        }
        PdfSignCreatorMessage::PositionChanged(val) => {
            creator.position.clone_from(val);
            Some(true)
        }
        PdfSignCreatorMessage::OrganizationChanged(val) => {
            creator.organization.clone_from(val);
            creator.sync_auto_profile_name();
            Some(true)
        }
        PdfSignCreatorMessage::CertificateChanged(val) => {
            creator.certificate.clone_from(val);
            Some(true)
        }
        PdfSignCreatorMessage::ValidityChanged(val) => {
            creator.validity.clone_from(val);
            Some(true)
        }
        PdfSignCreatorMessage::IssuerChanged(val) => {
            creator.issuer.clone_from(val);
            Some(true)
        }
        PdfSignCreatorMessage::NoteChanged(val) => {
            creator.note.clone_from(val);
            Some(true)
        }
        _ => None,
    }
}

pub(super) fn apply_creator_field_message(
    creator: &mut PdfSignCreatorState,
    msg: PdfSignCreatorMessage,
    lang: ResolvedLanguage,
) -> bool {
    if let Some(refresh) = apply_cert_message(creator, &msg, lang) {
        return refresh;
    }
    if let Some(refresh) = apply_stamp_text_message(creator, &msg) {
        return refresh;
    }
    match msg {
        PdfSignCreatorMessage::SelectScenario(scenario) => {
            creator.apply_scenario(scenario, lang);
            true
        }
        PdfSignCreatorMessage::SetEditorTab(tab) => {
            creator.editor_tab = tab;
            tab == EditorTab::Appearance && creator.tab == CreatorTab::Stamp
        }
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
        PdfSignCreatorMessage::ToggleField(field) => {
            toggle_stamp_field(creator, field);
            true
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
            creator.imported_facsimile_path = None;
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

#[cfg(test)]
mod tests {
    use kadrj_platform::{ResolvedLanguage, SignatureKind, SignatureProfile, StampTemplate};
    use kadrj_viewer::RgbaFrame;

    use super::{
        CreatorScenario, PdfSignCreatorState, StampFieldToggle, StampFontPreset, StampPreset,
        auto_profile_name, parse_exact_hex_color, toggle_stamp_field,
    };

    #[test]
    fn creator_builds_localized_stamp_fields_and_preview() {
        let mut state = PdfSignCreatorState::new_for_language(ResolvedLanguage::Ru);
        assert!(state.preview_handle.is_some());
        assert_eq!(state.template, StampTemplate::Gost);
        assert!(state.include_signed_date);
        let (top, sub) = StampPreset::SimpleSign.header_lines(ResolvedLanguage::Ru);
        state.title_top = top.to_string();
        state.title_sub = sub.to_string();
        state.owner = "Иванов Иван Иванович".to_string();
        state.position = "Руководитель".to_string();
        state.certificate = "1a111aaa000000000011".to_string();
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
        let preview_fields = state.preview_stamp_fields(ResolvedLanguage::Ru);
        assert_ne!(preview_fields.signed_date, "");
    }

    #[test]
    fn editor_restores_existing_stamp_profile_and_expands_extra_fields() {
        let mut draft = PdfSignCreatorState::new_for_language(ResolvedLanguage::Ru);
        draft.apply_scenario(CreatorScenario::VisualOnly, ResolvedLanguage::Ru);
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
        let loaded = PdfSignCreatorState::from_existing_profile(
            &profile,
            None,
            Some(fac),
            ResolvedLanguage::Ru,
        );
        assert_eq!(loaded.editing_id.as_deref(), Some("sig_existing"));
        assert_eq!(loaded.profile_name, "Организация 2");
        assert_eq!(loaded.owner, "Петров П.П.");
        assert_eq!(loaded.organization, "Организация № 2");
        assert_eq!(loaded.certificate, "abcdef012345");
        assert_eq!(loaded.validity, "с 01.01.2026 по 01.01.2027");
        assert!(loaded.include_signed_date);
        assert!(!loaded.show_organization);
        assert_eq!(loaded.font_scale_pct, 130);
        assert!(loaded.field_has_value(StampFieldToggle::Owner));
        assert!(!loaded.field_has_value(StampFieldToggle::Note));
        assert!(loaded.imported_facsimile.is_some());
        assert_eq!(loaded.active_preset, Some(StampPreset::CopyTrue));
        assert!(loaded.preview_handle.is_some());
    }

    #[test]
    fn apply_cert_info_localizes_validity_and_keeps_custom_header_and_fields() {
        let mut state = PdfSignCreatorState::new_for_language(ResolvedLanguage::En);
        state.title_top = "CUSTOM HEADER".to_string();
        state.active_preset = None;
        state.organization = "Existing Org".to_string();
        let info = kadrj_resizer::CertInfo {
            serial_hex: "abcdef12".to_string(),
            common_name: "Jane Doe".to_string(),
            owner_name: "Jane Doe".to_string(),
            title: String::new(),
            organization: String::new(),
            organizational_unit: String::new(),
            issuer_name: "Local CA".to_string(),
            not_before: "01.01.2026".to_string(),
            not_after: "01.01.2029".to_string(),
            validity_gost: "с 01.01.2026 до 01.01.2029".to_string(),
            issuer_raw_der: Vec::new(),
            serial_raw_der: Vec::new(),
        };
        state.apply_cert_info(&info, ResolvedLanguage::En);
        assert_eq!(state.title_top, "CUSTOM HEADER");
        assert_eq!(state.organization, "Existing Org");
        assert_eq!(state.owner, "Jane Doe");
        assert_eq!(state.certificate, "abcdef12");
        assert_eq!(state.validity, "01.01.2026 – 01.01.2029");
        assert!(state.include_signed_date);
        assert_eq!(state.profile_name, "Jane Doe — Existing Org");
    }

    #[test]
    fn generated_cert_info_preserves_selected_preset_and_date_toggle() {
        let mut state = PdfSignCreatorState::new_for_language(ResolvedLanguage::Ru);
        let (top, sub) = StampPreset::CopyTrue.header_lines(ResolvedLanguage::Ru);
        state.title_top = top.to_string();
        state.title_sub = sub.to_string();
        state.active_preset = Some(StampPreset::CopyTrue);
        state.include_signed_date = false;
        let info = kadrj_resizer::CertInfo {
            serial_hex: "00aa11bb".to_string(),
            common_name: "Иванов Иван Иванович".to_string(),
            owner_name: "Иванов Иван Иванович".to_string(),
            title: "Директор".to_string(),
            organization: "Школа № 7".to_string(),
            organizational_unit: String::new(),
            issuer_name: "Школа № 7".to_string(),
            not_before: "01.01.2026".to_string(),
            not_after: "01.01.2029".to_string(),
            validity_gost: "с 01.01.2026 до 01.01.2029".to_string(),
            issuer_raw_der: Vec::new(),
            serial_raw_der: Vec::new(),
        };
        state.apply_generated_cert_info(&info, ResolvedLanguage::Ru);
        assert_eq!(state.active_preset, Some(StampPreset::CopyTrue));
        assert_eq!(state.title_top, "КОПИЯ ВЕРНА");
        assert_eq!(state.title_sub, "");
        assert!(!state.include_signed_date);
        assert_eq!(state.certificate, "00aa11bb");
        assert_eq!(state.validity, "с 01.01.2026 до 01.01.2029");
    }

    #[test]
    fn auto_profile_name_formats_fio_and_organization() {
        assert_eq!(
            auto_profile_name("Иванов Иван Иванович", "МБОУ Школа № 7"),
            "Иванов И.И. — МБОУ Школа № 7"
        );
        assert_eq!(auto_profile_name("Петров П.П.", ""), "Петров П.П.");
        assert_eq!(auto_profile_name("", "Организация № 1"), "Организация № 1");
        assert_eq!(auto_profile_name("   ", "   "), "");

        let mut state = PdfSignCreatorState::new_for_language(ResolvedLanguage::Ru);
        state.owner = "Иванов Иван Иванович".to_string();
        state.organization = "Школа № 7".to_string();
        state.sync_auto_profile_name();
        assert_eq!(state.profile_name, "Иванов И.И. — Школа № 7");
        let preview = state.preview_stamp_fields(ResolvedLanguage::Ru);
        assert_ne!(preview.certificate, "");
        assert_ne!(preview.validity, "");
        assert_eq!(preview.issuer, "Школа № 7");
        state.apply_scenario(CreatorScenario::VisualOnly, ResolvedLanguage::Ru);
        assert!(!state.pending_create_pfx);
        assert_eq!(state.template, StampTemplate::Classic);
    }
}
