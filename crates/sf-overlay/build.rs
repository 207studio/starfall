fn main() {
    println!("cargo:rerun-if-changed=objc/overlay_macos.m");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    compile_macos();
}

#[cfg(target_os = "macos")]
fn compile_macos() {
    cc::Build::new()
        .file("objc/overlay_macos.m")
        .flag("-fobjc-arc")
        .flag("-fmodules")
        .compile("sf_overlay_macos");
    println!("cargo:rustc-link-lib=framework=Cocoa");
    println!("cargo:rustc-link-lib=framework=QuartzCore");
    println!("cargo:rustc-link-lib=framework=CoreGraphics");
}

#[cfg(not(target_os = "macos"))]
fn compile_macos() {}
