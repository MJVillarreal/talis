/// The .exe icon (GPUI also uses resource 1 for the installer's window).
fn main() {
    println!("cargo:rerun-if-changed=assets/talis-shot.rc");
    println!("cargo:rerun-if-changed=assets/talis-shot.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/talis-shot.rc", embed_resource::NONE).manifest_optional().unwrap();
    }
}
