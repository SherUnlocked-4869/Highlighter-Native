use super::*;

const PROSE: &str = "The library opens its reading rooms early in the morning and stays open for visitors until the evening.";
const OTHER: &str = "At the end of summer we went for a short walk in the garden and observed the different flowers.";

#[test]
fn rejects_clear_echoes_and_extreme_shortening_of_long_english_prose() {
    assert!(suspect(PROSE, PROSE));
    assert!(suspect(PROSE, "图书馆。"));
    assert!(!suspect(
        PROSE,
        "图书馆的阅览室从清早一直向访客开放到傍晚。"
    ));
    for value in [
        "OpenAI",
        "11:20",
        "App Store",
        "A + B = C",
        "这里已有中文",
        "https://example.org/path",
    ] {
        assert!(!suspect(value, value));
    }
    assert!(!suspect(&format!("中文 {PROSE}"), PROSE));
}

#[test]
fn matching_short_or_repeated_source_labels_dont_use_repair_budget() {
    let mut input = vec![PROSE.to_owned(), OTHER.to_owned()];
    let translation = "为了方便访客安排阅读时间，图书馆的阅览室从清早一直开放到傍晚。";
    let output = vec![translation.to_owned(); 2];
    assert_eq!(
        repeated_passages(&input, &[0, 1], &output),
        HashSet::from([0, 1])
    );
    assert!(repeated_passages(&input, &[0, 1], &["确定".into(), "确定".into()]).is_empty());
    input[1] = PROSE.to_owned();
    assert!(repeated_passages(&input, &[0, 1], &output).is_empty());
}

#[test]
fn late_duplicates_and_unknown_ids_never_shift_valid_replies() {
    let mut result = vec![String::new(); 5];
    apply_indices(
        r#"[{"i":4,"t":"最后"},{"i":1,"t":"开头"},{"i":2,"t":"第二"},{"i":7,"t":"越界"},{"i":2,"t":"重复"}]"#,
        &[1, 2, 3, 4],
        &mut result,
    );
    assert_eq!(result, ["", "开头", "", "", "最后"]);
}

fn translated(ids: &[usize]) -> String {
    if let [id] = ids {
        return format!("译{id}");
    }
    Value::Array(
        ids.iter()
            .map(|i| json!({"i": i, "t": format!("译{i}")}))
            .collect(),
    )
    .to_string()
}

#[test]
fn batches_limit_both_items_and_utf16_units() {
    let mut lines = vec!["line".to_owned(); 4];
    lines.extend([
        "🌐".repeat(320),
        "🌐".repeat(319),
        "ab".to_owned(),
        "end".to_owned(),
    ]);
    let mut groups = Vec::new();
    let mut output = Vec::new();
    batches(
        &lines,
        &AtomicBool::new(false),
        Instant::now(),
        |ids| {
            groups.push(ids.to_vec());
            Ok(translated(ids))
        },
        |end, out, status| {
            assert!(status.is_none());
            output = out[..end].to_vec();
        },
    )
    .unwrap();
    assert_eq!(groups, [vec![0, 1, 2, 3], vec![4], vec![5, 6], vec![7]]);
    assert_eq!(
        output,
        ["译0", "译1", "译2", "译3", "译4", "译5", "译6", "译7"]
    );
}

#[test]
fn smaller_requests_keep_settled_prefix_and_subsequent_successes() {
    let mut groups = Vec::new();
    let mut prefixes = Vec::new();
    let mut output = Vec::new();
    let result = batches(
        &vec!["line".into(); 5],
        &AtomicBool::new(false),
        Instant::now(),
        |ids| {
            groups.push(ids.to_vec());
            match ids {
                [0, 1, 2, 3] => Err(http::RESPONSE_TIMEOUT.into()),
                [0, 1] | [1] => Err(http::GATEWAY_TIMEOUT.into()),
                [2, 3] => decode(
                    br#"{"choices":[{"finish_reason":"length","message":{"content":"partial"}}]}"#,
                ),
                [2] => Ok("见文献 [1]".into()),
                _ => Ok(translated(ids)),
            }
        },
        |end, out, status| {
            assert_eq!(out[..output.len()], output);
            prefixes.push((end, status));
            output = out[..end].to_vec();
        },
    );
    assert_eq!(result.unwrap_err(), http::GATEWAY_TIMEOUT);
    assert_eq!(
        groups,
        [
            vec![0, 1, 2, 3],
            vec![0, 1],
            vec![0],
            vec![1],
            vec![2, 3],
            vec![2],
            vec![3],
            vec![4]
        ]
    );
    assert_eq!(
        prefixes,
        [
            (0, Some(RETRYING)),
            (0, Some(RETRYING)),
            (1, None),
            (2, None),
            (3, None),
            (4, None),
            (5, None)
        ]
    );
    assert_eq!(output, ["译0", "", "见文献 [1]", "译3", "译4"]);
}

#[test]
fn full_recovery_after_truncation_returns_success_and_no_partial_reply() {
    let mut output = Vec::new();
    batches(
        &["one".into(), "two".into()],
        &AtomicBool::new(false),
        Instant::now(),
        |ids| if ids.len() == 2 {
            decode(br#"{"incomplete_details":{"reason":"max_output_tokens"},"output_text":"partial"}"#)
        } else {
            Ok(translated(ids))
        },
        |end, out, _| output = out[..end].to_vec(),
    ).unwrap();
    assert_eq!(output, ["译0", "译1"]);
}

#[test]
fn no_fan_out_on_auth_or_quota_even_during_repairs() {
    for error in [
        "模型服务拒绝访问，请检查 API 密钥和模型权限",
        "模型服务额度不足或请求频繁，请稍后重试",
    ] {
        for repair in [false, true] {
            let mut calls = 0;
            let mut output = Vec::new();
            let result = batches(
                &vec!["line".to_owned(); 8],
                &AtomicBool::new(false),
                Instant::now(),
                |_| {
                    calls += 1;
                    if calls == 1 && repair {
                        Ok(translated(&[0, 3]))
                    } else {
                        Err(error.into())
                    }
                },
                |end, out, _| output = out[..end].to_vec(),
            );
            assert_eq!(result.unwrap_err(), error);
            assert_eq!(calls, if repair { 2 } else { 1 });
            if repair {
                assert_eq!(output, ["译0", "", "", "译3"]);
            }
        }
    }
}

#[test]
fn retries_are_bounded_on_single_item_outages_and_bad_replies() {
    for (count, error, expected) in [
        (1, http::GATEWAY_TIMEOUT, 1),
        (100, http::GATEWAY_TIMEOUT, 8),
        (100, UNREADABLE, 25 + EXTRA_REQUESTS),
    ] {
        let mut calls = 0;
        let result = batches(
            &vec!["line".to_owned(); count],
            &AtomicBool::new(false),
            Instant::now(),
            |_| {
                calls += 1;
                if error == UNREADABLE {
                    Ok("[]".into())
                } else {
                    Err(error.into())
                }
            },
            |_, _, _| {},
        );
        assert_eq!(result.unwrap_err(), error);
        assert_eq!(calls, expected);
    }
}

#[test]
fn cancellation_while_splitting_and_expired_deadline_stop_requests() {
    let cancel = AtomicBool::new(false);
    let mut calls = 0;
    let lines = ["first".into(), "second".into()];
    let result = batches(
        &lines,
        &cancel,
        Instant::now(),
        |_| {
            calls += 1;
            Err(http::CONNECTION_TIMEOUT.into())
        },
        |_, _, status| {
            assert_eq!(status, Some(RETRYING));
            cancel.store(true, Ordering::Release);
        },
    );
    assert_eq!(result.unwrap_err(), "已取消翻译");
    assert_eq!(calls, 1);
    let result = batches(
        &lines,
        &AtomicBool::new(false),
        Instant::now() - TIME_LIMIT,
        |_| panic!("deadline already expired"),
        |_, _, _| panic!("no further request"),
    );
    assert_eq!(result.unwrap_err(), TIMEOUT);
}

#[test]
fn reviewed_destination_is_bound_to_the_request_snapshot() {
    let mut s = ModelSettings {
        providers: vec![Provider {
            enabled: true,
            id: "test".into(),
            base_url: "https://test.invalid/v1".into(),
            models: vec![Model {
                id: "model".into(),
                ..Default::default()
            }],
            ..Default::default()
        }],
        assignments: vec![Assignment {
            feature: "ocr-translate".into(),
            provider_id: "test".into(),
            model: "model".into(),
        }],
    };
    let (provider, model) = route(&s, None).unwrap();
    let reviewed = vision::Destination::new(provider, model);
    assert!(route(&s, Some(&reviewed)).is_ok());
    s.providers[0].connection.request_path = "/changed".into();
    assert_eq!(route(&s, Some(&reviewed)).err(), Some(DESTINATION_CHANGED));
    s.providers[0].connection.request_path.clear();
    s.providers[0].base_url = "https://other.invalid/v1".into();
    assert_eq!(route(&s, Some(&reviewed)).err(), Some(DESTINATION_CHANGED));
    s.providers[0].enabled = false;
    assert_eq!(route(&s, Some(&reviewed)).err(), Some(NO_MODEL));
}
