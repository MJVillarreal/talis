/// The .exe icon (GPUI also uses resource 1 for the window).
fn main() {
    println!("cargo:rerun-if-changed=assets/talis-files.rc");
    println!("cargo:rerun-if-changed=assets/talis-files.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/talis-files.rc", embed_resource::NONE).manifest_optional().unwrap();
    }
}
