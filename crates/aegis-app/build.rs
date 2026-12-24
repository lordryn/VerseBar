#[cfg(windows)]
fn main() {
    println!("cargo:rerun-if-changed=app.manifest");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_manifest_file("app.manifest");
        res.set("ProductName", "VerseBar");
        res.set("FileDescription", "VerseBar — Star Citizen Cockpit Bar");
        res.set("InternalName", "versebar");
        res.set("OriginalFilename", "versebar.exe");
        res.set("LegalCopyright", "Copyright (c) 2026 VerseBar Contributors");

        if let Ok(version) = std::env::var("CARGO_PKG_VERSION") {
            res.set("ProductVersion", &version);
            res.set("FileVersion", &version);
        }

        res.compile()
            .expect("failed to embed Windows app manifest and VERSIONINFO via winresource");
    }
}

#[cfg(not(windows))]
fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
}
