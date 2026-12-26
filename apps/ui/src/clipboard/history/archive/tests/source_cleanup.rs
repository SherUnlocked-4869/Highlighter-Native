use super::*;
use crate::clipboard::filters::Scope;

fn remove(h: &mut History, scope: &Scope) -> bool {
    let plan = h.removal_plan(scope, "", Category::Text, false, |_| false);
    assert!(plan.readable(&AtomicBool::new(false)));
    h.remove_reviewed(&plan, scope, "", Category::Text, false, |_| false)
}

#[test]
fn corrupt_companion_alone_never_authorizes_unknown_or_named_source_cleanup() {
    let sample = Sample::new("source-corrupt");
    let Loaded(mut h, mut writer, _) = sample.open(10);
    let known = add(&mut h, text(1));
    let unknown = add(&mut h, text(2));
    h.recorded(unknown, None, true);
    save(&mut writer, &h);
    drop((h, writer));

    let path = sample.0.join("sources.bin");
    fs::write(&path, b"damaged").unwrap();
    let Loaded(mut h, mut writer, _) = sample.open(10);
    let unknown_source = Scope::for_source("");
    let named = Scope::for_source("sample.exe");
    assert_eq!((h.len(), h.anomalies()), (2, 0));
    assert_eq!(
        h.removal_plan(&unknown_source, "", Category::Text, false, |_| false)
            .counts(),
        (2, 2, 0)
    );
    assert!(h.source_cleanup_blocked(&unknown_source));
    assert!(!remove(&mut h, &unknown_source));
    assert!(!h.source_cleanup_blocked(&Scope::default()));
    // A fresh known source does not repair the other rows. Normal saves
    // must not replace the damaged file with a misleading partial mapping.
    add(&mut h, text(3));
    save(&mut writer, &h);
    assert!(h.source_cleanup_blocked(&named));
    assert!(!remove(&mut h, &named));
    assert_eq!(fs::read(&path).unwrap(), b"damaged");
    assert!(sample.data(known).is_file() && sample.data(unknown).is_file());
    drop((h, writer));
    let Loaded(mut h, mut writer, _) = sample.open(10);
    assert!(h.source_cleanup_blocked(&unknown_source));
    assert_eq!(h.len(), 3);
    // Other criteria remain usable. Saving an empty result must not
    // silently erase the corrupted companion, either.
    assert!(remove(&mut h, &Scope::default()));
    save(&mut writer, &h);
    assert_eq!(fs::read(path).unwrap(), b"damaged");
}

#[test]
fn absent_legacy_table_and_an_omitted_row_keep_unknown_source_usable() {
    let sample = Sample::new("source-legacy");
    let Loaded(mut h, mut writer, _) = sample.open(10);
    let unknown = add(&mut h, text(1));
    h.recorded(unknown, None, true);
    save(&mut writer, &h);
    drop((h, writer));
    assert!(!sample.0.join("sources.bin").exists());
    let Loaded(mut h, mut writer, _) = sample.open(10);
    let scope = Scope::for_source("");
    assert!(!h.source_cleanup_blocked(&scope));
    let known = add(&mut h, text(2));
    save(&mut writer, &h);
    drop((h, writer));

    let Loaded(mut h, mut writer, _) = sample.open(10);
    assert!(writer.verification().check(&sample.0).is_some());
    assert!(!h.source_cleanup_blocked(&scope));
    assert!(remove(&mut h, &scope));
    save(&mut writer, &h);
    assert!(!sample.data(unknown).exists());
    assert_eq!(h.get(known).unwrap().source.as_deref(), Some("sample.exe"));
}

#[test]
fn verification_detects_same_size_replacement_after_review() {
    let sample = Sample::new("source-replaced");
    let Loaded(mut h, mut writer, _) = sample.open(10);
    let id = add(&mut h, text(1));
    save(&mut writer, &h);
    let scope = Scope::for_source("sample.exe");
    let plan = h.removal_plan(&scope, "", Category::Text, false, |_| false);
    let path = sample.0.join("sources.bin");
    let mut replaced = fs::read(&path).unwrap();
    replaced[0] ^= 1;
    fs::write(&path, &replaced).unwrap();
    assert!(writer.verification().check(&sample.0).is_some());
    assert!(h.source_cleanup_blocked(&scope));
    assert!(!h.remove_reviewed(&plan, &scope, "", Category::Text, false, |_| false));
    // Switching to "all sources" matches the same IDs here but cannot
    // repurpose the old confirmation to bypass an unreliable source.
    assert!(
        !h.remove_reviewed(&plan, &Scope::default(), "", Category::Text, false, |_| {
            false
        })
    );
    assert!(sample.data(id).is_file());
    h.pin(id);
    save(&mut writer, &h);
    assert_eq!(fs::read(path).unwrap(), replaced);
}

#[test]
fn failed_source_write_preserves_the_previous_table_and_can_retry() {
    let sample = Sample::new("source-retry");
    let Loaded(mut h, mut writer, _) = sample.open(10);
    let id = add(&mut h, text(1));
    save(&mut writer, &h);
    let path = sample.0.join("sources.bin");
    let before = fs::read(&path).unwrap();
    let stage = path.with_extension(format!("{}.pending", std::process::id()));
    fs::write(&stage, b"busy").unwrap();
    h.pin(id);
    assert_eq!(writer.flush(&h).recv_blocking(), Ok(false));
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(h.disk.load(Ordering::Relaxed), usize::MAX);
    fs::remove_file(stage).unwrap();
    save(&mut writer, &h);
    drop((h, writer));
    let Loaded(h, _writer, _) = sample.open(10);
    assert!(!h.source_cleanup_blocked(&Scope::for_source("sample.exe")));
    assert_eq!(h.get(id).unwrap().source.as_deref(), Some("sample.exe"));
}
