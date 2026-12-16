//! Only size explicit, local test directories. Never follow junctions or links.
use std::{
    fs, io,
    os::windows::fs::MetadataExt,
    path::{Component, Path},
};
fn regular(path: &Path) -> io::Result<fs::Metadata> {
    let m = fs::symlink_metadata(path)?;
    if m.file_attributes() & 0x400 != 0 {
        return Err(io::Error::other("reparse point in test path"));
    }
    Ok(m)
}
pub fn validate(path: &Path) -> io::Result<()> {
    let mut parts = path.components();
    if !matches!(parts.next(),Some(Component::Normal(s)) if s.to_string_lossy().starts_with(".tmp-"))
        || !parts.all(|p| matches!(p, Component::Normal(_)))
    {
        return Err(io::Error::other(
            "expected a relative .tmp-* test directory",
        ));
    }
    for p in path.ancestors().filter(|p| !p.as_os_str().is_empty()) {
        if !regular(p)?.is_dir() {
            return Err(io::Error::other("expected test directory"));
        }
    }
    Ok(())
}
pub fn usage(path: &Path) -> io::Result<u64> {
    validate(path)?;
    let mut pending = vec![path.to_owned()];
    let mut size = 0u64;
    let mut count = 0;
    while let Some(dir) = pending.pop() {
        regular(&dir)?;
        for e in fs::read_dir(dir)? {
            count += 1;
            if count > 50_000 {
                return Err(io::Error::other("test tree too large"));
            }
            let p = e?.path();
            let m = regular(&p)?;
            if m.is_dir() {
                pending.push(p);
            } else {
                size = size
                    .checked_add(m.len())
                    .ok_or(io::Error::other("byte overflow"))?;
            }
        }
    }
    Ok(size)
}
#[test]
fn reject_unrelated_paths() {
    for bad in ["..", "target", ".tmp-x/../src", "C:/Windows"] {
        assert!(validate(Path::new(bad)).is_err());
    }
}
