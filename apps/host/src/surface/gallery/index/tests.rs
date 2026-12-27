use super::*;
use crate::surface::gallery::tests::Sample;

fn sample() -> (Sample, Item, PathBuf) {
    let sample = Sample::new();
    let path = sample.add(1);
    let item = catalog::Catalog::default()
        .list(directory(false).unwrap(), true)
        .unwrap()
        .remove(0);
    (sample, item, path)
}

const SCOPE: OcrScope = OcrScope {
    original: (1, 1),
    sampled: (1, 1),
    truncated: false,
    careful: true,
};

#[test]
fn scope_is_bound_to_both_file_identities_and_keeps_htx1_readable() {
    let (_sample, mut item, path) = sample();
    let side = path.with_extension("ocr");
    let cancel = AtomicBool::new(false);
    item.publish_text(None, Some(("甲乙😀", SCOPE)), &cancel)
        .unwrap();
    assert_eq!(item.index_status(&path), Ocr::Done(4));
    assert_eq!(item.ocr_scope, Some(SCOPE));
    assert!(item.matches_ocr("乙"));
    let bytes = fs::read(&side).unwrap();
    assert_eq!(&bytes[..4], b"HTX1");
    assert_eq!(&bytes[24..], "甲乙😀".as_bytes());
    fs::rename(&side, path.with_extension("detached")).unwrap();
    fs::write(&side, &bytes).unwrap();
    assert_eq!(item.index_status(&path), Ocr::Done(4));
    assert_eq!(
        item.ocr_scope, None,
        "foreign HTX1 files have no coverage flag"
    );
}

#[test]
fn changed_head_external_write_or_cancel_never_clobbers_succeeded_index() {
    let (_sample, mut item, path) = sample();
    let side = path.with_extension("ocr");
    let cancel = AtomicBool::new(false);
    item.publish_text(None, Some(("old", SCOPE)), &cancel)
        .unwrap();
    let before = item.baseline().unwrap();
    let old = fs::read(&side).unwrap();
    let new = Some(("new", SCOPE));
    assert!(
        item.publish_text(before, new, &AtomicBool::new(true))
            .is_err()
    );
    assert_eq!(fs::read(&side).unwrap(), old);
    fs::rename(&side, path.with_extension("previous")).unwrap();
    fs::write(&side, &old).unwrap();
    assert!(item.publish_text(before, new, &cancel).is_err());
    let before = item.baseline().unwrap();
    let newer = path.with_file_name(format!("{}-v00000002.png", item.id()));
    fs::copy(&path, newer).unwrap();
    assert!(item.publish_text(before, new, &cancel).is_err());
    assert_eq!(fs::read(&side).unwrap(), old);
}

#[test]
fn replacement_publishes_empty_or_truncated_text_only_after_confirmation() {
    let (_sample, mut item, path) = sample();
    let cancel = AtomicBool::new(false);
    item.publish_text(None, Some(("old", SCOPE)), &cancel)
        .unwrap();
    let mut draft = OcrDraft {
        item: item.clone(),
        before: item.baseline().unwrap(),
        text: "new".into(),
        scope: OcrScope {
            truncated: true,
            ..SCOPE
        },
    };
    assert!(item.matches_ocr("old"));
    assert!(!item.matches_ocr("new"));
    item.publish_text(draft.before, Some((draft.text(), draft.scope())), &cancel)
        .unwrap();
    assert!(item.matches_ocr("new"));
    assert_eq!(item.index_status(&path), Ocr::Done(3));
    assert!(item.ocr_scope.unwrap().truncated);
    draft.before = item.baseline().unwrap();
    item.publish_text(draft.before, Some(("", SCOPE)), &cancel)
        .unwrap();
    assert_eq!(item.index_status(&path), Ocr::Empty);
    assert_eq!(item.ocr_scope, Some(SCOPE));
}
