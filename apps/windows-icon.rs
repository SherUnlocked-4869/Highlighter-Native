//! Shared by the tray host and the GPUI window executable.
fn main() {
    let assets = std::path::Path::new("../host/assets");
    let rc = assets.join("highlighter.rc");
    println!("cargo:rerun-if-changed={}", rc.display());
    println!(
        "cargo:rerun-if-changed={}",
        assets.join("Highlighter-Native.ico").display()
    );
    embed_resource::compile(rc, embed_resource::ParamsIncludeDirs([assets]))
        .manifest_required()
        .expect("Failed to embed the Highlighter application icon");
}
