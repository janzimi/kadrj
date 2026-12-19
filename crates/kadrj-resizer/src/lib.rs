//! Modular image resizing, conversion, and PDF compression/merge core.

pub const CRATE_NAME: &str = "kadrj-resizer";

#[cfg(test)]
mod tests {
    use super::CRATE_NAME;

    #[test]
    fn crate_name_matches() {
        assert_eq!(CRATE_NAME, "kadrj-resizer");
    }
}
