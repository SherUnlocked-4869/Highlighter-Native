use std::process::Command;

#[test]
fn version_prints_the_workspace_version_and_exits() {
    let result = Command::new(env!("CARGO_BIN_EXE_highlighter-native"))
        .arg("--version")
        .output()
        .expect("could not run Highlighter Native");

    assert!(result.status.success());
    assert_eq!(
        String::from_utf8(result.stdout).unwrap().trim(),
        concat!("Highlighter Native ", env!("CARGO_PKG_VERSION"))
    );
}
