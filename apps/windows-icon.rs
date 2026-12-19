//! Shared by the tray host and the GPUI window executable.
#[path = "host/src/build_id.rs"]
pub mod build_id;

fn main() {
    let assets = std::path::Path::new("../host/assets");
    let rc = assets.join("highlighter.rc");
    println!("cargo:rerun-if-env-changed=HL_NATIVE_BUILD");
    println!("cargo:rerun-if-changed=../host/src/build_id.rs");
    println!("cargo:rerun-if-changed={}", rc.display());
    println!(
        "cargo:rerun-if-changed={}",
        assets.join("Highlighter-Native.ico").display()
    );
    let rc = match std::env::var("HL_NATIVE_BUILD") {
        Ok(stamp) => {
            let version = env!("CARGO_PKG_VERSION");
            let build = build_id::BuildId::parse(version, &stamp).expect("Invalid HL_NATIVE_BUILD");
            let source = std::fs::read_to_string(rc).unwrap();
            let numeric = version.replace('.', ",");
            let revision = build.revision;
            let resource = format!(
                r#"{source}
1 VERSIONINFO
FILEVERSION {numeric},{revision}
PRODUCTVERSION {numeric},{revision}
FILETYPE 1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "ProductName", "Highlighter Native\0"
      VALUE "ProductVersion", "{version}\0"
      VALUE "FileVersion", "{version}.{revision}\0"
      VALUE "Comments", "{stamp}\0"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
            );
            let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap())
                .join("identified.rc");
            std::fs::write(&out, resource).unwrap();
            out
        }
        Err(std::env::VarError::NotPresent) => rc,
        Err(_) => panic!("Invalid HL_NATIVE_BUILD"),
    };
    embed_resource::compile(rc, embed_resource::ParamsIncludeDirs([assets]))
        .manifest_required()
        .expect("Failed to embed the Highlighter application icon");
}
