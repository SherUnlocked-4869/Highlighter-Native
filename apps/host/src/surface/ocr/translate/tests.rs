use super::*;

fn recipient() -> crate::ai::vision::Destination {
    serde_json::from_value(serde_json::json!({
        "name": "synthetic", "model": "test", "provider": "fixture",
        "address": "https://example.invalid", "protocol": "openai", "request_path": ""
    }))
    .unwrap()
}

#[test]
fn reviewed_scope_filters_before_messages_neighbours_repair_and_missing_retries() {
    use crate::comparison::proofread::{Passage, Selection};
    let mut lines = (0..7)
        .map(|i| {
            (
                Area {
                    x: 0,
                    y: 64 * i,
                    w: 260,
                    h: 20,
                },
                format!("NEVER_SEND_{i}").encode_utf16().collect::<Vec<_>>(),
            )
        })
        .collect::<Vec<_>>();
    let mut t = paragraphs::Translation::grouped(&lines, 0);
    let original = t.original.clone();
    let selection = Selection {
        revision: 1,
        items: (1..=5)
            .map(|id| Passage {
                id,
                text: format!("Reviewed passage {id}"),
            })
            .collect(),
    };
    assert!(t.limit_to(selection, recipient()));
    assert_eq!(t.original, original);
    assert_eq!(t.eligible(), 5);
    let indices = candidates(&t, None);
    assert_eq!(indices, [1, 2, 3, 4, 5]);
    let (segments, spans) = retry_input(&t, &[0, 1, 2, 3, 4, 5, 6]);
    assert_eq!(spans.len(), 5);
    let requests = crate::ai::sample_ocr_requests(&segments);
    assert!(
        requests.len() >= 8,
        "multi-item truncation must split into subrequests"
    );
    assert!(requests.iter().any(|v| v.contains("Adjacent source text")));
    assert!(
        requests
            .iter()
            .all(|v| !v.contains("NEVER_SEND") && v.contains("Reviewed passage"))
    );
    t.set_skipped(&[0, 6], false);
    assert!(candidates(&t, Some(0)).is_empty());
    t.apply(vec![(1, "文本".into())]);
    let (remaining, _) = retry_input(&t, &candidates(&t, None));
    assert_eq!(remaining.len(), 4);
    assert!(
        crate::ai::sample_ocr_requests(&remaining)
            .iter()
            .all(|v| !v.contains("NEVER_SEND") && !v.contains("Reviewed passage 1"))
    );
    lines.push((
        Area {
            x: 0,
            y: -90,
            w: 260,
            h: 20,
        },
        "NEVER_SEND_NEW".encode_utf16().collect(),
    ));
    paragraphs::supplement(&lines, 1, 7, Some(&mut t)).unwrap();
    let (after, _) = retry_input(&t, &candidates(&t, None));
    assert_eq!(after, remaining);
    let explicit = t.paragraphs.iter().position(|p| p.lines[0] == 2).unwrap();
    assert_eq!(retry_input(&t, &[explicit]).0, ["Reviewed passage 2"]);
}

#[test]
fn reselecting_preserves_unchecked_work_without_transferring_it_to_the_new_recipient() {
    use crate::comparison::proofread::{Passage, Selection};
    let choose = |id, text: &str| Selection {
        revision: 42,
        items: vec![Passage {
            id,
            text: text.to_owned(),
        }],
    };
    let mut t = sample();
    assert!(t.limit_to(choose(2, "NEVER_RESEND"), recipient()));
    apply_progress(&mut t, None, 1, vec![(2, "旧译文".into())]);
    assert!(t.revise(2, "手工校正", true));
    let mut next = recipient();
    next.address = "https://second.invalid".into();
    assert!(t.limit_to(choose(3, "Only new"), next.clone()));
    assert!(t.destination() == Some(&next));
    assert!(t.text.contains("手工校正"));
    assert_eq!(t.correction(2), Some("NEVER_RESEND"));
    assert_eq!(t.permitted_text(2), None);
    assert_eq!(confirmed(&t), [3]);
    assert!(candidates(&t, Some(2)).is_empty());
    assert_eq!(candidates(&t, None), [3]);
    let (inputs, _) = retry_input(&t, &[0, 1, 2, 3]);
    for message in crate::ai::sample_ocr_requests(&inputs) {
        assert!(message.contains("Only new"));
        assert!(!message.contains("NEVER_RESEND") && !message.contains("手工校正"));
    }
    apply_progress(
        &mut t,
        None,
        1,
        vec![(2, "wrong".into()), (3, "新段".into())],
    );
    assert!(t.text.contains("手工校正") && t.text.contains("新段"));
    assert!(!t.text.contains("wrong"));
    assert!(t.limit_to(choose(2, "Checked again"), next));
    assert_eq!(confirmed(&t), [2]);
    // Failure is non-destructive. Only a successful answer replaces the
    // selected translation, with the previous manual edit still restorable.
    apply_progress(&mut t, None, 1, vec![]);
    assert!(t.text.contains("手工校正"));
    apply_progress(&mut t, None, 1, vec![(2, "本次结果".into())]);
    assert!(t.text.contains("本次结果") && t.text.contains("新段"));
    assert!(!t.paragraphs[2].edited);
    assert_eq!(t.paragraphs[2].manual.as_deref(), Some("手工校正"));
}

#[test]
fn cancellation_does_not_promote_a_scoped_retry_to_the_entire_ocr() {
    use crate::comparison::proofread::{Passage, Selection};
    let mut t = sample();
    assert!(t.limit_to(
        Selection {
            revision: 4,
            items: vec![Passage {
                id: 2,
                text: "Keep this edit".into()
            }],
        },
        recipient()
    ));
    t.paragraphs[2].busy = true;
    let mut view = View {
        translating: true,
        show_translation: true,
        translated: Some(t),
        progress: Some((0, 1)),
        ..Default::default()
    };
    clear_pending(&mut view);
    assert!(!view.translating && !view.show_translation && view.progress.is_none());
    view.result = Some(ResultText {
        text: "source".into(),
        lines: vec![],
    });
    assert!(!view.can_proofread() && view.can_reselect());
    assert!(
        view.controls(Area {
            x: 0,
            y: 0,
            w: 990,
            h: 300
        })
        .any(|(a, label, _)| { a == Action::Proofread && label == "重新选段" })
    );
    let t = view.translated.as_ref().unwrap();
    assert!(t.destination() == Some(&recipient()));
    assert_eq!(retry_input(t, &candidates(t, None)).0, ["Keep this edit"]);
    view.translating = true;
    view.translated = Some(sample());
    clear_pending(&mut view);
    assert!(view.translated.is_none());
}

#[test]
fn one_edited_middle_paragraph_never_mutates_the_ocr_or_uses_adjacent_text() {
    use crate::comparison::proofread::{Passage, Selection};
    let mut t = sample();
    let make = |id, text: &str| Selection {
        revision: 3,
        items: vec![Passage {
            id,
            text: text.into(),
        }],
    };
    assert!(!t.limit_to(make(414, "stale"), recipient()));
    assert!(!t.limit_to(make(2, " "), recipient()));
    assert!(t.limit_to(make(2, "Only selected"), recipient()));
    assert_eq!(t.paragraphs[2].source, "Sample 2");
    assert!(t.original.contains("Sample 0"));
    let (segments, steps) = retry_input(&t, &candidates(&t, None));
    assert_eq!(steps, [(2, 0..1)]);
    assert_eq!(segments, ["Only selected"]);
    for request in crate::ai::sample_ocr_requests(&segments) {
        assert!(request.contains("Only selected"));
        assert!(!request.contains("Sample"));
        assert!(!request.contains("Adjacent source text"));
    }
}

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
fn audit_uses_sent_correction_and_preserves_only_compatible_manual_edits() {
    use crate::comparison::proofread::{Passage, Selection};
    let mut t = paragraphs::Translation::grouped(
        &[(
            Area {
                x: 0,
                y: 0,
                w: 200,
                h: 20,
            },
            "150 {name}".encode_utf16().collect(),
        )],
        0,
    );
    let choose = |text: &str| Selection {
        revision: 7,
        items: vec![Passage {
            id: 0,
            text: text.to_owned(),
        }],
    };
    let send = |t: &mut paragraphs::Translation| {
        let (inputs, ranges) = retry_input(t, &confirmed(t));
        remember_inputs(t, &ranges);
        inputs
    };
    assert!(t.limit_to(choose("15 {name}"), recipient()));
    assert_eq!(send(&mut t), ["15 {name}"]);
    apply_progress(&mut t, None, 1, vec![(0, "{name} 15".into())]);
    let matched = t.paragraphs[0].audit.as_ref().unwrap();
    assert!(matched.corrected && !matched.differs());
    let too_long = "9".repeat(33);
    assert!(t.revise(0, &too_long, true));
    assert!(t.paragraphs[0].audit.is_none());
    assert!(t.revise(0, "150 {name}", true));
    let issue = t.paragraphs[0].audit.clone().unwrap();
    assert!(issue.corrected);
    assert_eq!(issue.missing, [("15".into(), 1)]);
    assert_eq!(issue.extra, [("150".into(), 1)]);
    send(&mut t);
    t.paragraphs[0].busy = true;
    assert!(finish_retry(&mut t, &Retry::One(0), Ok(vec![(0, "15 {name}".into())])).is_none());
    assert!(!t.paragraphs[0].audit.as_ref().unwrap().differs());
    assert!(t.restore_edit(0));
    assert_eq!(t.paragraphs[0].audit.as_ref(), Some(&issue));
    // A saved manual version can be uncheckable while its input remains
    // valid. Restoring it must allow a subsequent short edit to be checked.
    assert!(t.revise(0, &too_long, true));
    send(&mut t);
    apply_progress(&mut t, None, 1, vec![(0, "15 {name}".into())]);
    assert!(t.restore_edit(0));
    assert_eq!(t.text, too_long);
    assert!(t.paragraphs[0].audit.is_none());
    assert!(t.revise(0, "150 {name}", true));
    assert_eq!(t.paragraphs[0].audit.as_ref(), Some(&issue));
    assert!(t.limit_to(choose("16 {name}"), recipient()));
    assert_eq!(send(&mut t), ["16 {name}"]);
    t.paragraphs[0].busy = true;
    assert!(finish_retry(&mut t, &Retry::One(0), Err(FAILED)).is_some());
    assert_eq!(t.text, "150 {name}");
    assert!(t.paragraphs[0].audit.is_none());
    send(&mut t);
    apply_progress(&mut t, None, 1, vec![(0, "16 {name}".into())]);
    assert!(!t.paragraphs[0].audit.as_ref().unwrap().differs());
    assert!(t.restore_edit(0));
    assert!(t.paragraphs[0].audit.is_none());
    // The old manual version cannot inherit the newly submitted 16.
    assert!(t.revise(0, "16 {name}", true));
    assert!(t.paragraphs[0].audit.is_none());
}

#[test]
fn audit_can_resume_after_an_oversized_model_answer_or_manual_edit() {
    let mut t = paragraphs::Translation::grouped(
        &[(
            Area {
                x: 0,
                y: 0,
                w: 80,
                h: 20,
            },
            "15".encode_utf16().collect(),
        )],
        0,
    );
    let (_, ranges) = retry_input(&t, &[0]);
    remember_inputs(&mut t, &ranges);
    apply_progress(&mut t, None, 1, vec![(0, "3".repeat(33))]);
    assert!(t.paragraphs[0].audit.is_none());
    assert!(t.revise(0, "15", true));
    assert!(!t.paragraphs[0].audit.as_ref().unwrap().differs());
    assert!(t.revise(0, &"9".repeat(33), true));
    assert!(t.paragraphs[0].audit.is_none());
    assert!(t.revise(0, "150", true));
    let issue = t.paragraphs[0].audit.as_ref().unwrap();
    assert!(!issue.corrected);
    assert_eq!(issue.missing, [("15".into(), 1)]);
    assert_eq!(issue.extra, [("150".into(), 1)]);
}

#[test]
fn audit_never_uses_skipped_or_unsubmitted_text() {
    let mut t = sample();
    remember_inputs(&mut t, &[(2, 0..1), (3, 1..1)]);
    t.set_skipped(&[2], true);
    apply_progress(&mut t, None, 2, vec![(2, "迟到".into()), (3, "3".into())]);
    assert!(t.paragraphs[2].translated.is_empty());
    assert!(t.paragraphs[2].audit.is_none() && t.paragraphs[3].audit.is_none());
    t.set_skipped(&[2], false);
    let (_, ranges) = retry_input(&t, &[2]);
    remember_inputs(&mut t, &ranges);
    apply_progress(&mut t, None, 1, vec![(2, "3".into())]);
    let audit = t.paragraphs[2].audit.as_ref().unwrap();
    assert!(!audit.corrected && audit.differs());
    remember_inputs(&mut t, &[(3, 0..1)]);
    t.discard_pending_audits();
    assert!(t.revise(3, "3", false));
    assert!(t.paragraphs[3].audit.is_none());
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
