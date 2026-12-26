//! Export only visible metadata, never free-form notes, references or source material.
use super::{Board, Task, day, format_day, format_time, now, query::Lookup};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

fn csv_field(text: &str) -> String {
    let head = text.trim_start_matches(|c: char| {
        c.is_whitespace()
            || c.is_control()
            || matches!(
                c,
                '\u{feff}' | '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{2060}'
            )
    });
    let dangerous = head.starts_with(['=', '+', '-', '@', '＝', '＋', '－', '＠'])
        || text.starts_with(['\r', '\n', '\t']);
    let prefix = if dangerous { "'" } else { "" };
    format!("\"{prefix}{}\"", text.replace('"', "\"\""))
}

fn plain(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            // Escape raw HTML, links, image syntax, code and automatic URL/email detection.
            '&' | '<' | '>' | '@' | ':' | '.' | '/' | '\\' | '[' | ']' | '(' | ')' | '\x60'
            | '*' | '_' | '~' | '#' | '!' | '|' | '$' => {
                let _ = write!(out, "&#{};", c as u32);
            }
            c if c.is_control() => out.push(' '),
            _ => out.push(c),
        }
    }
    out
}

fn status(t: &Task, ready: bool, at: i64) -> &'static str {
    if t.skipped {
        "已跳过"
    } else if let Some(done) = t.done {
        if t.due.is_some_and(|d| d < done) {
            "逾期完成"
        } else {
            "已完成"
        }
    } else if t.due.is_some_and(|d| d < at) {
        if ready {
            "已逾期"
        } else {
            "已逾期，仍在等待"
        }
    } else if !ready {
        if t.start.is_some_and(|s| s > at) {
            "未到可做时间"
        } else {
            "等待前置"
        }
    } else {
        "可做"
    }
}

fn date_time(value: Option<i64>, date_only: bool) -> String {
    value
        .map(|t| {
            if date_only && t.rem_euclid(1440) == 1439 {
                format_day(day(t))
            } else {
                format_time(t)
            }
        })
        .unwrap_or_default()
}

fn report_line(out: &mut String, t: &Task, list: &str, state: &str, csv: bool) {
    let plan = t.plan.map(format_day).unwrap_or_default();
    let due = date_time(t.due, true);
    let done = date_time(t.done, false);
    let tags = t
        .tags
        .iter()
        .map(|s| format!("#{s}"))
        .collect::<Vec<_>>()
        .join(" ");
    if csv {
        let row = [t.title.as_str(), list, state, &plan, &due, &done, &tags]
            .map(csv_field)
            .join(",");
        out.push_str(&row);
        out.push_str("\r\n");
    } else {
        let mark = if t.done.is_some() && !t.skipped {
            "x"
        } else {
            " "
        };
        let _ = write!(
            out,
            "- [{mark}] {} · {} · {}",
            plain(&t.title),
            plain(list),
            state
        );
        if !plan.is_empty() {
            let _ = write!(out, " · 计划 {plan}");
        }
        if !due.is_empty() {
            let _ = write!(out, " · 截止 {due}");
        }
        if !done.is_empty() {
            let _ = write!(out, " · {done}");
        }
        if !tags.is_empty() {
            let _ = write!(out, " · {}", plain(&tags));
        }
        out.push('\n');
    }
}

impl Board {
    pub fn export(&self, ids: &[u64], csv: bool) -> String {
        let at = now();
        let by_id: HashMap<_, _> = self.tasks.iter().map(|t| (t.id, t)).collect();
        let lists: HashMap<_, _> = self.lists.iter().map(|l| (l.id, l.name.as_str())).collect();
        let lookup = Lookup::new(self, at);
        let mut out = if csv {
            String::from("标题,清单,状态,计划日期,截止时间,完成或跳过时间,标签\r\n")
        } else {
            String::new()
        };
        let mut seen = HashSet::new();
        for id in ids {
            let Some(&t) = by_id.get(id) else {
                continue;
            };
            if t.trash.is_some() || !seen.insert(id) {
                continue;
            }
            let list = lists.get(&t.list).copied().unwrap_or("收件箱");
            report_line(&mut out, t, list, status(t, lookup.ready(t), at), csv);
        }
        out
    }

    // Evaluate dependencies before restricting by list. Never rebuild the graph
    // from just the rows visible in a filtered report.
    fn reviewed(
        &self,
        from: i64,
        to: i64,
        at: i64,
        list: Option<u64>,
    ) -> Vec<(usize, &Task, &'static str)> {
        if from > to {
            return Vec::new();
        }
        let lookup = Lookup::new(self, at);
        let mut rows = Vec::new();
        for t in &self.tasks {
            if t.trash.is_some() || list.is_some_and(|id| t.list != id) {
                continue;
            }
            let ready = lookup.ready(t);
            let which = if let Some(done) = t.done {
                if !(from..=to).contains(&day(done)) {
                    continue;
                }
                if t.skipped { 1 } else { 0 }
            } else if t.due.is_some_and(|d| d < at && day(d) <= to) {
                2
            } else if !ready {
                3
            } else if t.due.is_some_and(|d| (from..=to).contains(&day(d)))
                || t.plan.is_some_and(|p| (from..=to).contains(&p))
            {
                4
            } else {
                continue;
            };
            rows.push((which, t, status(t, ready, at)));
        }
        rows.sort_by_key(|(group, t, _)| {
            (*group, t.done.map(|d| -d).or(t.due).unwrap_or(i64::MAX))
        });
        rows
    }

    pub fn review_ids(&self, from: i64, to: i64, at: i64, list: Option<u64>) -> Vec<u64> {
        self.reviewed(from, to, at, list)
            .into_iter()
            .map(|(_, t, _)| t.id)
            .collect()
    }

    pub fn review(&self, from: i64, to: i64, at: i64) -> String {
        self.review_list(from, to, at, None)
    }

    pub fn review_list(&self, from: i64, to: i64, at: i64, list: Option<u64>) -> String {
        let mut out = format!("## 待办回顾　{} 至 {}\n", format_day(from), format_day(to));
        let lists: HashMap<_, _> = self.lists.iter().map(|l| (l.id, l.name.as_str())).collect();
        let groups = [
            "区间内完成",
            "区间内跳过",
            "已逾期未完成",
            "当前仍在等待",
            "区间内计划或到期",
        ];
        let rows = self.reviewed(from, to, at, list);
        if rows.is_empty() {
            out.push_str("\n没有符合条件的任务。\n");
        }
        for section in rows.chunk_by(|a, b| a.0 == b.0) {
            let _ = writeln!(out, "\n### {} · {} 项", groups[section[0].0], section.len());
            for (_, t, state) in section {
                report_line(
                    &mut out,
                    t,
                    lists.get(&t.list).copied().unwrap_or("收件箱"),
                    state,
                    false,
                );
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn markdown_and_spreadsheet_keep_text_inert_and_omit_private_fields() {
        let mut b = Board::default();
        let id = b
            .add(Task {
                title: "=SUM(2,3) \"<img>\" ![x](file://secret)".into(),
                notes: "PRIVATE-NOTE".into(),
                source: "PRIVATE-ORIGIN".into(),
                original: "PRIVATE-RAW".into(),
                ..Task::default()
            })
            .unwrap();
        let csv = b.export(&[id, id], true);
        assert_eq!(csv.lines().count(), 2);
        assert!(csv.contains("\"'=SUM(2,3) \"\"<img>\"\""));
        assert!(csv_field("  +123").starts_with("\"'"));
        assert!(csv_field("\u{feff} @x").starts_with("\"'"));
        let md = b.export(&[id], false);
        for raw in ["<img>", "![", "file:", "PRIVATE-"] {
            assert!(!md.contains(raw));
        }
        assert!(!csv.contains("PRIVATE-"));
    }

    #[test]
    fn scoped_review_checks_outside_prerequisite_and_reports_late_finish_once() {
        let mut b = Board::default();
        let project = b.add_list("项目", 0).unwrap();
        let pre = b
            .add(Task {
                title: "外部资料".into(),
                ..Task::default()
            })
            .unwrap();
        let id = b
            .add(Task {
                title: "输出报告".into(),
                list: project,
                deps: vec![pre],
                ..Task::default()
            })
            .unwrap();
        let late = b
            .add(Task {
                title: "核对".into(),
                list: project,
                due: Some(1),
                ..Task::default()
            })
            .unwrap();
        b.complete(late, 2).unwrap();
        let report = b.review_list(0, 0, 5, Some(project));
        assert!(report.contains("等待前置") && !report.contains("外部资料"));
        assert!(report.contains("逾期完成"));
        assert_eq!(b.review_ids(0, 0, 5, Some(project)), vec![late, id]);
        b.complete(pre, 7).unwrap();
        assert_eq!(b.review_ids(0, 0, 8, Some(project)), vec![late]);
        assert!(b.review_ids(1, 2, 8, None).is_empty());
    }
}
