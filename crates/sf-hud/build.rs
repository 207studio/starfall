use std::collections::HashMap;
use std::path::PathBuf;

fn main() {
    let manifest_dir = PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR not set"),
    );
    let theme_dir = std::env::var_os("DEP_SF_UI_THEME_SLINT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest_dir.join("../sf-ui-theme/ui"));
    let ui_dir = manifest_dir.join("ui");

    println!("cargo:rerun-if-changed={}", ui_dir.display());
    println!("cargo:rerun-if-changed={}", theme_dir.display());

    let mut libraries = HashMap::new();
    libraries.insert("sf-ui-theme".to_string(), theme_dir);

    let config = slint_build::CompilerConfiguration::new()
        .with_edition((1, 19))
        .with_library_paths(libraries);
    slint_build::compile_with_config(ui_dir.join("hud.slint"), config)
        .expect("failed to compile ui/hud.slint");
}
