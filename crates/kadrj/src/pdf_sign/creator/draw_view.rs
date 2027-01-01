//! Freehand signature drawing canvas and color palette controls for the signature creator.

use iced::alignment::{Horizontal, Vertical};
use iced::widget::canvas::{self, Action, Frame, Geometry, Path as CanvasPath, Stroke};
use iced::widget::{Canvas, Row, Space, button, column, container, row, text};
use iced::{
    Background, Border, Color, Element, Event, Length, Point, Rectangle, Renderer, Theme, mouse,
};
use kadrj_ui::{
    ButtonTone, IconName, SegmentedOption, Srgb, UiTheme, action_button, best_text_on_accent, icon,
    icon_button, segmented_control, text_field,
};
use kadrj_viewer::SIGNATURE_COLOR_PRESETS;
use rust_i18n::t;

use super::{PdfSignCreatorMessage, PdfSignCreatorState, wrap_msg};
use crate::app::Message;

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

fn msg_color_hex_input(val: String) -> Message {
    wrap_msg(PdfSignCreatorMessage::SetColorHexInput(val))
}

pub(super) fn view_color_swatches<'a>(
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

pub(super) fn view_draw_tab<'a>(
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
            strokes: creator.strokes.as_slice(),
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
            ButtonTone::Secondary,
            (!creator.strokes.is_empty()).then(|| wrap_msg(PdfSignCreatorMessage::ClearStrokes)),
        ),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    let hint_key = if creator.strokes.is_empty() && creator.existing_drawn_frame.is_some() {
        "sign.draw_replace_hint"
    } else {
        "sign.draw_hint"
    };
    column![
        text(t!(hint_key).into_owned())
            .size(ui.tokens.text.micro)
            .color(ui.palette.text_muted.to_iced()),
        pad,
        view_color_swatches(ui, &creator.color_hex, &creator.color_hex_input),
        tools_row,
    ]
    .spacing(8)
    .into()
}
