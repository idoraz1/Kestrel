//! Gives kestrel.exe its icon and version details (what Windows shows under Properties).

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/kestrel.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/kestrel.ico")
        .set("ProductName", "Kestrel")
        .set("FileDescription", "Kestrel")
        .set("CompanyName", "Kestrel contributors")
        .set("LegalCopyright", "Copyright (C) 2026 Kestrel contributors. GNU GPL v3.")
        .set("OriginalFilename", "kestrel.exe");
    // Without the Windows SDK's rc.exe Kestrel still builds, only without an icon.
    if let Err(e) = res.compile() {
        println!("cargo:warning=no icon and version details: {e}");
    }
}
