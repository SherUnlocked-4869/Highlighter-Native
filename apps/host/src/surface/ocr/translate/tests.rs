use super::*;

fn sample() -> paragraphs::Translation {
    let source = (0..4)
        .map(|i| {
            (
                Area {
                    x: 0,
                    y: 60 * i,
                    w: 100,
                    h: 20,
                },
                format!("Sample {i}").encode_utf16().collect(),
            )
        })
        .collect();
    let (_, mut t) = paragraphs::Plan::new(source, 0);
    t.apply(vec![(0, "已译文本".into())]);
    assert!(t.revise(1, "手动修订", true));
    t
}

#[test]
fn bulk_retry_excludes_manual_completed_and_inflight_paragraphs() {
    let mut t = sample();
    t.paragraphs[3].busy = true;
    assert_eq!(candidates(&t, None), [2]);
    assert!(candidates(&t, Some(3)).is_empty());
    t.paragraphs[2].busy = true;
    finish_retry(
        &mut t,
        &Retry::Missing(vec![2]),
        Ok(vec![(2, "补译".into())]),
    );
    assert!(!t.paragraphs[2].busy);
    assert!(t.paragraphs[3].busy);
    assert_eq!(t.failed, 1);
    assert!(t.text.starts_with("已译文本\r\n\r\n手动修订\r\n\r\n补译"));
    assert!(finish_retry(&mut t, &Retry::Missing(vec![3]), Err(FAILED)).is_some());
    assert!(!t.paragraphs[3].busy);
    assert_eq!(candidates(&t, None), [3]);
}

#[test]
fn explicit_retry_preserves_previous_translation_and_manual_restore_point() {
    let mut t = sample();
    assert_eq!(candidates(&t, Some(0)), [0]);
    assert_eq!(candidates(&t, Some(1)), [1]);
    let before = t.text.clone();
    t.paragraphs[0].busy = true;
    assert!(finish_retry(&mut t, &Retry::One(0), Err(FAILED)).is_some());
    assert_eq!(t.text, before);
    t.paragraphs[1].busy = true;
    assert!(finish_retry(&mut t, &Retry::One(1), Ok(vec![(1, "重译".into())])).is_none());
    assert_eq!(t.paragraphs[1].manual.as_deref(), Some("手动修订"));
    assert!(!t.paragraphs[1].edited);
    assert!(t.text.contains("重译"));
}
