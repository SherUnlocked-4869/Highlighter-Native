fn main() {
    println!("cargo:rerun-if-changed=octans");
    println!("cargo:rerun-if-changed=bridge.c");
    cc::Build::new()
        .include("octans/include")
        .std("c11")
        .flag_if_supported("/utf-8")
        // An undeclared allocator is treated as returning int by MSVC C,
        // truncating its pointer on x64 even in an otherwise successful build.
        .flag_if_supported("/we4013")
        .flag_if_supported("-Werror=implicit-function-declaration")
        .define("_CRT_SECURE_NO_WARNINGS", None)
        .files([
            "octans/core/hid_enum.c",
            "octans/core/hid_dev.c",
            "octans/core/hid_parse.c",
            "octans/engine/frame.c",
            "octans/engine/family_request.c",
            "octans/engine/hidpp.c",
            "octans/engine/sony_h9.c",
            "octans/engine/misiom.c",
            "bridge.c",
        ])
        .compile("battery_protocols");
    for library in ["hid", "setupapi", "cfgmgr32", "uuid"] {
        println!("cargo:rustc-link-lib={library}");
    }
}
