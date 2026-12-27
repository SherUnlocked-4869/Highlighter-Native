use super::*;
use crate::todo::{Board, parse_time};

#[test]
fn quoted_records_use_physical_start_lines_and_batch_ids() {
    let sample = include_str!("../../../../../tests/fixtures/todo-quote.csv");
    let crlf = sample.replace("\r\n", "\n").replace('\n', "\r\n");
    let rows = parse(&format!("\u{feff}{crlf}"), true).unwrap().rows;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].line, 2);
    assert_eq!(rows[1].line, 4);
    assert_eq!(rows[0].task.notes, "分列税费,保留\"含税价\"\n核对数量");
    assert_eq!(
        rows[0].task.due,
        parse_time("2030-05-15 12:00", true).unwrap()
    );
    assert_eq!(rows[1].task.due, None);
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row.task.id, i as u64 + 1);
        assert!(row.task.deps.is_empty() && row.checked && row.warning.is_empty());
    }
    let mut tasks: Vec<_> = rows.into_iter().map(|r| r.task).collect();
    tasks[1].deps.push(1);
    let mut board = Board::default();
    board
        .add(Task {
            title: "原有".into(),
            ..Default::default()
        })
        .unwrap();
    let ids = board.import_drafts(&tasks, &Task::default()).unwrap();
    assert_eq!(board.get(ids[1]).unwrap().deps, [ids[0]]);
    assert_eq!(board.get(ids[0]).unwrap().notes, tasks[0].notes);
}

#[test]
fn markdown_excludes_code_and_never_infers_dependencies() {
    let s = "\u{feff}# - [ ] 标题\n- [ ] 整理报价\n- [x] 旧任务\n````md\n```\n- [ ] 代码\n````\n  ~~~\n- [ ] 示例\n  ~~~~\n  - [X] 历史\n    - [ ] 等报价 · 确认\n- [ ]";
    let rows = parse(s, false).unwrap().rows;
    assert_eq!(
        rows.iter().map(|r| (r.line, r.checked)).collect::<Vec<_>>(),
        [(2, true), (3, false), (11, false), (12, true), (13, false)]
    );
    assert!(rows.iter().all(|r| r.task.deps.is_empty()));
    assert_eq!(rows[3].task.title, "等报价 · 确认");
    assert!(
        rows.iter()
            .filter(|r| !r.checked)
            .all(|r| !r.warning.is_empty())
    );
}

#[test]
fn exported_metadata_is_never_installed_as_local_task_state() {
    let due = parse_time("2030-05-15", true).unwrap();
    let mut board = Board::default();
    let list = board.add_list("列表", 1).unwrap();
    let mut ids = vec![];
    for title in [
        "报价 & ![x](http://a.b) &#91;",
        "=SUM(1,2)",
        "旧任务",
        "已跳过的任务",
        "a · b",
    ] {
        ids.push(
            board
                .add(Task {
                    title: title.into(),
                    list,
                    due,
                    plan: Some(1),
                    notes: "PRIVATE".into(),
                    tags: vec!["标签 · 可做".into()],
                    ..Default::default()
                })
                .unwrap(),
        );
    }
    board.complete(ids[2], due.unwrap() + 1).unwrap();
    let skipped = board.get_mut(ids[3]).unwrap();
    skipped.done = Some(2);
    skipped.skipped = true;
    for csv in [false, true] {
        let output = board.export_at(&ids, csv, 0);
        let p = parse(&output, csv).unwrap();
        assert_eq!(p.rows.len(), ids.len());
        assert_eq!(p.rows[0].task.title, board.get(ids[0]).unwrap().title);
        if csv {
            assert_eq!(p.rows[1].task.title, "'=SUM(1,2)");
        } else {
            assert!(!p.rows[4].warning.is_empty());
        }
        assert!(p.rows[4].task.title.contains("a · b"));
        for (i, r) in p.rows.iter().enumerate() {
            assert_eq!(r.task.due, due);
            assert_eq!(r.checked, !matches!(i, 2 | 3));
            assert_eq!(
                r.task,
                Task {
                    id: i as u64 + 1,
                    title: r.task.title.clone(),
                    due,
                    ..Default::default()
                }
            );
        }
    }
    let report = board.review_list(0, crate::todo::day(due.unwrap()) + 1, 0, Some(list));
    let p = parse(&report, false).unwrap();
    assert_eq!(p.rows.len(), ids.len());
    assert_eq!(p.rows.iter().filter(|r| !r.checked).count(), 2);
}

#[test]
fn export_language_is_independent_of_the_current_ui() {
    for (hdr, state, skipped) in [
        (
            "标题,清单,状态,计划日期,截止时间,完成或跳过时间,标签",
            "已完成",
            "已跳过",
        ),
        (
            "Title,List,Status,Planned date,Due,Completed or skipped,Tags",
            "Completed late",
            "Skipped",
        ),
        (
            "標題,清單,狀態,計畫日期,截止時間,完成或略過時間,標籤",
            "逾期完成",
            "已略過",
        ),
    ] {
        let csv = format!(
            "{hdr}\nA,L,{state},,2030-05-15,2030-05-17 03:00,\nB,L,{skipped},,,2030-05-17 03:00,"
        );
        let md = format!(
            "- [x] A · L · {state} · 2030-05-17 03:00\n- [ ] B · L · {skipped} · 2030-05-17 03:00"
        );
        for preview in [parse(&csv, true).unwrap(), parse(&md, false).unwrap()] {
            assert_eq!(preview.rows.len(), 2);
            assert!(
                preview
                    .rows
                    .iter()
                    .all(|r| !r.checked && !r.warning.is_empty())
            );
        }
    }
}

#[test]
fn flags_duplicates_unknown_columns_bad_dates_and_missing_titles() {
    let s = "Due,Title,Notes,UnknownField\n2030-02-29,A,1,x\n,A,2,y\n,,3,z\n2032-02-29,=cmd(),4,z";
    let p = parse(s, true).unwrap();
    assert!(p.notice.contains("UnknownField"));
    assert_eq!(p.rows.len(), 4);
    assert!(!p.rows[0].checked && p.rows[0].task.due.is_none());
    assert!(p.rows[1].checked && !p.rows[1].warning.is_empty());
    assert!(!p.rows[2].checked && !p.rows[2].warning.is_empty());
    assert_eq!(p.rows[3].task.title, "=cmd()");
    assert_eq!(p.rows[3].task.notes, "4");
    assert_eq!(
        p.rows[3].task.due,
        parse_time("2032-02-29 23:59", false).unwrap()
    );
}

#[test]
fn row_controls_never_reach_the_single_line_editor() {
    let preview = parse("Title,Notes\n\"A\r\nB\tC\",\"one\ntwo\"\nX,Y", true).unwrap();
    let row = &preview.rows[0];
    assert_eq!(row.task.title, "A B C");
    assert_eq!(row.task.notes, "one\ntwo");
    assert!(!row.checked && !row.warning.is_empty());
    assert_eq!(preview.rows[1].line, 5);
    let title = "字".repeat(181);
    let row = parse(&format!("Title\n{title}"), true)
        .unwrap()
        .rows
        .pop()
        .unwrap();
    assert!(!row.checked && !row.warning.is_empty());
    assert_eq!(row.task.title, title);
}

#[test]
fn file_reader_checks_local_type_encoding_and_byte_limit_without_disclosing_path() {
    use std::fs;
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .join(format!(".tmp-todo-files-host-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let sample = dir.join("synthetic.CSV");
    assert!(!read(&sample).unwrap_err().contains("synthetic"));
    assert!(read(&sample.with_extension("txt")).is_err());
    assert!(read(Path::new(r"\\host\share\example.md")).is_err());
    fs::write(&sample, b"\xff\xfeT\0").unwrap();
    assert_eq!(read(&sample).unwrap_err(), encoding_error());
    fs::write(&sample, "\u{feff}Title\r\nSample").unwrap();
    let preview = read(&sample).unwrap();
    assert_eq!(preview.rows[0].task.title, "Sample");
    File::options()
        .write(true)
        .open(&sample)
        .unwrap()
        .set_len(MAX_BYTES as u64 + 1)
        .unwrap();
    assert_eq!(read(&sample).unwrap_err(), too_large());
    fs::remove_file(sample).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn refuses_partial_files_and_limits_work_before_review() {
    for csv in [
        "",
        "Title",
        "List,Notes\n1,2",
        "Title,标题\na,b",
        "Title\na\n\"b",
        "Title\na\nb\"c",
        "Title\na\n\"b\"q",
        "Title,Notes\na,b\nc",
        "Title\nx\0",
    ] {
        assert!(parse(csv, true).is_err(), "{csv:?}");
    }
    assert!(parse("# 标题\n```\n- [ ] 伪任务", false).is_err());
    assert!(parse("Title\na\n\"b", true).unwrap_err().contains('3'));
    assert!(parse(&format!("Title\n{}", "a\n".repeat(501)), true).is_err());
    assert!(parse(&"- [ ] a\n".repeat(501), false).is_err());
    assert_eq!(
        parse(&"- [ ] a\n".repeat(500), false).unwrap().rows.len(),
        500
    );
    assert!(parse(&format!("- [ ] {}", "x".repeat(MAX_BYTES)), false).is_err());
    assert!(parse(&format!("Title\n{}", "x".repeat(4097)), true).is_err());
    assert!(
        parse(
            &format!("Title{}\na{}", ",".repeat(128), ",".repeat(128)),
            true
        )
        .is_err()
    );
    assert!(parse(&format!("Title,Notes\na,{}", "字".repeat(65_537)), true).is_err());
}
