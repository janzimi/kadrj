use std::env;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=kadrj.manifest");
    println!("cargo:rerun-if-changed=locales");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os != "windows" || target_env != "msvc" {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let manifest_path = manifest_dir.join("kadrj.manifest");
    if let Some(path_str) = manifest_path.to_str() {
        println!("cargo:rustc-link-arg-bin=kadrj=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bin=kadrj=/MANIFESTINPUT:{path_str}");
    }
}
