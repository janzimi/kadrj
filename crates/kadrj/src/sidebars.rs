//! Left vertical thumbnail/page strip (`~144 px`, `Pages | Files` tabs + fixed bottom pager)
//! and right two-level Properties panel (`~274 px`, summary card + collapsible metadata table).

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{
    Column, Id, Image, Space, button, column, container, opaque, row, scrollable, text, text_input,
};
use iced::{Background, Border, Color, Element, Length, Padding, Shadow};
use kadrj_pdf::PdfOutlineItem;
use kadrj_platform::{FilmstripThumbSize, UiLayoutConfig};
use kadrj_ui::{IconName, TooltipPosition, UiTheme, hairline_h, hairline_v, icon, ui_tooltip};
use kadrj_viewer::{format_aspect_ratio, format_file_size};
use rust_i18n::t;

use crate::app::{FilmstripTab, KadrjApp, Message};
use crate::overlays::{PanelShadowKind, ui_panel_shadow};

const RIGHT_SIDEBAR_WIDTH: f32 = 274.0;
const FILMSTRIP_PAD_TOP: f32 = 8.0;
const FILMSTRIP_SPACING: f32 = 6.0;
const FILMSTRIP_LABEL_HEIGHT: f32 = 16.0;
const FILMSTRIP_ITEM_GAP: f32 = 3.0;

const fn thumb_box_height(size: FilmstripThumbSize, is_pages: bool) -> f32 {
    match (size, is_pages) {
        (FilmstripThumbSize::Compact, true) => 62.0,
        (FilmstripThumbSize::Compact, false) => 58.0,
        (FilmstripThumbSize::Standard, true) => 82.0,
        (FilmstripThumbSize::Standard, false) => 78.0,
        (FilmstripThumbSize::Large, true) => 112.0,
        (FilmstripThumbSize::Large, false) => 106.0,
    }
}

#[must_use]
pub fn filmstrip_scroll_id() -> Id {
    Id::new("kadrj-filmstrip-scroll")
}

#[must_use]
pub fn filmstrip_item_span(
    ui: &UiTheme,
    layout: &UiLayoutConfig,
    is_pages: bool,
    index: usize,
) -> (f32, f32) {
    let box_h = ui
        .tokens
        .scaled(thumb_box_height(layout.sidebar_thumb_size, is_pages));
    let label_extra = if layout.sidebar_show_labels {
        FILMSTRIP_ITEM_GAP + ui.tokens.scaled(FILMSTRIP_LABEL_HEIGHT)
    } else {
        0.0
    };
    let item_h = box_h + label_extra;
    let top = FILMSTRIP_PAD_TOP + (index as f32) * (item_h + FILMSTRIP_SPACING);
    (top, top + item_h)
}

fn compact_icon_btn<'a>(
    ui: &UiTheme,
    icon_name: IconName,
    icon_px: f32,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let hover_bg = ui.palette.surface_hover.to_iced();
    let fg_normal = ui.palette.text_secondary.to_iced();
    let fg_hover = ui.palette.text_primary.to_iced();
    let fg_disabled = ui.palette.text_muted.to_iced();
    let radius = ui.tokens.radius.sm;
    let side = ui.tokens.scaled(24.0);
    let color = if on_press.is_some() {
        fg_normal
    } else {
        fg_disabled
    };

    button(
        container(icon(icon_name, ui.tokens.scaled(icon_px), color))
            .width(Length::Fixed(side))
            .height(Length::Fixed(side))
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
    )
    .padding(0)
    .on_press_maybe(on_press)
    .style(move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if hovered {
                hover_bg
            } else {
                Color::TRANSPARENT
            })),
            text_color: if hovered { fg_hover } else { color },
            border: Border {
                radius: radius.into(),
                ..Border::default()
            },
            ..button::Style::default()
        }
    })
    .into()
}

fn tab_chip<'a>(
    ui: &UiTheme,
    label: impl Into<String>,
    active: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let active_bg = ui.palette.canvas.to_iced();
    let text_col = if active {
        ui.palette.text_primary.to_iced()
    } else {
        ui.palette.text_muted.to_iced()
    };

    button(
        text(label.into())
            .size(ui.tokens.text.micro)
            .font(ui.tokens.fonts.semibold)
            .color(text_col),
    )
    .padding(Padding::from([2.0, 6.0]))
    .on_press(on_press)
    .style(move |_, _| button::Style {
        background: Some(Background::Color(if active {
            active_bg
        } else {
            Color::TRANSPARENT
        })),
        text_color: text_col,
        border: Border {
            radius: 4.0.into(),
            ..Border::default()
        },
        ..button::Style::default()
    })
    .into()
}

fn icon_tab_chip<'a>(
    ui: &UiTheme,
    icon_name: IconName,
    tip: impl Into<String>,
    active: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let active_bg = ui.palette.canvas.to_iced();
    let hover_bg = ui.palette.surface_hover.to_iced();
    let icon_col = if active {
        ui.palette.accent_fg.to_iced()
    } else {
        ui.palette.text_muted.to_iced()
    };
    let btn = button(
        container(icon(icon_name, ui.tokens.scaled(13.0), icon_col))
            .width(Length::Fixed(ui.tokens.scaled(22.0)))
            .height(Length::Fixed(ui.tokens.scaled(20.0)))
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
    )
    .padding(0)
    .on_press(on_press)
    .style(move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if active {
                active_bg
            } else if hovered {
                hover_bg
            } else {
                Color::TRANSPARENT
            })),
            text_color: icon_col,
            border: Border {
                radius: 4.0.into(),
                ..Border::default()
            },
            ..button::Style::default()
        }
    });
    ui_tooltip(ui, btn, tip, TooltipPosition::Bottom)
}

fn active_outline_index(items: &[PdfOutlineItem], current_page: usize) -> Option<usize> {
    let mut best: Option<(usize, usize)> = None;
    for (idx, item) in items.iter().enumerate() {
        if let Some(page) = item.page_index
            && page <= current_page
            && best.is_none_or(|(_, best_page)| page > best_page)
        {
            best = Some((idx, page));
        }
    }
    best.map(|(idx, _)| idx)
}

fn outline_list_item<'a>(
    ui: &UiTheme,
    item: &PdfOutlineItem,
    active: bool,
) -> Element<'a, Message> {
    let has_target = item.page_index.is_some();
    let indent = f32::from(item.depth.min(4)) * 8.0;
    let accent_soft = ui.palette.accent.to_iced_alpha(0.16);
    let accent_border = ui.palette.accent_border.to_iced();
    let hover_bg = ui.palette.surface_hover.to_iced();
    let fg = if active {
        ui.palette.accent_fg.to_iced()
    } else if has_target {
        ui.palette.text_primary.to_iced()
    } else {
        ui.palette.text_muted.to_iced()
    };
    let mut content = row![
        text(item.title.clone())
            .size(ui.tokens.text.micro)
            .font(if active {
                ui.tokens.fonts.semibold
            } else {
                ui.tokens.fonts.regular
            })
            .color(fg)
            .width(Length::Fill),
    ]
    .spacing(4)
    .align_y(Vertical::Top);
    if let Some(page) = item.page_index {
        content = content.push(
            text((page + 1).to_string())
                .size(ui.tokens.text.micro)
                .font(ui.tokens.fonts.tabular)
                .color(if active {
                    fg
                } else {
                    ui.palette.text_muted.to_iced()
                }),
        );
    }
    button(content)
        .width(Length::Fill)
        .padding(Padding {
            top: 4.0,
            right: 6.0,
            bottom: 4.0,
            left: 6.0 + indent,
        })
        .on_press_maybe(item.page_index.map(Message::SelectPage))
        .style(move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: Some(Background::Color(if active {
                    accent_soft
                } else if hovered && has_target {
                    hover_bg
                } else {
                    Color::TRANSPARENT
                })),
                text_color: fg,
                border: Border {
                    color: if active {
                        accent_border
                    } else {
                        Color::TRANSPARENT
                    },
                    width: if active { 1.0 } else { 0.0 },
                    radius: 5.0.into(),
                },
                ..button::Style::default()
            }
        })
        .into()
}

fn page_list_item<'a>(app: &'a KadrjApp, ui: &UiTheme, page_index: usize) -> Element<'a, Message> {
    let active = page_index == app.current_page;
    let accent_border = ui.palette.accent_border.to_iced();
    let accent_fg = ui.palette.accent_fg.to_iced();
    let hover_border = ui.palette.border_strong.to_iced();
    let box_bg = ui.palette.surface_sunken.to_iced();
    let box_h = ui.tokens.scaled(thumb_box_height(
        app.config.ui_layout.sidebar_thumb_size,
        true,
    ));
    let label_h = ui.tokens.scaled(FILMSTRIP_LABEL_HEIGHT);

    let thumb_handle = app
        .pdf_thumbs
        .get(&page_index)
        .or_else(|| app.tiff_thumbs.get(&page_index));
    let preview: Element<'a, Message> = if let Some(handle) = thumb_handle {
        container(
            Image::new(handle.clone())
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .into()
    } else {
        container(icon(
            if app.is_pdf_active() {
                IconName::FilePdf
            } else {
                IconName::Image
            },
            20.0,
            if active {
                accent_fg
            } else {
                ui.palette.text_muted.to_iced()
            },
        ))
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .into()
    };

    let thumb_box = container(preview)
        .width(Length::Fill)
        .height(Length::Fixed(box_h))
        .padding(3.0)
        .style(move |_| container::Style {
            background: Some(Background::Color(box_bg)),
            border: Border {
                color: if active {
                    accent_border
                } else {
                    Color::TRANSPARENT
                },
                width: 2.0,
                radius: 6.0.into(),
            },
            ..container::Style::default()
        });

    let item_content: Element<'a, Message> = if app.config.ui_layout.sidebar_show_labels {
        let label = container(
            text(format!("{} {}", t!("sidebar.page_n"), page_index + 1))
                .size(ui.tokens.text.micro)
                .font(if active {
                    ui.tokens.fonts.semibold
                } else {
                    ui.tokens.fonts.tabular
                })
                .color(if active {
                    accent_fg
                } else {
                    ui.palette.text_muted.to_iced()
                }),
        )
        .width(Length::Fill)
        .height(Length::Fixed(label_h))
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center);

        column![thumb_box, label]
            .spacing(3)
            .align_x(Horizontal::Center)
            .width(Length::Fill)
            .into()
    } else {
        thumb_box.into()
    };

    button(item_content)
        .width(Length::Fill)
        .padding(0)
        .on_press(Message::SelectPage(page_index))
        .style(move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: Some(Background::Color(Color::TRANSPARENT)),
                border: Border {
                    color: if !active && hovered {
                        hover_border
                    } else {
                        Color::TRANSPARENT
                    },
                    width: 1.0,
                    radius: 6.0.into(),
                },
                ..button::Style::default()
            }
        })
        .into()
}

fn file_list_item<'a>(app: &'a KadrjApp, ui: &UiTheme, entry_index: usize) -> Element<'a, Message> {
    let entry = &app.catalog.entries()[entry_index];
    let active = app.catalog.current_index() == Some(entry_index);
    let accent_border = ui.palette.accent_border.to_iced();
    let accent_fg = ui.palette.accent_fg.to_iced();
    let hover_border = ui.palette.border_strong.to_iced();
    let box_bg = ui.palette.surface_sunken.to_iced();
    let box_h = ui.tokens.scaled(thumb_box_height(
        app.config.ui_layout.sidebar_thumb_size,
        false,
    ));
    let label_h = ui.tokens.scaled(FILMSTRIP_LABEL_HEIGHT);

    let preview: Element<'a, Message> = if let Some(handle) = app.file_thumbs.get(&entry.path) {
        container(
            Image::new(handle.clone())
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .into()
    } else {
        let icon_kind = if entry.kind.is_document() {
            IconName::FilePdf
        } else {
            IconName::Image
        };
        container(icon(
            icon_kind,
            20.0,
            if active {
                accent_fg
            } else {
                ui.palette.text_muted.to_iced()
            },
        ))
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .into()
    };

    let thumb_box = container(preview)
        .width(Length::Fill)
        .height(Length::Fixed(box_h))
        .padding(3.0)
        .style(move |_| container::Style {
            background: Some(Background::Color(box_bg)),
            border: Border {
                color: if active {
                    accent_border
                } else {
                    Color::TRANSPARENT
                },
                width: 2.0,
                radius: 6.0.into(),
            },
            ..container::Style::default()
        });

    let item_content: Element<'a, Message> = if app.config.ui_layout.sidebar_show_labels {
        let label = container(
            text(entry.file_name.clone())
                .size(ui.tokens.text.micro)
                .wrapping(text::Wrapping::None)
                .font(if active {
                    ui.tokens.fonts.semibold
                } else {
                    ui.tokens.fonts.regular
                })
                .color(if active {
                    accent_fg
                } else {
                    ui.palette.text_muted.to_iced()
                }),
        )
        .width(Length::Fill)
        .height(Length::Fixed(label_h))
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center);

        column![thumb_box, label]
            .spacing(3)
            .align_x(Horizontal::Center)
            .width(Length::Fill)
            .into()
    } else {
        thumb_box.into()
    };

    button(item_content)
        .width(Length::Fill)
        .padding(0)
        .on_press(Message::SelectCatalogIndex(entry_index))
        .style(move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: Some(Background::Color(Color::TRANSPARENT)),
                border: Border {
                    color: if !active && hovered {
                        hover_border
                    } else {
                        Color::TRANSPARENT
                    },
                    width: 1.0,
                    radius: 6.0.into(),
                },
                ..button::Style::default()
            }
        })
        .into()
}

fn view_filmstrip_pager<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let multipage_pages = app.sidebar_has_doc_tabs() && app.filmstrip_tab != FilmstripTab::Files;
    let (current_idx, total, prev_msg, next_msg) = if multipage_pages {
        let total_pages = app.total_pages();
        (
            app.current_page,
            total_pages,
            (app.current_page > 0).then(|| Message::SelectPage(app.current_page - 1)),
            (app.current_page + 1 < total_pages).then(|| Message::SelectPage(app.current_page + 1)),
        )
    } else {
        let count = app.catalog.len();
        let cur = app.catalog.current_index().unwrap_or(0);
        let can_step = count > 1;
        (
            cur,
            count.max(usize::from(app.active_path.is_some())),
            can_step.then_some(Message::TriggerAction(kadrj_viewer::ActionId::PrevFile)),
            can_step.then_some(Message::TriggerAction(kadrj_viewer::ActionId::NextFile)),
        )
    };
    let _ = current_idx;

    let input_bg = ui.palette.canvas.to_iced();
    let border_strong = ui.palette.border_strong.to_iced();
    let accent_border = ui.palette.accent_border.to_iced();
    let accent_soft = ui.palette.accent.to_iced_alpha(0.28);
    let text_primary = ui.palette.text_primary.to_iced();
    let text_muted = ui.palette.text_muted.to_iced();

    let page_field = text_input("", &app.page_input_value)
        .on_input(Message::PageInputChanged)
        .on_submit(Message::PageInputSubmit)
        .width(Length::Fixed(ui.tokens.scaled(36.0)))
        .padding(Padding::from([2.0, 4.0]))
        .size(ui.tokens.text.micro)
        .font(ui.tokens.fonts.tabular)
        .align_x(Horizontal::Center)
        .style(move |theme, status| {
            let is_focused = !matches!(
                status,
                text_input::Status::Active
                    | text_input::Status::Hovered
                    | text_input::Status::Disabled
            );
            text_input::Style {
                background: Background::Color(input_bg),
                border: Border {
                    color: if is_focused {
                        accent_border
                    } else {
                        border_strong
                    },
                    width: 1.0,
                    radius: 4.0.into(),
                },
                value: text_primary,
                placeholder: text_muted,
                selection: accent_soft,
                ..text_input::default(theme, status)
            }
        });

    let center_counter = row![
        page_field,
        text(format!("/ {total}"))
            .size(ui.tokens.text.micro)
            .font(ui.tokens.fonts.tabular)
            .color(ui.palette.text_muted.to_iced()),
    ]
    .spacing(4)
    .align_y(Vertical::Center);

    let (prev_tip, next_tip) = if multipage_pages {
        (t!("keyact.prev_item"), t!("keyact.next_item"))
    } else {
        (t!("keyact.prev_file"), t!("keyact.next_file"))
    };

    container(
        row![
            ui_tooltip(
                ui,
                compact_icon_btn(ui, IconName::ChevronLeft, 13.0, prev_msg),
                prev_tip,
                TooltipPosition::Top,
            ),
            Space::new().width(Length::Fill),
            center_counter,
            Space::new().width(Length::Fill),
            ui_tooltip(
                ui,
                compact_icon_btn(ui, IconName::ChevronRight, 13.0, next_msg),
                next_tip,
                TooltipPosition::Top,
            ),
        ]
        .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .height(Length::Fixed(ui.tokens.scaled(36.0)))
    .padding(Padding::from([0.0, 6.0]))
    .align_y(Vertical::Center)
    .into()
}

fn view_filmstrip_header<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    has_doc_tabs: bool,
    has_outline: bool,
) -> Element<'a, Message> {
    let tabs_bg = ui.palette.surface_sunken.to_iced();
    let header_left: Element<'a, Message> = if has_doc_tabs && has_outline {
        container(
            row![
                icon_tab_chip(
                    ui,
                    IconName::FilePdf,
                    t!("sidebar.pages"),
                    app.filmstrip_tab == FilmstripTab::Pages,
                    Message::SetFilmstripTab(FilmstripTab::Pages),
                ),
                icon_tab_chip(
                    ui,
                    IconName::Outline,
                    t!("sidebar.outline"),
                    app.filmstrip_tab == FilmstripTab::Outline,
                    Message::SetFilmstripTab(FilmstripTab::Outline),
                ),
                icon_tab_chip(
                    ui,
                    IconName::FolderOpen,
                    t!("sidebar.files"),
                    app.filmstrip_tab == FilmstripTab::Files,
                    Message::SetFilmstripTab(FilmstripTab::Files),
                ),
            ]
            .spacing(2),
        )
        .padding(2.0)
        .style(move |_| container::Style {
            background: Some(Background::Color(tabs_bg)),
            border: Border {
                radius: 5.0.into(),
                ..Border::default()
            },
            ..container::Style::default()
        })
        .into()
    } else if has_doc_tabs {
        container(
            row![
                tab_chip(
                    ui,
                    t!("sidebar.pages"),
                    app.filmstrip_tab == FilmstripTab::Pages,
                    Message::SetFilmstripTab(FilmstripTab::Pages),
                ),
                tab_chip(
                    ui,
                    t!("sidebar.files"),
                    app.filmstrip_tab == FilmstripTab::Files,
                    Message::SetFilmstripTab(FilmstripTab::Files),
                ),
            ]
            .spacing(2),
        )
        .padding(2.0)
        .style(move |_| container::Style {
            background: Some(Background::Color(tabs_bg)),
            border: Border {
                radius: 5.0.into(),
                ..Border::default()
            },
            ..container::Style::default()
        })
        .into()
    } else {
        text(t!("sidebar.files").into_owned())
            .size(ui.tokens.text.micro)
            .font(ui.tokens.fonts.semibold)
            .color(ui.palette.text_muted.to_iced())
            .into()
    };

    container(
        row![
            header_left,
            Space::new().width(Length::Fill),
            ui_tooltip(
                ui,
                compact_icon_btn(ui, IconName::Close, 12.0, Some(Message::ToggleFilmstrip)),
                t!("tip.hide_sidebar"),
                TooltipPosition::Bottom,
            ),
        ]
        .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .height(Length::Fixed(ui.tokens.scaled(32.0)))
    .padding(Padding {
        top: 0.0,
        right: 4.0,
        bottom: 0.0,
        left: 6.0,
    })
    .align_y(Vertical::Center)
    .into()
}

pub fn view_left_filmstrip<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let sidebar_bg = ui.palette.surface.to_iced();
    let has_doc_tabs = app.sidebar_has_doc_tabs();
    let has_outline = app.pdf_has_outline();
    let total_pages = app.total_pages();
    let header = view_filmstrip_header(app, ui, has_doc_tabs, has_outline);
    let mut list = Column::new().spacing(FILMSTRIP_SPACING).padding(Padding {
        top: FILMSTRIP_PAD_TOP,
        right: 12.0,
        bottom: 8.0,
        left: 8.0,
    });
    if has_outline
        && app.filmstrip_tab == FilmstripTab::Outline
        && let Some(info) = &app.pdf_info
    {
        let active_idx = active_outline_index(&info.outline, app.current_page);
        for (idx, item) in info.outline.iter().enumerate() {
            list = list.push(outline_list_item(ui, item, active_idx == Some(idx)));
        }
    } else if has_doc_tabs && app.filmstrip_tab != FilmstripTab::Files {
        for page_idx in 0..total_pages {
            list = list.push(page_list_item(app, ui, page_idx));
        }
    } else {
        for idx in 0..app.catalog.len() {
            list = list.push(file_list_item(app, ui, idx));
        }
    }

    let width_px = ui
        .tokens
        .scaled(f32::from(app.config.ui_layout.sidebar_width_px));
    let panel_body = container(
        column![
            header,
            hairline_h(ui),
            scrollable(list)
                .id(filmstrip_scroll_id())
                .on_scroll(Message::FilmstripScrolled)
                .height(Length::Fill),
            hairline_h(ui),
            view_filmstrip_pager(app, ui),
        ]
        .width(Length::Fill)
        .height(Length::Fill),
    )
    .width(Length::Fixed(width_px))
    .height(Length::Fill)
    .style(move |_| container::Style {
        background: Some(Background::Color(sidebar_bg)),
        ..container::Style::default()
    });

    row![panel_body, hairline_v(ui)].height(Length::Fill).into()
}

fn prop_row<'a>(
    ui: &UiTheme,
    label: impl Into<String>,
    value: impl Into<String>,
) -> Element<'a, Message> {
    column![
        text(label.into())
            .size(ui.tokens.text.micro)
            .color(ui.palette.text_muted.to_iced()),
        text(value.into())
            .size(ui.tokens.text.caption)
            .font(ui.tokens.fonts.tabular)
            .color(ui.palette.text_primary.to_iced()),
    ]
    .spacing(2)
    .into()
}

fn view_props_details<'a>(app: &'a KadrjApp, ui: &UiTheme) -> Element<'a, Message> {
    let mut table = Column::new().spacing(6);
    let exif = app.active_properties.as_ref().and_then(|p| p.exif.as_ref());

    let mut rows: Vec<(String, String)> = Vec::new();
    if let Some(meta) = exif {
        let has_combined_camera = meta.camera.is_some();
        if let Some(camera) = &meta.camera {
            rows.push(("Camera".to_string(), camera.clone()));
        }
        for (k, v) in &meta.details {
            if has_combined_camera && (k == "Camera" || k == "Make") {
                continue;
            }
            rows.push((k.clone(), v.clone()));
        }
    }

    if rows.is_empty() {
        table = table.push(
            text(t!("props.no_meta").into_owned())
                .size(ui.tokens.text.micro)
                .color(ui.palette.text_muted.to_iced()),
        );
    } else {
        for (k, v) in rows {
            table = table.push(
                row![
                    text(k)
                        .size(ui.tokens.text.micro)
                        .color(ui.palette.text_muted.to_iced())
                        .width(Length::FillPortion(2)),
                    text(v)
                        .size(ui.tokens.text.micro)
                        .font(ui.tokens.fonts.mono)
                        .color(ui.palette.text_primary.to_iced())
                        .width(Length::FillPortion(3)),
                ]
                .spacing(6),
            );
        }
    }
    table.into()
}

fn format_props_label(props: &kadrj_viewer::MediaProperties) -> String {
    match &props.mismatch_extension {
        Some(ext) => format!("{} (.{ext})", props.format_label),
        None => props.format_label.clone(),
    }
}

pub fn view_properties_panel<'a>(
    app: &'a KadrjApp,
    ui: &UiTheme,
    overlay: bool,
) -> Element<'a, Message> {
    let panel_bg = ui.palette.surface.to_iced();
    let drawer_shadow = if overlay {
        ui_panel_shadow(
            ui,
            app.config.ui_layout.panel_shadows,
            PanelShadowKind::SideDrawer,
        )
    } else {
        Shadow::default()
    };

    let header = container(
        row![
            text(t!("props.title").into_owned())
                .size(ui.tokens.text.caption)
                .font(ui.tokens.fonts.semibold)
                .color(ui.palette.text_primary.to_iced()),
            Space::new().width(Length::Fill),
            ui_tooltip(
                ui,
                compact_icon_btn(ui, IconName::Close, 13.0, Some(Message::ToggleProperties)),
                t!("tip.hide_props"),
                TooltipPosition::Bottom,
            ),
        ]
        .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .height(Length::Fixed(ui.tokens.scaled(36.0)))
    .padding(Padding {
        top: 0.0,
        right: 6.0,
        bottom: 0.0,
        left: 12.0,
    })
    .align_y(Vertical::Center);

    let mut content = Column::new().spacing(11).padding(12.0);
    if let Some(path) = &app.active_path {
        let name = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let folder = path
            .parent()
            .map_or_else(String::new, |p| p.display().to_string());
        content = content
            .push(prop_row(ui, t!("props.filename"), name))
            .push(prop_row(ui, t!("props.folder"), folder));
    }

    if let Some(props) = &app.active_properties {
        let size_text = format_file_size(props.size_bytes, app.size_units());
        if let Some((w, h)) = props.dimensions {
            let dims_text = format!("{w} × {h} ({})", format_aspect_ratio(w, h));
            content = content.push(
                row![
                    container(prop_row(ui, t!("props.size"), size_text))
                        .width(Length::FillPortion(1)),
                    container(prop_row(ui, t!("props.dimensions"), dims_text))
                        .width(Length::FillPortion(1)),
                ]
                .spacing(8),
            );
        } else {
            content = content.push(prop_row(ui, t!("props.size"), size_text));
        }

        content = content.push(prop_row(ui, t!("props.format"), format_props_label(props)));

        if app.total_pages() > 1 {
            content = content.push(prop_row(
                ui,
                t!("props.pages"),
                app.total_pages().to_string(),
            ));
        }
    }

    if let Some(pdf_info) = &app.pdf_info {
        let mut lines = Vec::new();
        if let Some(ver) = &pdf_info.pdf_version {
            lines.push(format!("PDF {ver}"));
        }
        if let Some(paper) = pdf_info.primary_paper_label() {
            lines.push(paper);
        }
        if !lines.is_empty() {
            content = content.push(prop_row(ui, "PDF", lines.join(" · ")));
        }
    }

    content = content
        .push(hairline_h(ui))
        .push(
            text(t!("props.details").into_owned())
                .size(ui.tokens.text.micro)
                .font(ui.tokens.fonts.semibold)
                .color(ui.palette.text_muted.to_iced()),
        )
        .push(view_props_details(app, ui));

    let panel_body = container(
        column![
            header,
            hairline_h(ui),
            scrollable(content).height(Length::Fill),
        ]
        .width(Length::Fill)
        .height(Length::Fill),
    )
    .width(Length::Fixed(ui.tokens.scaled(RIGHT_SIDEBAR_WIDTH)))
    .height(Length::Fill)
    .style(move |_| container::Style {
        background: Some(Background::Color(panel_bg)),
        shadow: drawer_shadow,
        ..container::Style::default()
    });

    let panel = row![hairline_v(ui), panel_body].height(Length::Fill);
    if overlay { opaque(panel) } else { panel.into() }
}
