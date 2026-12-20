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

#[test]
fn first_five_excluded_from_sixteen_before_retry_and_later_timeout() {
    let source = (0..16)
        .map(|i| {
            (
                Area {
                    x: 0,
                    y: i * 60,
                    w: 260,
                    h: 20,
                },
                format!("Line {i}").encode_utf16().collect(),
            )
        })
        .collect();
    let (_, mut t) = paragraphs::Plan::new(source, 0);
    t.apply(vec![(0, "标题".into()), (5, "正文".into())]);
    assert!(t.revise(1, "保留手改".into(), true));
    assert_eq!(t.failed, 13);
    t.set_skipped(&[0, 1, 2, 3, 4], true);
    assert_eq!(t.failed, 10);
    for i in 0..5 {
        assert!(candidates(&t, Some(i)).is_empty());
    }
    let indices = candidates(&t, None);
    assert_eq!(indices, (6..16).collect::<Vec<_>>());
    let (segments, ranges) = retry_input(&t, &indices);
    assert_eq!(
        segments,
        (6..16).map(|i| format!("Line {i}")).collect::<Vec<_>>()
    );
    for &i in &indices {
        t.paragraphs[i].busy = true;
    }
    let retry = Retry::Missing(indices);
    let mut next = 0;
    let partial = vec!["甲".into(), "乙".into(), "丙".into(), "丁".into()];
    let changes = settled(&ranges, &mut next, 4, &partial);
    apply_progress(&mut t, Some(&retry), next, changes);
    assert_eq!(t.failed, 6);
    assert!(t.text.contains("正文\r\n\r\n甲\r\n\r\n乙"));
    assert_eq!(t.paragraphs.iter().filter(|p| p.busy).count(), 6);
    let timeout = describe("模型服务返回 HTTP 504，请检查协议、模型和请求参数");
    assert!(timeout.contains("网关超时"));
    assert_eq!(finish_retry(&mut t, &retry, Err(timeout)), Some(timeout));
    assert_eq!(candidates(&t, None), (10..16).collect::<Vec<_>>());
    assert!(t.paragraphs.iter().all(|p| !p.busy));
    t.set_skipped(&[0, 1, 2, 3, 4], false);
    assert_eq!(t.failed, 9);
    assert!(t.text.starts_with("标题\r\n\r\n保留手改"));
}

#[test]
fn fragment_prefixes_only_publish_whole_paragraphs_once() {
    let spans = [(7, 0..2), (13, 2..3), (16, 3..5)];
    let parts = ["前", "后", "正文", "", "后半"].map(str::to_owned);
    let mut next = 0;
    assert!(settled(&spans, &mut next, 1, &parts).is_empty());
    assert_eq!(
        settled(&spans, &mut next, 2, &parts),
        [(7, "前后".to_owned())]
    );
    assert!(settled(&spans, &mut next, 2, &parts).is_empty());
    assert_eq!(
        settled(&spans, &mut next, 5, &parts),
        [(13, "正文".to_owned())]
    );
    assert_eq!(next, 3);
}

#[test]
fn error_messages_are_actionable_without_raw_response_data() {
    for msg in [
        "翻译超时，已保留原文",
        "模型服务拒绝访问，请检查 API 密钥和模型权限",
        "模型服务额度不足或请求频繁，请稍后重试",
        "译文被截断，已保留原文",
        "译文无法与识别文字对应，已保留原文",
    ] {
        assert_eq!(describe(msg), msg);
    }
    assert_eq!(describe("请在功能模型配置 OCR"), UNCONFIGURED);
    assert_eq!(describe("<html>unexpected response</html>"), FAILED);
}
