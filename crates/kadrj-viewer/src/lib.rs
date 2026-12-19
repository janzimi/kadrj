//! Headless, unit-testable viewer state: folder catalog, preloader, fitting, editing, and printing.

pub const CRATE_NAME: &str = "kadrj-viewer";

#[must_use]
pub fn core_dependencies() -> (&'static str, &'static str) {
    (kadrj_resizer::CRATE_NAME, kadrj_pdf::CRATE_NAME)
}

#[cfg(test)]
mod tests {
    use super::{CRATE_NAME, core_dependencies};

    #[test]
    fn dependencies_wire_cleanly() {
        assert_eq!(CRATE_NAME, "kadrj-viewer");
        assert_eq!(core_dependencies(), ("kadrj-resizer", "kadrj-pdf"));
    }
}
