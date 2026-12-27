#[test]
fn probe_1() {
    let p = parse("\u{feff}SeP=;\r\n标题;备注\r\n甲;乙,丙\r\n", true).unwrap();
    assert_eq!(p.rows.len(), 1);
    let r = &p.rows[0];
    assert_eq!(
        (r.line, r.task.title.as_str(), r.task.notes.as_str()),
        (3, "甲", "乙,丙")
    );
}

#[test]
fn probe_2() {
    let p = parse("SEP=,\rTitle,Notes\r\rA,B;C\rsep=;,D", true).unwrap();
    assert_eq!((p.rows[0].line, p.rows[0].task.notes.as_str()), (4, "B;C"));
    assert_eq!(
        (p.rows[1].line, p.rows[1].task.title.as_str()),
        (5, "sep=;")
    );
}

#[test]
fn probe_3() {
    let p = parse("sep=;\nTitle;Notes\n\"x;y\";\"a;\"\"b\"\"\nc\"\n\nz;", true).unwrap();
    assert_eq!(p.rows[0].task.title, "x;y");
    assert_eq!(p.rows[0].task.notes, "a;\"b\"\nc");
    assert_eq!(p.rows[1].line, 6);
    assert!(p.rows[1].task.notes.is_empty());
}

#[test]
fn probe_4() {
    for prefix in [
        "",
        "\nsep=;\n",
        " sep=;\n",
        "sep=; \n",
        "sep=|\n",
        "sep=;;\n",
        "sep=;\nsep=;\n",
    ] {
        assert!(parse(&format!("{prefix}Title;Notes\nA;B"), true).is_err());
    }
    let p = parse("Title,Notes\nsep=;,literal", true).unwrap();
    assert_eq!(p.rows[0].task.title, "sep=;");
}

#[test]
fn probe_5() {
    for bad in ["b", "b;\"missing", "b;\"ok\"x"] {
        let err = parse(&format!("sep=;\nTitle;Notes\nA;\"a\nb\"\n{bad}"), true).unwrap_err();
        assert!(err.contains('5'), "{err}");
    }
    let err = parse("sep=;\nTitle;标题\nA;B", true).unwrap_err();
    assert!(err.contains('2'));
}

#[test]
fn probe_6() {
    let p = parse(
        "sep=;\n標題;狀態;清單;標籤;截止時間\n同;已略過;X;A;\n同;open;Y;B;2030-02-29",
        true,
    )
    .unwrap();
    assert_eq!(p.rows.len(), 2);
    for (i, r) in p.rows.iter().enumerate() {
        assert!(!r.checked && !r.warning.is_empty());
        assert_eq!(
            r.task,
            Task {
                id: i as u64 + 1,
                title: "同".into(),
                ..Default::default()
            }
        );
    }
}

#[test]
fn probe_7() {
    for n in [127, 128] {
        let s = format!("sep=;\nTitle{}\nA{}", ";ignored".repeat(n), ";".repeat(n));
        assert_eq!(parse(&s, true).is_ok(), n == 127);
    }
    let s = format!("sep=;\nTitle;Notes\n{}", "A;z\n".repeat(500));
    assert_eq!(parse(&s, true).unwrap().rows.len(), 500);
    assert!(parse(&(s + "B;y"), true).is_err());
    let mut s = String::from("sep=;\nTitle;Other\nA;");
    s.push_str(&"x".repeat(MAX_BYTES - s.len()));
    assert_eq!(parse(&s, true).unwrap().rows[0].line, 3);
    assert!(parse(&(s + "y"), true).is_err());
}
