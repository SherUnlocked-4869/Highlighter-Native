use super::*;

fn example() -> Value {
    serde_json::from_str(include_str!("../../examples/review.json")).unwrap()
}

#[test]
fn offline_example_and_warmup_exclusion() {
    run(&["examples/review.json".into()]).unwrap();
    let mut v = example();
    v["latency_us"]["page"] = json!((1..=33).rev().map(|n| n * 1000).collect::<Vec<_>>());
    let result = summarize(&v).unwrap();
    let page = &result["latency_us"]["page"];
    assert_eq!(page["n"], 30);
    assert_eq!(page["p50"], 15_000);
    assert_eq!(page["p95"], 29_000);
    assert_eq!(page["max"], 30_000);
    assert_eq!(page["status"], "within_limit");
    assert!(
        result["unmeasured"]
            .as_array()
            .unwrap()
            .contains(&json!("tray"))
    );
}

#[test]
fn failures_timeouts_and_missing_successes_are_not_passes() {
    let mut v = example();
    v["latency_us"]["page"] = json!(["fail", 1, 2, "timeout", "fail"]);
    let report = summarize(&v).unwrap();
    let page = &report["latency_us"]["page"];
    assert_eq!(page["warmup_errors"], 1);
    assert_eq!(page["n"], 2);
    assert_eq!(page["timeout"], 1);
    assert_eq!(page["failed"], 1);
    assert!(page["p95"].is_null() && page["max"].is_null());
    assert_eq!(page["status"], "failures");
    assert_eq!(compare(&report, &report)["delta_us"], json!({}));
}

#[test]
fn interactive_p95_and_stop_deadlines_use_different_rules() {
    let mut samples = vec![100_000; 33];
    samples[31] = 100_001;
    assert_eq!(
        latency("tray", 100_000, &json!(samples), 3).unwrap()["status"],
        "within_limit"
    );
    assert_eq!(
        latency("stop_ui", 100_000, &json!(samples), 3).unwrap()["status"],
        "over_limit"
    );
    assert_eq!(
        latency("page", 80_000, &json!(vec![1; 32]), 3).unwrap()["status"],
        "insufficient"
    );
    assert_eq!(
        latency("stop_worker", 2_000_000, &json!(vec![2_000_000; 23]), 3).unwrap()["status"],
        "within_limit"
    );
}

#[test]
fn compare_only_equivalent_complete_workloads() {
    let mut v = example();
    v["latency_us"]["page"] = json!(vec![80_000; 33]);
    let before = summarize(&v).unwrap();
    v["latency_us"]["page"] = json!(vec![80_001; 33]);
    v["build"] = json!({"number":"20261219.1800.00002","revision":2,"sourceCommit":"330b67a","sourceState":"clean"});
    let after = summarize(&v).unwrap();
    let result = compare(&after, &before);
    assert_eq!(result["delta_us"]["page"]["p95"], 1);
    assert_eq!(result["delta_us"]["page"]["crossed_limit"], true);
    assert_eq!(compare(&before, &after)["delta_us"]["page"]["max"], -1);
    for key in CONDITIONS {
        let mut other = after.clone();
        other["conditions"][*key] = json!("other");
        assert_eq!(compare(&other, &before)["delta_us"], json!({}));
        other["conditions"][*key] = json!("unknown");
        assert_eq!(
            compare(&other, &other)["different_or_unknown"],
            json!([key])
        );
    }
    v["latency_us"]["page"] = json!(vec![1; 34]);
    let unmatched = compare(&summarize(&v).unwrap(), &before);
    assert_eq!(unmatched["unpaired"], json!(["page"]));
}

#[test]
fn accepts_only_matching_revision_and_does_not_echo_diagnostics() {
    let mut v = example();
    v["build"] = json!({"number":"20261219.1800.00001","revision":1,"sourceCommit":"330b67a","sourceState":"dirty"});
    v["displays"] = json!([{"widthPx":1920}]);
    let summary = summarize(&v).unwrap();
    assert_eq!(summary["build"], v["build"]);
    assert_eq!(summary["version"], v["version"]);
    assert!(summary.get("displays").is_none());
    for bad in [json!(null), json!(0), json!(2), json!(65536)] {
        v["build"]["revision"] = bad;
        assert!(summarize(&v).is_err());
    }
}

#[test]
fn investigate_consecutive_lows_not_peaks_or_gaps() {
    let rising = resources(&example()["resources"]).unwrap();
    assert_eq!(rising["rising_60s"], json!(["handles"]));
    assert_eq!(rising["status"], "investigate");
    let mut v = example();
    v["resources"][1]["handles"][3] = Value::Null;
    let gap = resources(&v["resources"]).unwrap();
    assert_eq!(gap["rising_60s"], json!([]));
    assert_eq!(gap["status"], "incomplete");
    assert_eq!(resources(&json!([])).unwrap()["status"], "incomplete");
}

#[test]
fn unfinished_work_is_actionable_even_with_one_partial_round() {
    let v = json!([{"unfinished":1,"owner":"preview"}]);
    let r = resources(&v).unwrap();
    assert_eq!(r["status"], "investigate");
    assert_eq!(r["owners"][0]["owner"], "preview");
    assert_eq!(r["missing"].as_array().unwrap().len(), COUNTERS.len());
}

#[test]
fn idle_requires_sixty_valid_seconds_and_strictly_under_threshold() {
    assert_eq!(idle(&json!(vec![0; 59])).unwrap()["status"], "insufficient");
    assert_eq!(
        idle(&json!(vec![2000; 60])).unwrap()["status"],
        "over_limit"
    );
    let mut v = json!(vec![1999; 60]);
    assert_eq!(idle(&v).unwrap()["status"], "within_limit");
    v[10] = Value::Null;
    assert!(idle(&v).unwrap()["mean_ppm"].is_null());
}

#[test]
fn input_bounds_invalid_units_unknown_fields_and_redaction() {
    assert!(resources(&json!(vec![json!({}); 257])).is_err());
    assert!(resources(&json!([{"cpu_ppm": [0,1_000_001,0,0]}])).is_err());
    assert!(load(io::repeat(b' ')).is_err());
    assert!(load(&b"{}"[..]).is_err());
    for bad in [json!(-1), json!(1.1), json!(u64::MAX), json!("NaN")] {
        assert!(latency("a", 0, &json!([bad]), 0).is_err());
    }
    assert!(resources(&json!([{"handles":[1,2,3]}])).is_err());
    assert!(resources(&json!([{"handels":[1,2,3,4]}])).is_err());
    let mut v = example();
    v["build"]["user"] = json!("not-for-output");
    assert!(
        !summarize(&v)
            .unwrap()
            .to_string()
            .contains("not-for-output")
    );
    v["conditions"]["hardware"] = json!("C:/not-for-output");
    assert!(summarize(&v).is_err());
}

#[test]
fn backend_receipt_does_not_count_as_visible_feedback_or_change_older_reports() {
    let mut v = example();
    let original = summarize(&v).unwrap();
    let lacks = |report: &Value, name: &str| {
        report["unmeasured"]
            .as_array()
            .unwrap()
            .contains(&json!(name))
    };
    assert!(!lacks(&original, "save_feedback"));
    v["latency_us"]["save_receive"] = json!(vec![150; 33]);
    let backend = summarize(&v).unwrap();
    assert_eq!(backend["latency_us"]["save_receive"]["status"], "measured");
    assert!(lacks(&backend, "save_feedback"));
    assert!(lacks(&backend, "clipboard_search") && lacks(&backend, "clipboard"));
    assert_eq!(
        compare(&backend, &original)["unpaired"],
        json!(["save_receive"])
    );
    v["latency_us"]["save_received"] = json!(vec![150; 33]);
    assert!(summarize(&v).is_err());
}

#[test]
fn experience_limits_are_inclusive_and_failures_cannot_be_paired() {
    for (name, limit) in [
        ("tray_capture", 150_000),
        ("save_feedback", 32_000),
        ("usage_filter", 20_000),
        ("shot_search", 100_000),
        ("clipboard_search", 100_000),
    ] {
        let mut v = example();
        v["latency_us"] = json!({(name):vec![limit; 33]});
        let before = summarize(&v).unwrap();
        assert_eq!(before["latency_us"][name]["status"], "within_limit");
        v["latency_us"][name] = json!(vec![limit + 1; 33]);
        let after = summarize(&v).unwrap();
        let diff = compare(&after, &before);
        assert_eq!(diff["delta_us"][name]["p95"], 1);
        assert_eq!(diff["delta_us"][name]["crossed_limit"], true);
        v["latency_us"][name][4] = json!("timeout");
        let failed = summarize(&v).unwrap();
        assert_eq!(failed["latency_us"][name]["status"], "failures");
        assert_eq!(compare(&failed, &before)["delta_us"], json!({}));
    }
}
