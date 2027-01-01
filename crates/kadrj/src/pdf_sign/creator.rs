//! Interactive signature profile creator modal (`Stamp` with 4 templates and live preview +
//! freehand `Draw` canvas) saving `PNG` assets into `SignatureStore`.

use std::path::PathBuf;

use iced::alignment::{Horizontal, Vertical};
use iced::widget::canvas::{self, Action, Frame, Geometry, Path as CanvasPath, Stroke};
use iced::widget::image::{Handle as ImageHandle, Image as ImageWidget};
use iced::widget::{Canvas, Row, Space, button, column, container, row, text};
use iced::{
    Background, Border, Color, ContentFit, Element, Event, Length, Padding, Point, Rectangle,
    Renderer, Size, Task, Theme, mouse,
};
use kadrj_platform::{
    DEFAULT_STAMP_FONT_SCALE_PCT, MAX_STAMP_FONT_SCALE_PCT, MIN_STAMP_FONT_SCALE_PCT,
    ResolvedLanguage, SignatureKind, SignatureProfile, StampFields, StampTemplate,
    current_signing_timestamp,
};
use kadrj_ui::{
    ButtonTone, IconName, ModalDialogSpec, SegmentedOption, Srgb, UiTheme, action_button,
    best_text_on_accent, icon, icon_button, modal_dialog_custom, segmented_control, text_field,
};
use kadrj_viewer::{
    RgbaFrame, SIGNATURE_COLOR_PRESETS, StampLabels, generate_signature_id, load_signature_png,
    normalize_signature_color, prepare_image_signature_rgba, render_drawn_strokes_rgba,
    render_stamp_rgba, save_signature_png,
};
use rust_i18n::t;

use super::PdfSignMessage;
use crate::app::{KadrjApp, Message};

const DRAW_CANVAS_ASPECT: f32 = 2.4;
const DRAW_MIN_POINT_DIST: f32 = 0.004;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreatorTab {
    Stamp,
    Draw,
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
    pub(crate) strokes: Vec<Vec<(f32, f32)>>,
    pub(crate) draw_width: u8,
    pub(crate) imported_facsimile: Option<RgbaFrame>,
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
            strokes: Vec::new(),
            draw_width: 7,
            imported_facsimile: None,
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
            strokes: Vec::new(),
            draw_width: 7,
            imported_facsimile: facsimile,
            preview_handle: None,
            error: None,
        };
        state.show_extra_fields = state.extra_fields_filled_count() > 0;
        state.refresh_stamp_preview(lang);
        Some(state)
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
            &self.strokes,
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

fn wrap_msg(msg: PdfSignCreatorMessage) -> Message {
    Message::PdfSign(PdfSignMessage::Creator(msg))
}

#[derive(Debug, Default)]
struct DrawPadState {
    drawing: bool,
}

struct DrawPadCanvas<'a> {
    strokes: &'a [Vec<(f32, f32)>],
    ink_color: Color,
    stroke_width: f32,
    guide_color: Color,
}

impl canvas::Program<Message> for DrawPadCanvas<'_> {
    type State = DrawPadState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<Message>> {
        if matches!(event, Event::Window(iced::window::Event::Unfocused)) {
            state.drawing = false;
            return None;
        }
        let Event::Mouse(mouse_event) = event else {
            return None;
        };
        let width = bounds.width.max(1.0);
        let height = bounds.height.max(1.0);
        match mouse_event {
            mouse::Event::ButtonPressed(mouse::Button::Left) => {
                let local = cursor.position_in(bounds)?;
                state.drawing = true;
                let norm_x = (local.x / width).clamp(0.0, 1.0);
                let norm_y = (local.y / height).clamp(0.0, 1.0);
                Some(
                    Action::publish(wrap_msg(PdfSignCreatorMessage::DrawStart(norm_x, norm_y)))
                        .and_capture(),
                )
            }
            mouse::Event::CursorMoved { .. } => {
                if !state.drawing {
                    return None;
                }
                let pos = cursor.position()?;
                let norm_x = ((pos.x - bounds.x) / width).clamp(0.0, 1.0);
                let norm_y = ((pos.y - bounds.y) / height).clamp(0.0, 1.0);
                Some(
                    Action::publish(wrap_msg(PdfSignCreatorMessage::DrawMove(norm_x, norm_y)))
                        .and_capture(),
                )
            }
            mouse::Event::ButtonReleased(mouse::Button::Left) => {
                if !state.drawing {
                    return None;
                }
                state.drawing = false;
                Some(Action::publish(wrap_msg(PdfSignCreatorMessage::DrawEnd)).and_capture())
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), Color::WHITE);
        let base_y = bounds.height * 0.78;
        let guide = CanvasPath::line(
            Point::new(16.0, base_y),
            Point::new((bounds.width - 16.0).max(16.0), base_y),
        );
        frame.stroke(
            &guide,
            Stroke::default()
                .with_color(self.guide_color)
                .with_width(1.0),
        );
        let pen = Stroke::default()
            .with_color(self.ink_color)
            .with_width(self.stroke_width);
        for stroke in self.strokes {
            if stroke.is_empty() {
                continue;
            }
            if stroke.len() == 1 {
                let pt = Point::new(stroke[0].0 * bounds.width, stroke[0].1 * bounds.height);
                frame.fill(
                    &CanvasPath::circle(pt, self.stroke_width * 0.5),
                    self.ink_color,
                );
                continue;
            }
            let path = CanvasPath::new(|builder| {
                builder.move_to(Point::new(
                    stroke[0].0 * bounds.width,
                    stroke[0].1 * bounds.height,
                ));
                for &(nx, ny) in &stroke[1..] {
                    builder.line_to(Point::new(nx * bounds.width, ny * bounds.height));
                }
            });
            frame.stroke(&path, pen);
        }
        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.drawing || cursor.is_over(bounds) {
            mouse::Interaction::Crosshair
        } else {
            mouse::Interaction::default()
        }
    }
}

fn view_color_swatches<'a>(
    ui: &UiTheme,
    active_hex: &str,
    hex_input: &str,
) -> Element<'a, Message> {
    let size = ui.tokens.scaled(22.0);
    let ring_active = ui.palette.text_primary.to_iced();
    let ring_idle = ui.palette.border.to_iced();
    let mut swatches = Row::new()
        .spacing(ui.tokens.spacing.sm)
        .align_y(Vertical::Center);
    for &(hex, _) in SIGNATURE_COLOR_PRESETS {
        let selected = hex.eq_ignore_ascii_case(active_hex);
        let srgb = Srgb::from_hex(hex).unwrap_or(ui.palette.accent);
        let fill = srgb.to_iced();
        let (check_srgb, _) = best_text_on_accent(srgb);
        let inner: Element<'a, Message> = if selected {
            icon(
                IconName::Check,
                ui.tokens.scaled(11.0),
                check_srgb.to_iced(),
            )
            .into()
        } else {
            Space::new().into()
        };
        let btn = button(
            container(inner)
                .width(Length::Fixed(size))
                .height(Length::Fixed(size))
                .align_x(Horizontal::Center)
                .align_y(Vertical::Center),
        )
        .padding(0)
        .on_press(wrap_msg(PdfSignCreatorMessage::SetColorHex(
            hex.to_string(),
        )))
        .style(move |_, _| button::Style {
            background: Some(Background::Color(fill)),
            border: Border {
                color: if selected { ring_active } else { ring_idle },
                width: if selected { 2.0 } else { 1.0 },
                radius: (size * 0.5).into(),
            },
            ..button::Style::default()
        });
        swatches = swatches.push(btn);
    }
    let hex_ph = t!("sign.color_hex_ph").into_owned();
    let hex_box = container(text_field(
        ui,
        &hex_ph,
        hex_input,
        Length::Fill,
        ui.tokens.fonts.tabular,
        msg_color_hex_input,
    ))
    .width(Length::Fixed(ui.tokens.scaled(86.0)));

    row![
        text(t!("sign.color_label").into_owned())
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_secondary.to_iced()),
        Space::new().width(Length::Fill),
        swatches,
        hex_box,
    ]
    .spacing(8)
    .align_y(Vertical::Center)
    .into()
}

fn labeled_field<'a>(
    ui: &UiTheme,
    label_key: &'static str,
    value: &str,
    placeholder: &str,
    on_input: fn(String) -> Message,
) -> Element<'a, Message> {
    column![
        text(t!(label_key).into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.text_muted.to_iced()),
        text_field(
            ui,
            placeholder,
            value,
            Length::Fill,
            ui.tokens.fonts.regular,
            on_input,
        ),
    ]
    .spacing(3)
    .into()
}

fn msg_name(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::NameChanged(val))
}
fn msg_title_top(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::TitleTopChanged(val))
}
fn msg_title_sub(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::TitleSubChanged(val))
}
fn msg_owner(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::OwnerChanged(val))
}
fn msg_position(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::PositionChanged(val))
}
fn msg_org(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::OrganizationChanged(val))
}
fn msg_certificate(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::CertificateChanged(val))
}
fn msg_validity(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::ValidityChanged(val))
}
fn msg_issuer(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::IssuerChanged(val))
}
fn msg_note(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::NoteChanged(val))
}
fn msg_color_hex_input(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::SetColorHexInput(val))
}

fn view_stamp_preview<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
    modal_height: f32,
) -> Element<'a, Message> {
    let preview_height = if modal_height < 520.0 {
        ui.tokens.scaled(96.0)
    } else {
        ui.tokens.scaled(120.0)
    };
    let border_col = ui.palette.border.to_iced();
    if let Some(handle) = &creator.preview_handle {
        container(
            ImageWidget::new(handle.clone())
                .width(Length::Fill)
                .height(Length::Fixed(preview_height))
                .content_fit(ContentFit::Contain),
        )
        .width(Length::Fill)
        .padding(8.0)
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .style(move |_| container::Style {
            background: Some(Background::Color(Color::WHITE)),
            border: Border {
                color: border_col,
                width: 1.0,
                radius: 6.0.into(),
            },
            ..container::Style::default()
        })
        .into()
    } else {
        Space::new().height(Length::Fixed(40.0)).into()
    }
}

fn view_stamp_presets<'a>(creator: &'a PdfSignCreatorState, ui: &UiTheme) -> Element<'a, Message> {
    let mut preset_row = Row::new().spacing(6).align_y(Vertical::Center);
    for &preset in StampPreset::ALL {
        let tone = if creator.active_preset == Some(preset) {
            ButtonTone::Primary
        } else {
            ButtonTone::Secondary
        };
        preset_row = preset_row.push(action_button(
            ui,
            t!(preset.label_key()),
            None,
            tone,
            Some(wrap_msg(PdfSignCreatorMessage::ApplyPreset(preset))),
        ));
    }
    column![
        text(t!("sign.presets_label").into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.text_muted.to_iced()),
        preset_row,
    ]
    .spacing(4)
    .into()
}

fn view_field_toggle_chip<'a>(
    ui: &UiTheme,
    label: String,
    active: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let accent_border = ui.palette.accent_border.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.16);
    let hover_bg = ui.palette.surface_hover.to_iced();
    let idle_border = ui.palette.border.to_iced();
    let fg = if active {
        ui.palette.accent_fg.to_iced()
    } else {
        ui.palette.text_secondary.to_iced()
    };
    let radius = ui.tokens.radius.sm;
    let mut content = Row::new().spacing(4).align_y(Vertical::Center);
    if active {
        content = content.push(icon(IconName::Check, ui.tokens.scaled(11.0), fg));
    }
    content = content.push(
        text(label)
            .size(ui.tokens.text.micro)
            .font(if active {
                ui.tokens.fonts.semibold
            } else {
                ui.tokens.fonts.regular
            })
            .color(fg),
    );
    button(
        container(content)
            .width(Length::Fill)
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([4.0, 6.0]))
    .on_press(on_press)
    .style(move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if active {
                accent_soft
            } else if hovered {
                hover_bg
            } else {
                Color::TRANSPARENT
            })),
            text_color: fg,
            border: Border {
                color: if active { accent_border } else { idle_border },
                width: 1.0,
                radius: radius.into(),
            },
            ..button::Style::default()
        }
    })
    .into()
}

fn view_visible_fields_chips<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let build_row = |fields: &[StampFieldToggle]| -> Element<'a, Message> {
        let mut line = Row::new().spacing(6).align_y(Vertical::Center);
        for &field in fields {
            line = line.push(view_field_toggle_chip(
                ui,
                t!(field.label_key()).into_owned(),
                creator.is_field_visible(field),
                wrap_msg(PdfSignCreatorMessage::ToggleField(field)),
            ));
        }
        line.into()
    };
    column![
        text(t!("sign.visible_fields_label").into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.text_muted.to_iced()),
        build_row(StampFieldToggle::ROW_MAIN),
        build_row(StampFieldToggle::ROW_META),
    ]
    .spacing(5)
    .into()
}

fn view_stamp_extra_fields<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
) -> Element<'a, Message> {
    let filled = creator.extra_fields_filled_count();
    let toggle_label = if !creator.show_extra_fields && filled > 0 {
        format!("{} ({filled})", t!("sign.extra_fields_toggle"))
    } else {
        t!("sign.extra_fields_toggle").into_owned()
    };
    let toggle_icon = if creator.show_extra_fields {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    };
    let toggle_btn = action_button(
        ui,
        toggle_label,
        Some(toggle_icon),
        ButtonTone::Ghost,
        Some(wrap_msg(PdfSignCreatorMessage::ToggleExtraFields)),
    );
    if !creator.show_extra_fields {
        return toggle_btn;
    }
    let cert_ph = t!("sign.ph_certificate").into_owned();
    let validity_ph = t!("sign.ph_validity").into_owned();
    let org_ph = t!("sign.ph_organization").into_owned();
    let issuer_ph = t!("sign.ph_issuer").into_owned();
    let note_ph = t!("sign.ph_note").into_owned();
    column![
        toggle_btn,
        row![
            container(labeled_field(
                ui,
                "sign.field_certificate",
                &creator.certificate,
                &cert_ph,
                msg_certificate,
            ))
            .width(Length::FillPortion(1)),
            container(labeled_field(
                ui,
                "sign.field_validity",
                &creator.validity,
                &validity_ph,
                msg_validity,
            ))
            .width(Length::FillPortion(1)),
        ]
        .spacing(8),
        row![
            container(labeled_field(
                ui,
                "sign.field_organization",
                &creator.organization,
                &org_ph,
                msg_org,
            ))
            .width(Length::FillPortion(1)),
            container(labeled_field(
                ui,
                "sign.field_issuer",
                &creator.issuer,
                &issuer_ph,
                msg_issuer,
            ))
            .width(Length::FillPortion(1)),
        ]
        .spacing(8),
        labeled_field(ui, "sign.field_note", &creator.note, &note_ph, msg_note),
    ]
    .spacing(8)
    .into()
}

fn view_combined_facsimile_row<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
    busy: bool,
) -> Element<'a, Message> {
    let has_facsimile = creator.imported_facsimile.is_some() || !creator.strokes.is_empty();
    let status_key = if creator.imported_facsimile.is_some() {
        "sign.facsimile_loaded"
    } else if !creator.strokes.is_empty() {
        "sign.facsimile_drawn"
    } else {
        "sign.combined_draw_hint"
    };
    let mut actions = row![action_button(
        ui,
        t!("sign.load_facsimile_btn"),
        Some(IconName::FolderOpen),
        ButtonTone::Secondary,
        (!busy).then(|| wrap_msg(PdfSignCreatorMessage::PickFacsimileStart)),
    )]
    .spacing(6)
    .align_y(Vertical::Center);
    if has_facsimile {
        actions = actions.push(action_button(
            ui,
            t!("sign.clear_btn"),
            None,
            ButtonTone::Ghost,
            Some(wrap_msg(PdfSignCreatorMessage::ClearFacsimile)),
        ));
    }
    column![
        actions,
        text(t!(status_key).into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.text_muted.to_iced()),
    ]
    .spacing(4)
    .into()
}

fn view_font_scale_row<'a>(creator: &'a PdfSignCreatorState, ui: &UiTheme) -> Element<'a, Message> {
    let font_opts = [
        SegmentedOption::new(StampFontPreset::Small, t!("sign.font_small")),
        SegmentedOption::new(StampFontPreset::Normal, t!("sign.font_normal")),
        SegmentedOption::new(StampFontPreset::Large, t!("sign.font_large")),
    ];
    let active_font = StampFontPreset::from_scale_pct(creator.font_scale_pct);
    row![
        text(t!("sign.font_scale_label").into_owned())
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_secondary.to_iced()),
        Space::new().width(Length::Fill),
        segmented_control(ui, &font_opts, &active_font, |preset| {
            wrap_msg(PdfSignCreatorMessage::SetFontPreset(preset))
        }),
    ]
    .spacing(8)
    .align_y(Vertical::Center)
    .into()
}

fn view_stamp_tab<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
    modal_height: f32,
    busy: bool,
) -> Element<'a, Message> {
    let tpl_opts = [
        SegmentedOption::new(StampTemplate::Classic, t!("sign.tpl_classic")),
        SegmentedOption::new(StampTemplate::Gost, t!("sign.tpl_gost")),
        SegmentedOption::new(StampTemplate::WithBadge, t!("sign.tpl_badge")),
        SegmentedOption::new(StampTemplate::Combined, t!("sign.tpl_combined")),
        SegmentedOption::new(StampTemplate::Compact, t!("sign.tpl_compact")),
    ];
    let owner_ph = t!("sign.ph_owner").into_owned();
    let pos_ph = t!("sign.ph_position").into_owned();

    let mut body = column![
        view_stamp_preview(creator, ui, modal_height),
        column![
            text(t!("sign.template_label").into_owned())
                .size(ui.tokens.text.micro)
                .color(ui.palette.text_muted.to_iced()),
            segmented_control(ui, &tpl_opts, &creator.template, |tpl| {
                wrap_msg(PdfSignCreatorMessage::SetTemplate(tpl))
            }),
        ]
        .spacing(4),
        view_stamp_presets(creator, ui),
        view_color_swatches(ui, &creator.color_hex, &creator.color_hex_input),
        view_font_scale_row(creator, ui),
        labeled_field(
            ui,
            "sign.field_title_top",
            &creator.title_top,
            "",
            msg_title_top,
        ),
        labeled_field(
            ui,
            "sign.field_title_sub",
            &creator.title_sub,
            "",
            msg_title_sub,
        ),
        row![
            container(labeled_field(
                ui,
                "sign.field_owner",
                &creator.owner,
                &owner_ph,
                msg_owner,
            ))
            .width(Length::FillPortion(1)),
            container(labeled_field(
                ui,
                "sign.field_position",
                &creator.position,
                &pos_ph,
                msg_position,
            ))
            .width(Length::FillPortion(1)),
        ]
        .spacing(8),
        view_visible_fields_chips(creator, ui),
        view_stamp_extra_fields(creator, ui),
    ]
    .spacing(8);

    if creator.template == StampTemplate::Combined {
        body = body.push(view_combined_facsimile_row(creator, ui, busy));
    }
    body = body.push(
        text(t!("sign.visual_only_note").into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.text_muted.to_iced()),
    );
    body.into()
}

fn view_draw_tab<'a>(
    creator: &'a PdfSignCreatorState,
    ui: &UiTheme,
    modal_height: f32,
) -> Element<'a, Message> {
    let ink_color =
        Srgb::from_hex(&creator.color_hex).map_or(Color::from_rgb8(17, 24, 39), Srgb::to_iced);
    let border_col = ui.palette.border_strong.to_iced();
    let pad_height = if modal_height < 520.0 {
        ui.tokens.scaled(148.0)
    } else {
        ui.tokens.scaled(186.0)
    };
    let width_opts = [
        SegmentedOption::new(4u8, t!("sign.stroke_thin")),
        SegmentedOption::new(7u8, t!("sign.stroke_medium")),
        SegmentedOption::new(11u8, t!("sign.stroke_thick")),
    ];
    let pad = container(
        Canvas::new(DrawPadCanvas {
            strokes: &creator.strokes,
            ink_color,
            stroke_width: f32::from(creator.draw_width) * 0.55,
            guide_color: Color::from_rgba(0.6, 0.65, 0.72, 0.45),
        })
        .width(Length::Fill)
        .height(Length::Fixed(pad_height)),
    )
    .width(Length::Fill)
    .style(move |_| container::Style {
        border: Border {
            color: border_col,
            width: 1.0,
            radius: 6.0.into(),
        },
        ..container::Style::default()
    });

    let tools_row = row![
        text(t!("sign.stroke_width").into_owned())
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_secondary.to_iced()),
        segmented_control(ui, &width_opts, &creator.draw_width, |w| {
            wrap_msg(PdfSignCreatorMessage::SetDrawWidth(w))
        }),
        Space::new().width(Length::Fill),
        icon_button(
            ui,
            IconName::Undo,
            ButtonTone::Ghost,
            (!creator.strokes.is_empty()).then(|| wrap_msg(PdfSignCreatorMessage::UndoStroke)),
        ),
        action_button(
            ui,
            t!("sign.clear_btn"),
            None,
            ButtonTone::Ghost,
            (!creator.strokes.is_empty()).then(|| wrap_msg(PdfSignCreatorMessage::ClearStrokes)),
        ),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    column![
        text(t!("sign.draw_hint").into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.text_muted.to_iced()),
        pad,
        view_color_swatches(ui, &creator.color_hex, &creator.color_hex_input),
        tools_row,
    ]
    .spacing(8)
    .into()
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
        PdfSignCreatorMessage::DrawStart(nx, ny) => {
            creator.imported_facsimile = None;
            creator.strokes.push(vec![(*nx, *ny)]);
        }
        PdfSignCreatorMessage::DrawMove(nx, ny) => {
            if let Some(stroke) = creator.strokes.last_mut() {
                let far_enough = stroke
                    .last()
                    .is_none_or(|&(lx, ly)| (*nx - lx).hypot(*ny - ly) >= DRAW_MIN_POINT_DIST);
                if far_enough {
                    stroke.push((*nx, *ny));
                }
            }
        }
        PdfSignCreatorMessage::UndoStroke => {
            creator.strokes.pop();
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

fn apply_creator_field_message(
    creator: &mut PdfSignCreatorState,
    msg: PdfSignCreatorMessage,
    lang: ResolvedLanguage,
) -> bool {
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
        PdfSignCreatorMessage::DrawEnd
        | PdfSignCreatorMessage::Close
        | PdfSignCreatorMessage::Save
        | PdfSignCreatorMessage::PickFacsimileStart
        | PdfSignCreatorMessage::PickFacsimilePicked(_, _) => false,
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
        &creator.strokes,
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
        let (id, image_file, old_facsimile_file, default_width_ratio, pfx_path) =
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
