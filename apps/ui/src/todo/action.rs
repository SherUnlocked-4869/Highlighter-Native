//! One transaction for one user action. Build it on a private snapshot so
//! a partial batch, failed validation or failed write never leaks into a view.
use super::*;
use model::{ImportMode, Step};

#[derive(Clone, Debug)]
pub(super) enum Change {
    Create(Task),
    Import(String, ImportMode, Task),
    Edit(Task),
    Duplicate(u64),
    Complete(u64),
    Repeat(u64, Option<Repeat>),
    Reopen(u64),
    Skip(u64),
    Trash(u64, bool),
    Restore(u64),
    Erase(u64),
    Reorder(u64, u64, bool),
    Relate(u64, u64, bool),
    List(u64, String, u8),
    RemoveList(u64),
    Filter(Filter),
    RemoveFilter(usize),
    HideTitle(bool),
    Batch(Vec<u64>, Bulk),
    Template(String, Vec<u64>),
    UseTemplate(u64),
    RemoveTemplate(u64),
    Promote(u64, usize),
    Undo(Arc<Board>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Bulk {
    Move(u64),
    Due(Option<i64>),
    Finish,
    Plan,
}

#[derive(Debug, Default)]
pub(super) struct Receipt {
    pub message: String,
    pub created: Vec<u64>,
    pub list: Option<u64>,
}

pub(super) fn item(board: &Board, id: u64) -> Result<&Task, String> {
    board
        .get(id)
        .ok_or_else(|| "任务已发生变化，请刷新后重试".into())
}

fn batch(board: &mut Board, ids: &[u64], action: Bulk, at: i64) -> Result<String, String> {
    if ids.is_empty() {
        return Err("请先选择任务".into());
    }
    // Validate against the preview. Selecting a blocked task together with
    // its prerequisites must not silently bypass the waiting rule.
    for &id in ids {
        let task = item(board, id)?;
        if !task.active() {
            return Err("只能整理未完成的任务".into());
        }
        if action == Bulk::Finish && !board.ready(id, at) {
            return Err(format!("「{}」仍在等待，未完成任何任务", task.title));
        }
    }
    for &id in ids {
        match action {
            Bulk::Finish => {
                board.complete(id, at)?;
            }
            _ => {
                let mut task = item(board, id)?.clone();
                match action {
                    Bulk::Due(due) => task.due = due,
                    Bulk::Move(list) => task.list = list,
                    Bulk::Plan => task.plan = Some(day(at)),
                    Bulk::Finish => unreachable!(),
                }
                board.replace(task)?;
            }
        }
    }
    let verb = match action {
        Bulk::Due(_) => "改期",
        Bulk::Move(_) => "移动",
        Bulk::Plan => "加入今天",
        Bulk::Finish => "完成",
    };
    Ok(format!("已{verb} {} 项", ids.len()))
}

impl Change {
    pub fn apply(&self, base: &Board, at: i64) -> Result<(Board, Receipt), String> {
        let mut board = base.clone();
        let mut r = Receipt::default();
        r.message = match self {
            Self::Create(task) => {
                r.created.push(board.add(task.clone())?);
                "已创建待办".into()
            }
            Self::Import(text, mode, task) => {
                r.created = board.import(text, *mode, task.clone())?;
                format!("已创建 {} 项待办", r.created.len())
            }
            Self::Edit(task) => {
                board.replace(task.clone())?;
                "已保存修改".into()
            }
            Self::Duplicate(id) => {
                let src = item(&board, *id)?;
                let copy = Task {
                    title: src.title.clone(),
                    notes: src.notes.clone(),
                    list: src.list,
                    star: src.star,
                    start: src.start,
                    due: src.due,
                    plan: src.plan,
                    deps: src.deps.clone(),
                    tags: src.tags.clone(),
                    steps: src
                        .steps
                        .iter()
                        .map(|s| Step {
                            title: s.title.clone(),
                            done: false,
                        })
                        .collect(),
                    // Cloning a task must never arm a second alert or leak references.
                    ..Task::default()
                };
                r.created.push(board.add(copy)?);
                "已复制任务".into()
            }
            Self::Repeat(id, rule) => {
                board.set_repeat(*id, *rule)?;
                "已保存修改".into()
            }
            Self::Complete(id) => {
                let unlocked = board.complete(*id, at)?;
                if unlocked.is_empty() {
                    "已完成任务".into()
                } else {
                    format!("已完成，解锁 {} 项", unlocked.len())
                }
            }
            Self::Reopen(id) => {
                board.reopen(*id)?;
                "已重新打开".into()
            }
            Self::Skip(id) => {
                board.skip(*id, at)?;
                "已跳过本次".into()
            }
            Self::Trash(id, confirmed) => {
                board.trash(*id, at, *confirmed)?;
                "已移到回收站".into()
            }
            Self::Restore(id) => {
                board.restore(*id)?;
                "已恢复任务".into()
            }
            Self::Erase(id) => {
                board.erase(*id)?;
                "已永久删除".into()
            }
            Self::Reorder(id, target, after) => {
                board.reorder(*id, *target, *after)?;
                "已调整手动排序".into()
            }
            Self::Relate(id, pre, add) => {
                if *add {
                    board.link(*id, *pre)?;
                    "已添加前置任务".into()
                } else {
                    board.unlink(*id, *pre)?;
                    "已解除关系".into()
                }
            }
            Self::List(id, name, color) => {
                if *id == 0 {
                    r.list = Some(board.add_list(name, *color)?);
                    "已新建清单".into()
                } else {
                    board.rename_list(*id, name, *color)?;
                    "已更新清单".into()
                }
            }
            Self::RemoveList(id) => {
                board.remove_list(*id)?;
                "清单已删除，任务已移入收件箱".into()
            }
            Self::Filter(filter) => {
                if filter.name.trim().is_empty() {
                    return Err("请输入筛选名称".into());
                }
                if board.filters.iter().any(|v| v.name == filter.name) {
                    return Err("这个名称已经用过了".into());
                }
                board.filters.push(filter.clone());
                "已保存筛选".into()
            }
            Self::RemoveFilter(i) => {
                if *i >= board.filters.len() {
                    return Err("筛选已不存在".into());
                }
                board.filters.remove(*i);
                "已移除筛选".into()
            }
            Self::HideTitle(hide) => {
                board.hide_title = *hide;
                if *hide {
                    "通知将隐藏标题"
                } else {
                    "通知将显示标题"
                }
                .into()
            }
            Self::Batch(ids, action) => batch(&mut board, ids, *action, at)?,
            Self::Template(name, ids) => {
                board.make_template(name, ids)?;
                format!("已保存 {} 项流程", ids.len())
            }
            Self::UseTemplate(id) => {
                r.created = board.use_template(*id)?;
                format!("已从模板创建 {} 项", r.created.len())
            }
            Self::RemoveTemplate(id) => {
                board.templates.retain(|t| t.id != *id);
                "已删除模板".into()
            }
            Self::Promote(id, index) => {
                let mut parent = item(&board, *id)?.clone();
                if !parent.active() || *index >= parent.steps.len() {
                    return Err("子步骤已变更".into());
                }
                let step = parent.steps.remove(*index);
                let child = Task {
                    title: step.title.chars().take(180).collect(),
                    notes: if step.title.chars().count() > 180 {
                        step.title
                    } else {
                        String::new()
                    },
                    list: parent.list,
                    tags: parent.tags.clone(),
                    ..Task::default()
                };
                board.replace(parent)?;
                let child = board.add(child)?;
                if step.done {
                    board.complete(child, at)?;
                }
                r.created.push(child);
                "已转为独立任务".into()
            }
            Self::Undo(previous) => {
                board.undo_from(previous);
                "已撤销".into()
            }
        };
        Ok((board, r))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn new_task(title: &str) -> Task {
        Task {
            title: title.into(),
            ..Task::default()
        }
    }

    #[test]
    fn stop_repeating_after_reopening_an_edited_series_is_undoable() {
        let mut board = Board::default();
        let first = board
            .add(Task {
                repeat: Some(Repeat::Daily),
                due: Some(1000),
                ..new_task("原计划")
            })
            .unwrap();
        board.complete(first, 1000).unwrap();
        let next = board
            .tasks
            .iter()
            .find(|t| t.previous == Some(first))
            .unwrap()
            .id;
        let task = board.get_mut(next).unwrap();
        task.title = "改动已保留".into();
        board.reopen(first).unwrap();
        let (mut changed, _) = Change::Repeat(first, None).apply(&board, 1002).unwrap();
        assert!(changed.tasks.iter().all(|t| t.repeat.is_none()));
        assert_eq!(changed.get(next).unwrap().title, "改动已保留");
        assert_eq!(changed.get(next).unwrap().due, board.get(next).unwrap().due);
        changed.undo_from(&board);
        assert_eq!(changed.tasks, board.tasks);
    }

    #[test]
    fn one_undo_covers_import_and_out_of_order_batch_never_changes_original() {
        let mut before = Board::default();
        before.add(new_task("其他任务")).unwrap();
        let (board, receipt) = Change::Import(
            "设计\n开发\n验收".into(),
            ImportMode::Chain,
            Task::default(),
        )
        .apply(&before, 10)
        .unwrap();
        assert_eq!(receipt.created.len(), 3);
        assert!(
            Change::Batch(receipt.created.clone(), Bulk::Finish)
                .apply(&board, 10)
                .is_err()
        );
        assert!(board.tasks.iter().all(|t| t.done.is_none()));
        let (undone, _) = Change::Undo(Arc::new(before.clone()))
            .apply(&board, 10)
            .unwrap();
        assert_eq!(undone.tasks, before.tasks);
        assert!(undone.high_water >= board.high_water);
    }

    #[test]
    fn promotion_preserves_step_progress_and_parent_list() {
        let mut board = Board::default();
        let list = board.add_list("工作", 1).unwrap();
        let mut parent = new_task("上线准备");
        parent.list = list;
        parent.steps.push(Step {
            title: "核对清单".into(),
            done: true,
        });
        let id = board.add(parent).unwrap();
        let (result, r) = Change::Promote(id, 0).apply(&board, 120).unwrap();
        assert_eq!(result.get(r.created[0]).unwrap().list, list);
        assert_eq!(result.get(r.created[0]).unwrap().done, Some(120));
        assert!(result.get(id).unwrap().steps.is_empty());
        assert_eq!(board.get(id).unwrap().steps.len(), 1);
    }

    #[test]
    fn long_step_becomes_a_short_title_with_all_text_in_notes() {
        let mut board = Board::default();
        let full = "条目🌿".repeat(120);
        let mut task = new_task("项目");
        task.steps.push(Step {
            title: full.clone(),
            done: false,
        });
        let id = board.add(task).unwrap();
        let (board, receipt) = Change::Promote(id, 0).apply(&board, 0).unwrap();
        let child = board.get(receipt.created[0]).unwrap();
        assert_eq!(child.title.chars().count(), 180);
        assert_eq!(child.notes, full);
    }
}
