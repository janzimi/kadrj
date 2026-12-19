//! Thin Iced GUI binary for KadrJ.

fn wired_crates() -> ([&'static str; 4], iced::Size) {
    (
        [
            kadrj_platform::CRATE_NAME,
            kadrj_ui::CRATE_NAME,
            kadrj_resizer::CRATE_NAME,
            kadrj_viewer::CRATE_NAME,
        ],
        kadrj_ui::default_window_size(),
    )
}

fn main() {
    let (crates, size) = wired_crates();
    println!(
        "KadrJ workspace stub ready: {} ({:.0}x{:.0})",
        crates.join(", "),
        size.width,
        size.height
    );
}

#[cfg(test)]
mod tests {
    use super::wired_crates;

    #[test]
    fn gui_wiring_matches_spec() {
        let (crates, size) = wired_crates();
        assert_eq!(
            crates,
            [
                "kadrj-platform",
                "kadrj-ui",
                "kadrj-resizer",
                "kadrj-viewer"
            ]
        );
        assert!(size.width > 0.0 && size.height > 0.0);
    }
}
