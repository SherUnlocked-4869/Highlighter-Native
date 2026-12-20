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
