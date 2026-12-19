//! Background batch worker invoked from OS context menus.

fn wired_crates() -> [&'static str; 2] {
    [kadrj_platform::CRATE_NAME, kadrj_resizer::CRATE_NAME]
}

fn main() {
    let crates = wired_crates();
    println!("kadrj-worker stub ready: {}", crates.join(", "));
}

#[cfg(test)]
mod tests {
    use super::wired_crates;

    #[test]
    fn worker_wiring_matches_spec() {
        assert_eq!(wired_crates(), ["kadrj-platform", "kadrj-resizer"]);
    }
}
