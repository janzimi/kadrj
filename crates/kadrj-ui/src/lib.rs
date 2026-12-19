//! Pure Iced design system for KadrJ: palettes, OKLCH accents, tokens, icons, and base widgets.

pub const CRATE_NAME: &str = "kadrj-ui";

#[must_use]
pub fn default_window_size() -> iced::Size {
    iced::Size::new(1024.0, 680.0)
}

#[cfg(test)]
mod tests {
    use super::{CRATE_NAME, default_window_size};

    #[test]
    fn crate_name_and_window_size() {
        assert_eq!(CRATE_NAME, "kadrj-ui");
        let size = default_window_size();
        assert!((size.width - 1024.0).abs() < f32::EPSILON);
        assert!((size.height - 680.0).abs() < f32::EPSILON);
    }
}
