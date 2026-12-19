/// The .exe icon (GPUI also uses resource 1 for the installer's window).
fn main() {
    println!("cargo:rerun-if-changed=assets/talis-notes.rc");
    println!("cargo:rerun-if-changed=assets/talis-notes.ico");
    println!("cargo:rerun-if-changed=Cargo.toml");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let version = ["MAJOR", "MINOR", "PATCH"].map(|part| format!("{part}={}", std::env::var(format!("CARGO_PKG_VERSION_{part}")).unwrap()));
        embed_resource::compile("assets/talis-notes.rc", &version).manifest_optional().unwrap();
    }
}
