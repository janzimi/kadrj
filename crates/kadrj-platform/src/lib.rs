//! Cross-platform OS integration, versioned config, and window placement for KadrJ.

pub const CRATE_NAME: &str = "kadrj-platform";

#[cfg(test)]
mod tests {
    use super::CRATE_NAME;

    #[test]
    fn crate_name_matches() {
        assert_eq!(CRATE_NAME, "kadrj-platform");
    }
}
