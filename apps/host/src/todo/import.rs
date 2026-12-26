//! Conversion is explicit. The core receives only reviewed text and references;
//! it does not inspect the clipboard, an image, a browser or a recording file.
use super::validate::{self, LIMIT, TEXT, TITLE};
use super::{Board, ImportMode, Task, Template};
use std::collections::{HashMap, HashSet};

impl Board {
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
