//! Interactive embedded `PDF` signature hover highlight, floating status pill, and
//! `Signature Properties` modal dialog with direct `.cer` (`DER`) export.

use std::path::PathBuf;

use iced::alignment::{Horizontal, Vertical};
use iced::widget::canvas::{self, Frame, Path as CanvasPath};
use iced::widget::{Column, Row, Space, column, container, row, text};
use iced::{Background, Border, Color, Element, Length, Padding, Point, Rectangle, Size, Task};
use kadrj_platform::ResolvedLanguage;
use kadrj_resizer::{PdfSigIntegrity, PdfSignatureRecord, inspect_pdf_signatures_file};
use kadrj_ui::{
    ButtonTone, IconName, ModalDialogSpec, UiTheme, action_button, hairline_h, icon, icon_button,
    modal_dialog_custom,
};
use rust_i18n::t;

use super::PdfSignMessage;
use super::profile_io::sanitize_export_stem;
use crate::app::{KadrjApp, Message};
use crate::viewer_canvas::{pdf_layout_origin, snap_pdf_page_rect};

#[derive(Debug, Clone)]
pub enum PdfSigInspectMessage {
    Loaded {
        generation: u64,
        records: Vec<PdfSignatureRecord>,
    },
    Select(usize),
    Close,
    ExportCerStart,
    ExportCerPicked(u64, Option<PathBuf>),
}

#[derive(Debug, Default)]
pub(crate) struct PdfSigInspectState {
    pub(crate) records: Vec<PdfSignatureRecord>,
    pub(crate) hovered_index: Option<usize>,
    pub(crate) active_modal: Option<usize>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PdfHoveredSigOverlay<'a> {
    pub(crate) page_index: usize,
    pub(crate) rect: [f32; 4],
    pub(crate) integrity: PdfSigIntegrity,
    pub(crate) covers_whole_document: bool,
    pub(crate) signer_name: &'a str,
}

fn wrap_inspect(msg: PdfSigInspectMessage) -> Message {
    Message::PdfSign(PdfSignMessage::Inspect(msg))
}

fn status_colors(ui: &UiTheme, integrity: PdfSigIntegrity) -> (Color, Color, IconName) {
    let is_light = ui.palette.variant.is_light();
    match integrity {
        PdfSigIntegrity::Valid => {
            let fg = if is_light {
                Color::from_rgb8(21, 128, 61)
            } else {
                Color::from_rgb8(74, 222, 128)
            };
            let bg = Color { a: 0.14, ..fg };
            (fg, bg, IconName::Check)
        }
        PdfSigIntegrity::Modified => {
            let fg = ui.palette.danger.to_iced();
            let bg = ui.palette.danger.to_iced_alpha(0.14);
            (fg, bg, IconName::Warning)
        }
        PdfSigIntegrity::UnknownAlgorithm => {
            let fg = if is_light {
                Color::from_rgb8(161, 98, 7)
            } else {
                Color::from_rgb8(250, 204, 21)
            };
            let bg = Color { a: 0.14, ..fg };
            (fg, bg, IconName::Info)
        }
    }
}

const fn short_status_key(integrity: PdfSigIntegrity, covers_whole: bool) -> &'static str {
    match integrity {
        PdfSigIntegrity::Valid if covers_whole => "sign.inspect_short_valid",
        PdfSigIntegrity::Valid => "sign.inspect_short_valid_updated",
        PdfSigIntegrity::Modified => "sign.inspect_short_modified",
        PdfSigIntegrity::UnknownAlgorithm => "sign.inspect_short_unknown",
    }
}

const fn banner_keys(
    integrity: PdfSigIntegrity,
    covers_whole: bool,
) -> (&'static str, &'static str) {
    match integrity {
        PdfSigIntegrity::Valid if covers_whole => (
            "sign.inspect_status_valid_title",
            "sign.inspect_status_valid_desc",
        ),
        PdfSigIntegrity::Valid => (
            "sign.inspect_status_valid_title",
            "sign.inspect_status_valid_updated_desc",
        ),
        PdfSigIntegrity::Modified => (
            "sign.inspect_status_modified_title",
            "sign.inspect_status_modified_desc",
        ),
        PdfSigIntegrity::UnknownAlgorithm => (
            "sign.inspect_status_unknown_title",
            "sign.inspect_status_unknown_desc",
        ),
    }
}

pub(crate) fn draw_pdf_hovered_sig(
    frame: &mut Frame,
    ui: &UiTheme,
    hovered: PdfHoveredSigOverlay<'_>,
    page_index: usize,
    page_rect: Rectangle,
) {
    if hovered.page_index != page_index {
        return;
    }
    let [norm_left, norm_top, norm_width, norm_height] = hovered.rect;
    let sig_rect = Rectangle::new(
        Point::new(
            page_rect.x + norm_left * page_rect.width,
            page_rect.y + norm_top * page_rect.height,
        ),
        Size::new(
            (norm_width * page_rect.width).max(4.0),
            (norm_height * page_rect.height).max(4.0),
        ),
    );
    let (border_color, fill_color, _) = status_colors(ui, hovered.integrity);
    let soft_fill = Color {
        a: 0.11,
        ..fill_color
    };
    frame.fill_rectangle(sig_rect.position(), sig_rect.size(), soft_fill);
    let outline = CanvasPath::rectangle(sig_rect.position(), sig_rect.size());
    frame.stroke(
        &outline,
        canvas::Stroke::default()
            .with_color(border_color)
            .with_width(1.75),
    );
}

fn hovered_sig_screen_rect(app: &KadrjApp, hovered: PdfHoveredSigOverlay<'_>) -> Option<Rectangle> {
    let layout = app.pdf_layout.as_ref()?;
    let bounds = Size::new(
        app.viewport_size.width as f32,
        app.viewport_size.height as f32,
    );
    let (origin_x, origin_y) =
        pdf_layout_origin(layout, bounds, (app.pdf_scroll_x, app.pdf_scroll_y));
    let scale = app.pdf_render_scale();
    for row in &layout.rows {
        for page in &row.pages {
            if page.page_index == hovered.page_index {
                let (page_rect, _, _) =
                    snap_pdf_page_rect(Point::ORIGIN, (origin_x, origin_y), page, scale);
                let [norm_left, norm_top, norm_width, norm_height] = hovered.rect;
                return Some(Rectangle::new(
                    Point::new(
                        page_rect.x + norm_left * page_rect.width,
                        page_rect.y + norm_top * page_rect.height,
                    ),
                    Size::new(
                        (norm_width * page_rect.width).max(4.0),
                        (norm_height * page_rect.height).max(4.0),
                    ),
                ));
            }
        }
    }
    None
}

fn pill_anchor_layout(
    sig_rect: Rectangle,
    vp_width: f32,
    vp_height: f32,
) -> (Horizontal, Vertical, Padding) {
    let sig_center_x = sig_rect.x + sig_rect.width * 0.5;
    let (align_x, pad_left, pad_right) = if sig_center_x > vp_width * 0.5 {
        let right =
            (vp_width - (sig_rect.x + sig_rect.width)).clamp(8.0, (vp_width - 120.0).max(8.0));
        (Horizontal::Right, 8.0, right)
    } else {
        let left = sig_rect.x.clamp(8.0, (vp_width - 120.0).max(8.0));
        (Horizontal::Left, left, 8.0)
    };
    let (align_y, pad_top, pad_bottom) = if sig_rect.y >= 46.0 {
        let bottom = (vp_height - sig_rect.y + 6.0).clamp(8.0, (vp_height - 32.0).max(8.0));
        (Vertical::Bottom, 8.0, bottom)
    } else {
        let top = (sig_rect.y + sig_rect.height + 6.0).clamp(8.0, (vp_height - 32.0).max(8.0));
        (Vertical::Top, top, 8.0)
    };
    (
        align_x,
        align_y,
        Padding {
            top: pad_top,
            right: pad_right,
            bottom: pad_bottom,
            left: pad_left,
        },
    )
}

#[must_use]
pub(crate) fn view_pdf_hovered_sig_pill<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
) -> Option<Element<'a, Message>> {
    let hovered = app.active_hovered_sig_overlay()?;
    let sig_rect = hovered_sig_screen_rect(app, hovered)?;
    let vp_width = app.viewport_size.width as f32;
    let vp_height = app.viewport_size.height as f32;
    if vp_width < 40.0
        || vp_height < 40.0
        || sig_rect.y + sig_rect.height < 0.0
        || sig_rect.y > vp_height
    {
        return None;
    }
    let (status_fg, _, status_icon) = status_colors(ui, hovered.integrity);
    let surface = ui.palette.overlay_surface.to_iced();
    let border_col = ui.palette.overlay_border.to_iced();
    let label_col = ui.palette.overlay_text.to_iced();
    let status_text = t!(short_status_key(
        hovered.integrity,
        hovered.covers_whole_document
    ))
    .into_owned();
    let signer_label = if hovered.signer_name.is_empty() {
        t!("sign.inspect_title").into_owned()
    } else {
        hovered.signer_name.to_string()
    };
    let radius = ui.tokens.radius.md;
    let pill = container(
        row![
            icon(status_icon, ui.tokens.scaled(14.0), status_fg),
            text(signer_label)
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.semibold)
                .color(label_col),
            text("·").size(ui.tokens.text.caption).color(border_col),
            text(status_text)
                .size(ui.tokens.text.micro)
                .color(status_fg),
        ]
        .spacing(6)
        .align_y(Vertical::Center),
    )
    .padding(Padding::from([5.0, 10.0]))
    .style(move |_| container::Style {
        background: Some(Background::Color(surface)),
        border: Border {
            color: border_col,
            width: 1.0,
            radius: radius.into(),
        },
        ..container::Style::default()
    });
    let (align_x, align_y, pad) = pill_anchor_layout(sig_rect, vp_width, vp_height);
    Some(
        container(pill)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(pad)
            .align_x(align_x)
            .align_y(align_y)
            .into(),
    )
}

fn view_detail_row<'a>(
    ui: &UiTheme,
    label_key: &'static str,
    value: String,
    tabular: bool,
) -> Element<'a, Message> {
    row![
        text(format!("{}:", t!(label_key)))
            .size(ui.tokens.text.caption)
            .color(ui.palette.text_muted.to_iced())
            .width(Length::Fixed(ui.tokens.scaled(138.0))),
        text(value)
            .size(ui.tokens.text.caption)
            .font(if tabular {
                ui.tokens.fonts.tabular
            } else {
                ui.tokens.fonts.regular
            })
            .color(ui.palette.text_primary.to_iced())
            .width(Length::Fill),
    ]
    .spacing(8)
    .align_y(Vertical::Top)
    .into()
}

fn view_status_banner<'a>(ui: &UiTheme, record: &PdfSignatureRecord) -> Element<'a, Message> {
    let (fg, bg, icon_name) = status_colors(ui, record.integrity);
    let (title_key, desc_key) = banner_keys(record.integrity, record.covers_whole_document);
    let border_col = Color { a: 0.45, ..fg };
    let radius = ui.tokens.radius.sm;
    container(
        row![
            icon(icon_name, ui.tokens.scaled(18.0), fg),
            column![
                text(t!(title_key).into_owned())
                    .size(ui.tokens.text.body)
                    .font(ui.tokens.fonts.semibold)
                    .color(fg),
                text(t!(desc_key).into_owned())
                    .size(ui.tokens.text.micro)
                    .color(ui.palette.text_secondary.to_iced()),
            ]
            .spacing(3)
            .width(Length::Fill),
        ]
        .spacing(10)
        .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([10.0, 12.0]))
    .style(move |_| container::Style {
        background: Some(Background::Color(bg)),
        border: Border {
            color: border_col,
            width: 1.0,
            radius: radius.into(),
        },
        ..container::Style::default()
    })
    .into()
}

fn view_sig_details_column<'a>(
    ui: &UiTheme,
    record: &PdfSignatureRecord,
    is_ru: bool,
) -> Element<'a, Message> {
    let mut details = Column::new().spacing(6);
    if !record.signer_name.is_empty() {
        details = details.push(view_detail_row(
            ui,
            "sign.inspect_signer",
            record.signer_name.clone(),
            false,
        ));
    }
    let position = record.cert.display_position();
    if !position.is_empty() {
        details = details.push(view_detail_row(
            ui,
            "sign.field_position",
            position.to_string(),
            false,
        ));
    }
    if !record.cert.organization.is_empty() {
        details = details.push(view_detail_row(
            ui,
            "sign.field_organization",
            record.cert.organization.clone(),
            false,
        ));
    }
    if let Some(time) = &record.signing_time {
        let val = if record.has_timestamp_token {
            format!("{time} (TSP)")
        } else {
            time.clone()
        };
        details = details.push(view_detail_row(ui, "sign.signing_date_label", val, true));
    }
    if !record.cert.serial_hex.is_empty() {
        details = details.push(view_detail_row(
            ui,
            "sign.field_certificate",
            record.cert.serial_hex.clone(),
            true,
        ));
    }
    if !record.cert.issuer_name.is_empty() {
        details = details.push(view_detail_row(
            ui,
            "sign.field_issuer",
            record.cert.issuer_name.clone(),
            false,
        ));
    }
    let validity = record.cert.validity_localized(is_ru);
    if !validity.is_empty() {
        details = details.push(view_detail_row(ui, "sign.field_validity", validity, true));
    }
    if let Some(reason) = &record.reason {
        details = details.push(view_detail_row(
            ui,
            "sign.inspect_reason",
            reason.clone(),
            false,
        ));
    }
    if let Some(location) = &record.location {
        details = details.push(view_detail_row(
            ui,
            "sign.inspect_location",
            location.clone(),
            false,
        ));
    }
    details.into()
}

#[must_use]
pub(crate) fn view_sig_inspect_dialog<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let Some(idx) = app.pdf_sign.inspect.active_modal else {
        return Space::new().into();
    };
    let Some(record) = app.pdf_sign.inspect.records.get(idx) else {
        return Space::new().into();
    };
    let total = app.pdf_sign.inspect.records.len();
    let is_ru = app.config.resolved_language() == ResolvedLanguage::Ru;
    let busy = app.pdf_sign.is_busy();
    let details = view_sig_details_column(ui, record, is_ru);

    let header_actions = (total > 1).then(|| {
        row![
            icon_button(
                ui,
                IconName::ChevronLeft,
                ButtonTone::Ghost,
                (idx > 0).then(|| wrap_inspect(PdfSigInspectMessage::Select(idx - 1))),
            ),
            text(format!("{} / {total}", idx + 1))
                .size(ui.tokens.text.micro)
                .font(ui.tokens.fonts.tabular)
                .color(ui.palette.text_secondary.to_iced()),
            icon_button(
                ui,
                IconName::ChevronRight,
                ButtonTone::Ghost,
                (idx + 1 < total).then(|| wrap_inspect(PdfSigInspectMessage::Select(idx + 1))),
            ),
        ]
        .spacing(4)
        .align_y(Vertical::Center)
        .into()
    });

    let can_export_cer = !busy && !record.cert_der.is_empty();
    let footer = Row::new()
        .width(Length::Fill)
        .spacing(8)
        .align_y(Vertical::Center)
        .push(action_button(
            ui,
            t!("sign.inspect_export_cer_btn"),
            Some(IconName::Save),
            ButtonTone::Secondary,
            can_export_cer.then(|| wrap_inspect(PdfSigInspectMessage::ExportCerStart)),
        ))
        .push(Space::new().width(Length::Fill))
        .push(action_button(
            ui,
            t!("btn.close"),
            None,
            ButtonTone::Primary,
            Some(wrap_inspect(PdfSigInspectMessage::Close)),
        ));

    let body = column![view_status_banner(ui, record), hairline_h(ui), details].spacing(10);
    let modal_width = ui
        .tokens
        .scaled(540.0)
        .min((app.window_size.width - 32.0).max(320.0));
    let modal_height = ui
        .tokens
        .scaled(520.0)
        .min((app.window_size.height - 32.0).max(260.0));

    modal_dialog_custom(
        ui,
        ModalDialogSpec {
            title: t!("sign.inspect_title").into_owned(),
            title_icon: Some(IconName::Info),
            header_actions,
            body: body.into(),
            footer: Some(footer.into()),
            on_close: Some((
                wrap_inspect(PdfSigInspectMessage::Close),
                t!("btn.close").into_owned(),
            )),
            max_width: Some(modal_width),
            max_height: Some(modal_height),
        },
    )
}

impl KadrjApp {
    pub(crate) fn is_pdf_sig_inspect_interactive(&self) -> bool {
        self.is_pdf_active()
            && !self.is_pdf_sign_open()
            && !self.is_editing_tool_active()
            && !self.is_compress_panel_open()
            && !self.pdf_tools.text_tool_active
            && !self.pdf_sign.inspect.records.is_empty()
    }

    pub(crate) fn active_hovered_sig_overlay(&self) -> Option<PdfHoveredSigOverlay<'_>> {
        if !self.is_pdf_sig_inspect_interactive() {
            return None;
        }
        let idx = self.pdf_sign.inspect.hovered_index?;
        let rec = self.pdf_sign.inspect.records.get(idx)?;
        let rect = rec.rect?;
        Some(PdfHoveredSigOverlay {
            page_index: rec.page_index,
            rect,
            integrity: rec.integrity,
            covers_whole_document: rec.covers_whole_document,
            signer_name: &rec.signer_name,
        })
    }

    pub(crate) fn spawn_pdf_signature_inspect_task(&self) -> Task<Message> {
        let Some(path) = self.active_path.clone() else {
            return Task::none();
        };
        if self.session_pdf_password(&path).is_some() {
            return Task::none();
        }
        let generation = self.pdf_generation;
        Task::perform(
            async move { inspect_pdf_signatures_file(&path).unwrap_or_default() },
            move |records| {
                wrap_inspect(PdfSigInspectMessage::Loaded {
                    generation,
                    records,
                })
            },
        )
    }

    fn start_inspect_export_cer_dialog(&mut self) -> Task<Message> {
        if self.pdf_sign.is_busy() {
            return Task::none();
        }
        let Some(record) = self
            .pdf_sign
            .inspect
            .active_modal
            .and_then(|idx| self.pdf_sign.inspect.records.get(idx))
        else {
            return Task::none();
        };
        if record.cert_der.is_empty() {
            return Task::none();
        }
        let generation = self.media_generation;
        self.pdf_sign.dialog_generation = Some(generation);
        let stem = sanitize_export_stem(&record.signer_name, "certificate");
        let suggested = format!("{stem}.cer");
        Task::perform(
            async move {
                rfd::AsyncFileDialog::new()
                    .add_filter("X.509 Certificate (*.cer)", &["cer"])
                    .set_file_name(suggested)
                    .save_file()
                    .await
                    .map(|handle| handle.path().to_path_buf())
            },
            move |picked| wrap_inspect(PdfSigInspectMessage::ExportCerPicked(generation, picked)),
        )
    }

    pub(super) fn handle_pdf_sig_inspect_message(
        &mut self,
        msg: PdfSigInspectMessage,
    ) -> Task<Message> {
        match msg {
            PdfSigInspectMessage::Loaded {
                generation,
                records,
            } => {
                if generation == self.pdf_generation {
                    self.pdf_sign.inspect.records = records;
                    self.pdf_sign.inspect.hovered_index = None;
                    if self
                        .pdf_sign
                        .inspect
                        .active_modal
                        .is_some_and(|idx| idx >= self.pdf_sign.inspect.records.len())
                    {
                        self.pdf_sign.inspect.active_modal = None;
                    }
                }
                Task::none()
            }
            PdfSigInspectMessage::Select(idx) => {
                if idx < self.pdf_sign.inspect.records.len() {
                    self.pdf_sign.inspect.active_modal = Some(idx);
                }
                Task::none()
            }
            PdfSigInspectMessage::Close => {
                self.pdf_sign.inspect.active_modal = None;
                Task::none()
            }
            PdfSigInspectMessage::ExportCerStart => self.start_inspect_export_cer_dialog(),
            PdfSigInspectMessage::ExportCerPicked(gen_id, picked) => {
                if self.pdf_sign.dialog_generation == Some(gen_id) {
                    self.pdf_sign.dialog_generation = None;
                }
                if let Some(dest_path) = picked
                    && let Some(cert_der) = self
                        .pdf_sign
                        .inspect
                        .active_modal
                        .and_then(|idx| self.pdf_sign.inspect.records.get(idx))
                        .map(|rec| rec.cert_der.clone())
                    && !cert_der.is_empty()
                {
                    self.write_exported_cer_file(&dest_path, &cert_der);
                }
                Task::none()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use iced::alignment::{Horizontal, Vertical};
    use iced::{Point, Rectangle, Size};
    use kadrj_resizer::PdfSigIntegrity;

    use super::{pill_anchor_layout, short_status_key};

    #[test]
    fn pill_anchor_flips_when_near_top_or_right_edge() {
        let top_left_sig = Rectangle::new(Point::new(40.0, 20.0), Size::new(180.0, 70.0));
        let (ax, ay, pad) = pill_anchor_layout(top_left_sig, 1000.0, 800.0);
        assert_eq!(ax, Horizontal::Left);
        assert_eq!(ay, Vertical::Top);
        assert!((pad.top - 96.0).abs() < 1e-3);

        let bottom_right_sig = Rectangle::new(Point::new(650.0, 620.0), Size::new(220.0, 80.0));
        let (rx, ry, rpad) = pill_anchor_layout(bottom_right_sig, 1000.0, 800.0);
        assert_eq!(rx, Horizontal::Right);
        assert_eq!(ry, Vertical::Bottom);
        assert!((rpad.bottom - 186.0).abs() < 1e-3);
        assert!((rpad.right - 130.0).abs() < 1e-3);

        assert_eq!(
            short_status_key(PdfSigIntegrity::Valid, true),
            "sign.inspect_short_valid"
        );
        assert_eq!(
            short_status_key(PdfSigIntegrity::Modified, true),
            "sign.inspect_short_modified"
        );
    }
}
