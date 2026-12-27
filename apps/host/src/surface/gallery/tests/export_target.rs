//! The same checked publication backs fit-width PDF and composed PNG.
//! Use a PDF suffix so the successful path cannot remember a PNG directory.
use super::*;
use export::file::SelectedOutput;

const RESELECT: &str = "保存目标已变化或无法核对，请重新选择文件名";

fn current_source() -> Result<(), &'static str> {
    Ok(())
}

fn no_staging_files(sample: &Sample) {
    assert!(fs::read_dir(&sample.0).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".highlighter-")
    }));
}

#[test]
fn a_new_name_cannot_replace_a_file_that_appeared_while_encoding() {
    let sample = Sample::new();
    let path = sample.0.join("新选文件.pdf");
    let chosen = SelectedOutput::capture(&path).unwrap();
    assert!(!path.exists());
    let result = chosen.publish(
        |mut out| {
            out.write_all(b"outgoing")?;
            out.flush()?;
            fs::write(&path, b"another export")
        },
        current_source,
    );
    assert_eq!(result, Err(RESELECT));
    assert_eq!(fs::read(&path).unwrap(), b"another export");
    no_staging_files(&sample);
}

#[test]
fn replacement_approval_does_not_apply_to_another_file_or_a_changed_file() {
    let sample = Sample::new();
    let path = sample.0.join("已确认.pdf");
    let moved = sample.0.join("移走.pdf");
    fs::write(&path, b"old").unwrap();
    let chosen = SelectedOutput::capture(&path).unwrap();
    let result = chosen.publish(
        |mut out| {
            out.write_all(b"export")?;
            out.flush()?;
            fs::rename(&path, &moved)?;
            fs::write(&path, b"new")
        },
        current_source,
    );
    assert_eq!(result, Err(RESELECT));
    assert_eq!(fs::read(&moved).unwrap(), b"old");
    assert_eq!(fs::read(&path).unwrap(), b"new");
    for change in [Some(b"edited"), None] {
        let chosen = SelectedOutput::capture(&path).unwrap();
        let result = chosen.publish(
            |_| match change {
                Some(data) => fs::write(&path, data),
                None => fs::remove_file(&path),
            },
            current_source,
        );
        assert_eq!(result, Err(RESELECT));
        assert_eq!(
            fs::read(&path).ok().as_deref(),
            change.map(|b| b.as_slice())
        );
    }
    no_staging_files(&sample);
}

#[test]
fn unchanged_targets_can_be_saved_and_a_second_old_approval_is_rejected() {
    let sample = Sample::new();
    let path = sample.0.join("历史.pdf");
    assert!(SelectedOutput::capture(&sample.0).is_err());
    let save = |target: SelectedOutput<'_>, bytes: &[u8]| {
        target.publish(
            |mut out| {
                out.write_all(bytes)?;
                out.flush()
            },
            current_source,
        )
    };
    save(SelectedOutput::capture(&path).unwrap(), b"first").unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"first");
    let stale = SelectedOutput::capture(&path).unwrap();
    save(SelectedOutput::capture(&path).unwrap(), b"fresh").unwrap();
    assert_eq!(save(stale, b"third"), Err(RESELECT));
    let error: Result<(), &'static str> = SelectedOutput::capture(&path).unwrap().publish(
        |_| Err(io::ErrorKind::InvalidData.into()),
        || panic!("do not attempt publication after a failed encode"),
    );
    assert!(error.is_err());
    assert_eq!(fs::read(&path).unwrap(), b"fresh");
    no_staging_files(&sample);
}

#[test]
fn a_new_revision_before_install_stops_both_new_and_replacement_saves() {
    use std::os::windows::fs::OpenOptionsExt;
    for existing in [false, true] {
        let sample = Sample::new();
        let source = sample.add(1);
        let item = live(&mut catalog::Catalog::default()).remove(0);
        let _held = item.checked_head().unwrap();
        let path = sample.0.join("复核.pdf");
        if existing {
            fs::write(&path, b"keep").unwrap();
        }
        let target = SelectedOutput::capture(&path).unwrap();
        let result = target.publish(
            |mut out| {
                out.write_all(b"already encoded")?;
                out.flush()
            },
            || {
                let temp = fs::read_dir(&sample.0)
                    .unwrap()
                    .map(Result::unwrap)
                    .find(|f| f.file_name().to_string_lossy().starts_with(".highlighter-"))
                    .unwrap();
                // Verify the callback runs after the temporary writer was closed.
                let mut reader = fs::File::options()
                    .read(true)
                    .share_mode(0)
                    .open(temp.path())
                    .unwrap();
                let mut bytes = Vec::new();
                reader.read_to_end(&mut bytes).unwrap();
                assert_eq!(bytes, b"already encoded");
                fs::write(version(&source, 2), &sample.1).unwrap();
                item.head_unchanged().then_some(()).ok_or("new revision")
            },
        );
        assert_eq!(result, Err("new revision"));
        if existing {
            assert_eq!(fs::read(&path).unwrap(), b"keep");
        } else {
            assert!(!path.exists());
        }
        no_staging_files(&sample);
    }
}
