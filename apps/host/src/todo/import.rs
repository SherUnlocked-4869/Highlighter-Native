//! Conversion is explicit. The core receives only reviewed text and references;
//! it does not inspect the clipboard, an image, a browser or a recording file.
use super::validate::{self, LIMIT, TEXT, TITLE};
use super::{Board, ImportMode, Task, Template};
use std::collections::{HashMap, HashSet};

/// Draft IDs are scoped to a single review. Never resolve them against
/// existing tasks, even when a draft ID happens to match a real one.
pub(crate) fn validate_drafts(rows: &[Task]) -> Result<(), String> {
    if rows.is_empty() || rows.len() > LIMIT {
        return Err("每次请创建 1 至 500 项待办。".into());
    }
    validate::check_graph(rows, &HashSet::new())
}

impl Board {
    /// Carry only reviewed text, availability, deadline and internal links.
    /// Metadata and external prerequisites come from the local editor.
    pub fn import_drafts(&mut self, rows: &[Task], base: &Task) -> Result<Vec<u64>, String> {
        validate_drafts(rows)?;
        for &id in &base.deps {
            self.live(id)?;
        }
        let first = self.next_id()?;
        let mut ids = HashMap::with_capacity(rows.len());
        for (i, row) in rows.iter().enumerate() {
            let id = first.checked_add(i as u64).ok_or("待办编号已满。")?;
            ids.insert(row.id, id);
        }
        let created = Some(super::now());
        let tasks = rows
            .iter()
            .map(|row| {
                // As with manual chains, initial prerequisites gate each root.
                let deps = if row.deps.is_empty() {
                    base.deps.clone()
                } else {
                    row.deps.iter().map(|d| ids[d]).collect()
                };
                let notes = [row.notes.trim(), base.notes.trim()]
                    .into_iter()
                    .filter(|text| !text.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n\n");
                Task {
                    id: ids[&row.id],
                    title: row.title.trim().to_owned(),
                    notes,
                    start: row.start,
                    due: row.due,
                    deps,
                    created,
                    list: base.list,
                    star: base.star,
                    plan: base.plan,
                    tags: base.tags.clone(),
                    source: base.source.clone(),
                    reference: base.reference.clone(),
                    ..Task::default()
                }
            })
            .collect();
        self.append_tasks(tasks)
    }

    pub fn import(&mut self, text: &str, mode: ImportMode, base: Task) -> Result<Vec<u64>, String> {
        if text.chars().count() > TEXT || text.contains('\0') {
            return Err("文字超过 32,768 字或包含不支持的字符，请分段处理。".into());
        }
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        let clean = normalized.trim();
        if clean.is_empty() {
            return Err("请先填写待办内容。".into());
        }
        let lines = if mode == ImportMode::One {
            vec![clean]
        } else {
            clean
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect()
        };
        if lines.len() > LIMIT {
            return Err("每次最多创建 500 项，请分批保存。".into());
        }
        // A caller may request a source excerpt, but only the reviewed text
        // may reach storage. Never keep a stale pre-edit selection or OCR line.
        let mut base = base;
        let retain_excerpt = !base.original.is_empty();
        base.original.clear();
        base.title.clear();
        base.created = Some(super::now());
        base.reset_alarms(0);
        let first = self.next_id()?;
        let mut tasks = Vec::with_capacity(lines.len());
        for (i, part) in lines.into_iter().enumerate() {
            let mut t = base.clone();
            t.id = first.checked_add(i as u64).ok_or("待办编号已满。")?;
            let (title, body) = part.split_once('\n').unwrap_or((part, ""));
            let title = title.trim().replace('\t', " ");
            t.title = title.chars().take(TITLE).collect();
            let body = if title.chars().count() > TITLE {
                part
            } else {
                body.trim()
            };
            t.notes = [body, t.notes.trim()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n");
            if retain_excerpt {
                t.original = part.to_owned();
            }
            if mode == ImportMode::Chain && i != 0 {
                t.deps = vec![t.id - 1];
            }
            t.done = None;
            t.trash = None;
            t.previous = None;
            t.skipped = false;
            tasks.push(t);
        }
        self.append_tasks(tasks)
    }

    /// Retain only the selected workflow and its internal edges. A template
    /// never silently creates a second reminder or duplicates a source pointer.
    pub fn make_template(&mut self, name: &str, ids: &[u64]) -> Result<u64, String> {
        let name = name.trim();
        if !validate::single(name, 64) || self.templates.iter().any(|t| t.name == name) {
            return Err("模板名称应为 1 至 64 字，不能与已有模板同名。".into());
        }
        if ids.is_empty() || ids.len() > LIMIT || self.templates.len() >= LIMIT {
            return Err("请选择 1 至 500 项任务，最多可保存 500 个模板。".into());
        }
        let chosen: HashSet<_> = ids.iter().copied().collect();
        if chosen.len() != ids.len() {
            return Err("不能重复选择同一任务。".into());
        }
        let mut tasks = Vec::with_capacity(ids.len());
        for &id in ids {
            let t = self.live(id)?;
            let mut steps = t.steps.clone();
            for step in &mut steps {
                step.done = false;
            }
            tasks.push(Task {
                id,
                title: t.title.clone(),
                notes: t.notes.clone(),
                list: t.list,
                star: t.star,
                tags: t.tags.clone(),
                steps,
                deps: t
                    .deps
                    .iter()
                    .copied()
                    .filter(|p| chosen.contains(p))
                    .collect(),
                ..Task::default()
            });
        }
        let id = self.next_id()?;
        self.templates.push(Template {
            id,
            name: name.to_owned(),
            tasks,
        });
        self.high_water = id;
        Ok(id)
    }

    pub fn use_template(&mut self, id: u64) -> Result<Vec<u64>, String> {
        let mut tasks = self
            .templates
            .iter()
            .find(|t| t.id == id)
            .ok_or("模板已不存在。")?
            .tasks
            .clone();
        let first = self.next_id()?;
        let mut mapping = HashMap::new();
        let created = super::now();
        for (i, t) in tasks.iter_mut().enumerate() {
            let next = first.checked_add(i as u64).ok_or("待办编号已满。")?;
            mapping.insert(t.id, next);
            t.id = next;
            t.created = Some(created);
        }
        for t in &mut tasks {
            for d in &mut t.deps {
                *d = *mapping.get(d).ok_or("模板内的前置任务已丢失。")?;
            }
        }
        self.append_tasks(tasks)
    }
}

#[cfg(test)]
mod draft_tests {
    use super::*;

    fn row(id: u64, deps: &[u64]) -> Task {
        Task {
            id,
            title: format!("任务{id}"),
            deps: deps.to_vec(),
            ..Default::default()
        }
    }

    #[test]
    fn reviewed_batch_remaps_forward_diamond_and_preserves_local_metadata() {
        let mut board = Board::default();
        let before = board.add(row(9, &[])).unwrap();
        let list = board.add_list("测试", 2).unwrap();
        let base = Task {
            list,
            deps: vec![before],
            tags: vec!["核对".into()],
            plan: Some(1),
            star: true,
            source: "划词".into(),
            notes: "共用备注".into(),
            original: "原文不保存".into(),
            ..Default::default()
        };
        let mut rows = vec![row(4, &[2, 3]), row(3, &[1]), row(2, &[1]), row(1, &[])];
        rows[1].start = Some(30000);
        rows[1].due = Some(31415);
        rows[1].remind = Some(30100);
        rows[1].notes = "确认".into();
        rows[1].source = "外部".into();
        rows[1].done = Some(1234);
        let ids = board.import_drafts(&rows, &base).unwrap();
        assert_eq!(board.get(ids[0]).unwrap().deps, [ids[2], ids[1]]);
        assert_eq!(board.get(ids[1]).unwrap().deps, [ids[3]]);
        assert_eq!(board.get(ids[2]).unwrap().deps, [ids[3]]);
        assert_eq!(board.get(ids[3]).unwrap().deps, [before]);
        let t = board.get(ids[1]).unwrap();
        assert_eq!(t.notes, "确认\n\n共用备注");
        assert!(t.active() && t.created.is_some() && t.original.is_empty());
        assert_eq!(t.start, Some(30000));
        assert!(t.remind.is_none());
        assert_eq!(t.due, Some(31415));
        assert_eq!(t.source, "划词");
        assert_eq!(t.tags, ["核对"]);
        assert!(t.star && t.list == list && t.plan == Some(1));
        board.validate().unwrap();
    }

    #[test]
    fn invalid_review_never_writes_a_prefix_or_binds_a_draft_id_to_existing_tasks() {
        let mut board = Board::default();
        board.add(row(3, &[])).unwrap();
        let before = board.clone();
        for rows in [
            vec![],
            vec![
                row(1, &[]),
                Task {
                    start: Some(601),
                    due: Some(600),
                    ..row(2, &[])
                },
            ],
            vec![row(9, &[1])],
            vec![row(1, &[1])],
            vec![row(1, &[2]), row(2, &[1])],
            vec![row(1, &[]), row(1, &[])],
            vec![row(7, &[4, 4]), row(4, &[])],
            vec![
                row(7, &[]),
                Task {
                    id: 8,
                    ..Default::default()
                },
            ],
        ] {
            assert!(board.import_drafts(&rows, &Task::default()).is_err());
            assert_eq!(board, before);
        }
        let bad_base = Task {
            list: 999,
            ..Default::default()
        };
        assert!(board.import_drafts(&[row(1, &[])], &bad_base).is_err());
        assert_eq!(board, before);
    }
}
