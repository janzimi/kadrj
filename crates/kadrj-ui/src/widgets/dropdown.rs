//! Theme-styled dropdown selector built on `iced::widget::pick_list`.

use std::fmt;

use iced::overlay::menu;
use iced::widget::pick_list;
use iced::{Background, Border, Element, Length, Padding, Shadow, Vector};

use crate::widgets::UiTheme;
use crate::widgets::text_field::text_field_padding_y;

#[derive(Debug, Clone)]
pub struct DropdownOption<T> {
    pub value: T,
    pub label: String,
}

impl<T> DropdownOption<T> {
    #[must_use]
    pub fn new(value: T, label: impl Into<String>) -> Self {
        Self {
            value,
            label: label.into(),
        }
    }
}

impl<T: PartialEq> PartialEq for DropdownOption<T> {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

impl<T: Eq> Eq for DropdownOption<T> {}

impl<T> fmt::Display for DropdownOption<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.label)
    }
}

#[must_use]
pub fn dropdown<'a, T, Message, F>(
    ui: &UiTheme,
    options: Vec<DropdownOption<T>>,
    selected: Option<&T>,
    width: Length,
    on_select: F,
) -> Element<'a, Message>
where
    T: PartialEq + Clone + 'a,
    Message: Clone + 'a,
    F: Fn(T) -> Message + 'a,
{
    let selected_option = selected.and_then(|val| {
        options
            .iter()
            .find(|option| &option.value == val)
            .cloned()
    });

    let pal = ui.palette;
    let elev = ui.tokens.elevation;
    let radius = ui.tokens.radius.md;
    let menu_radius = ui.tokens.radius.lg;
    let border_width = ui.tokens.control.border_width;
    let v_pad = text_field_padding_y(ui);

    let (menu_bg, menu_border, menu_text, menu_hover_bg) = if pal.variant.is_light() {
        (
            pal.surface.to_iced(),
            pal.border.to_iced(),
            pal.text_primary.to_iced(),
            pal.nav_active.to_iced(),
        )
    } else {
        (
            pal.overlay_surface.to_iced(),
            pal.overlay_border.to_iced(),
            pal.overlay_text.to_iced(),
            pal.overlay_border.to_iced(),
        )
    };
    let menu_shadow = Shadow {
        color: pal.shadow_color.to_iced_alpha(pal.toast_shadow_alpha),
        offset: Vector::new(0.0, elev.toast_offset_y),
        blur_radius: elev.toast_blur,
    };

    pick_list(options, selected_option, move |opt| on_select(opt.value))
        .width(width)
        .text_size(ui.tokens.text.body)
        .padding(Padding::from([v_pad, ui.tokens.spacing.md]))
        .style(move |theme, status| {
            let mut style = pick_list::default(theme, status);
            let (bg, border_color) = match status {
                pick_list::Status::Active => (pal.surface_raised.to_iced(), pal.border_strong.to_iced()),
                pick_list::Status::Hovered => (pal.surface_hover.to_iced(), pal.border_strong.to_iced()),
                pick_list::Status::Opened { .. } => {
                    (pal.surface_pressed.to_iced(), pal.accent.to_iced())
                }
            };
            style.text_color = pal.text_primary.to_iced();
            style.placeholder_color = pal.text_muted.to_iced();
            style.handle_color = pal.text_secondary.to_iced();
            style.background = Background::Color(bg);
            style.border = Border {
                color: border_color,
                width: border_width,
                radius: radius.into(),
            };
            style
        })
        .menu_style(move |theme| {
            let mut style = menu::default(theme);
            style.background = Background::Color(menu_bg);
            style.text_color = menu_text;
            style.selected_text_color = menu_text;
            style.selected_background = Background::Color(menu_hover_bg);
            style.border = Border {
                color: menu_border,
                width: border_width,
                radius: menu_radius.into(),
            };
            style.shadow = menu_shadow;
            style
        })
        .into()
}