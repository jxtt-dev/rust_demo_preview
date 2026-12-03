//! Build script: embed the launcher icon and version info in the executable.
//!
//! The launcher is Windows-only, and Cargo selects build dependencies by host,
//! so `winresource` exists only on a Windows host. The guard keeps another
//! host from failing here before `main.rs` reports the missing platform.

#[cfg(windows)]
fn main() {
    println!("cargo:rerun-if-changed=assets/rust_demo_preview_icon.ico");
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_icon("assets/rust_demo_preview_icon.ico")
        .set("ProductName", "Rust Demo Preview")
        .set("FileDescription", "Rust Demo Preview Launcher")
        .set("CompanyName", "jxtt-dev")
        .set("LegalCopyright", "Copyright (c) 2026 jxtt-dev")
        .set("InternalName", "RustDemoPreview")
        .set("OriginalFilename", "RustDemoPreview.exe");
    if let Err(error) = resource.compile() {
        panic!("embed the launcher resources: {error}");
    }
    // The WebView2 static loader carries a release CRT default. The MSVC
    // linker drops it in debug builds so it does not report LNK4098.
    if std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|env| env == "msvc")
        && std::env::var("PROFILE").is_ok_and(|profile| profile == "debug")
    {
        println!("cargo:rustc-link-arg=/NODEFAULTLIB:MSVCRT");
    }
}

#[cfg(not(windows))]
fn main() {}
