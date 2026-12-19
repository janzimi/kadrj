//! Windows Explorer and Arke COM shell extension for KadrJ.

pub const CRATE_NAME: &str = "kadrj-win-shell";

#[cfg(test)]
mod tests {
    use super::CRATE_NAME;

    #[test]
    fn crate_name_matches() {
        assert_eq!(CRATE_NAME, "kadrj-win-shell");
    }
}
