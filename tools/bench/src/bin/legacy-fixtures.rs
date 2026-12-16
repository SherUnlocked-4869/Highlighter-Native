// Generate fresh, writable test locations. Never launch Electron or alter its login item here.
use serde_json::{Value, json};
use std::{fs, io, path::Path};
const MATRIX: &str = include_str!("../../../../tests/fixtures/legacy.json");
fn prepare(base: &Path) -> io::Result<()> {
    let matrix: Vec<Value> = serde_json::from_str(MATRIX)?;
    fs::create_dir(base)?;
    for scenario in matrix {
        let label = scenario["name"]
            .as_str()
            .ok_or(io::Error::other("name missing"))?;
        if !label.bytes().all(|c| c.is_ascii_lowercase() || c == b'-') {
            return Err(io::Error::other("invalid scenario"));
        }
        let dir = base.join(label);
        let data = dir.join("electron");
        let config = data.join("config");
        fs::create_dir_all(&config)?;
        fs::create_dir(dir.join("native"))?;
        fs::create_dir(dir.join("temp"))?;
        let location = json!({"version":1,"dataRoot":data});
        fs::write(
            dir.join("Highlighter.location.json"),
            serde_json::to_vec(&location)?,
        )?;
        let seed = json!({"settings":scenario["settings"],"captureHistory":[]});
        fs::write(config.join("config.json"), serde_json::to_vec(&seed)?)?;
        fs::write(dir.join("scenario.json"), serde_json::to_vec(&scenario)?)?;
    }
    Ok(())
}
fn main() -> io::Result<()> {
    platform_win::initialize().map_err(io::Error::other)?;
    let repo = std::env::current_dir()?;
    if !repo.join("tests/fixtures/legacy.json").is_file() {
        return Err(io::Error::other("run from Highlighter-Native"));
    }
    let name = format!(".tmp-legacy-{}", std::process::id());
    prepare(&repo.join(&name))?;
    println!(
        "Generated {name}. No application launched. Login settings are not isolated by this fixture."
    );
    Ok(())
}
#[test]
fn isolated_matrix() {
    let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
        .join(format!(".tmp-fixture-test-{}", std::process::id()));
    prepare(&base).unwrap();
    assert!(prepare(&base).is_err());
    assert_eq!(fs::read_dir(&base).unwrap().count(), 6);
    for row in fs::read_dir(&base).unwrap() {
        let dir = row.unwrap().path();
        let locator: Value =
            serde_json::from_slice(&fs::read(dir.join("Highlighter.location.json")).unwrap())
                .unwrap();
        assert_eq!(
            Path::new(locator["dataRoot"].as_str().unwrap()),
            dir.join("electron")
        );
        let flags: Value =
            serde_json::from_slice(&fs::read(dir.join("electron/config/config.json")).unwrap())
                .unwrap();
        assert!(flags["captureHistory"].as_array().unwrap().is_empty());
        if dir.ends_with("tray") {
            assert_eq!(flags["settings"]["ocr"]["hotStart"], false);
        }
        if dir.ends_with("preload") {
            assert_eq!(flags["settings"]["ocr"]["hotStart"], true);
        }
    }
    fs::remove_dir_all(base).unwrap();
}
