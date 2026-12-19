//! Isolated PDF rendering, text search/selection, page operations, and PKCS#12 signing engine.

pub const CRATE_NAME: &str = "kadrj-pdf";

#[cfg(test)]
mod tests {
    use super::CRATE_NAME;

    #[test]
    fn crate_name_matches() {
        assert_eq!(CRATE_NAME, "kadrj-pdf");
    }
}
