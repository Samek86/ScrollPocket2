// Embeds res/app.rc (Windows manifest: per-monitor DPI v2, long paths; the
// app icon).
fn main() {
    println!("cargo:rerun-if-changed=res/app.rc");
    println!("cargo:rerun-if-changed=res/app.manifest");
    println!("cargo:rerun-if-changed=res/scrollpocket2.ico");
    // The identity package and its certificate are made on Windows by
    // scripts\make-package.ps1. Other checkouts can still build; they just
    // have no package identity to install.
    package_file("scrollpocket2.msix");
    package_file("scrollpocket2.cer");
    // Its DLLs come from System32 only: the setup runs in the downloads
    // folder, where anyone's DLL may lie, and asks for an administrator.
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    let rc = if std::env::var_os("CARGO_FEATURE_STORE").is_some() { store_resources() } else { "res/app.rc".into() };
    embed_resource::compile(rc, embed_resource::NONE)
        .manifest_required()
        .expect("failed to compile res/app.rc");
}

/// Copies a generated package file into `OUT_DIR` for `include_bytes!`, or
/// leaves an empty stand-in so a checkout without the generated files still
/// compiles.
fn package_file(name: &str) -> std::path::PathBuf {
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let source = std::path::Path::new("package").join(name);
    println!("cargo:rerun-if-changed={}", source.display());
    let dest = out.join(name);
    if source.is_file() {
        std::fs::copy(&source, &dest).expect("copy package file");
    } else {
        println!("cargo:warning={} is missing; package identity won't work in this build", source.display());
        std::fs::write(&dest, []).expect("write package placeholder");
    }
    dest
}

/// The Store's package gives the app its identity, so its manifest names no
/// other package.
fn store_resources() -> std::path::PathBuf {
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let here = std::env::current_dir().expect("the project's folder");
    let manifest = std::fs::read_to_string("res/app.manifest").expect("app.manifest");
    let kept: Vec<&str> = manifest.lines().filter(|l| !l.trim_start().starts_with("<msix ")).collect();
    assert_eq!(kept.len() + 1, manifest.lines().count(), "one <msix> line");
    std::fs::write(out.join("store.manifest"), kept.join("\n")).expect("store.manifest");
    let path = |p: std::path::PathBuf| p.display().to_string().replace('\\', "/");
    let rc = format!("1 24 \"{}\"\n1 ICON \"{}\"\n", path(out.join("store.manifest")), path(here.join("res/scrollpocket2.ico")));
    std::fs::write(out.join("store.rc"), rc).expect("store.rc");
    out.join("store.rc")
}
