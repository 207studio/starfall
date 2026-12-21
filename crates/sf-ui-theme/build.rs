use std::path::PathBuf;

fn main() {
    let manifest_dir = PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR not set"),
    );
    let ui_dir = manifest_dir.join("ui");
    println!("cargo:slint_dir={}", ui_dir.display());
    println!("cargo:rerun-if-changed={}", ui_dir.display());
}
