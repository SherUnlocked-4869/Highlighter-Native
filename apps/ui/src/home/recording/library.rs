//! Recording project capacity, legacy snapshots and explicit record archival.
use super::*;
use host_recording::{Project, ProjectCapacity, ProjectTarget};

pub(super) const WAIT: &str = "正在写入项目记录，请等待结果后再离开。";

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Transfer {
    Export,
    Archive(ProjectTarget),
}

impl Transfer {
    fn valid(&self, all: bool, items: &[Project]) -> bool {
        match self {
            Self::Export => true,
            Self::Archive(target) => all && items.iter().any(|p| target.matches(p) && p.removed),
        }
    }
}

#[derive(Default)]
pub(super) struct Library {
    pub capacity: Option<ProjectCapacity>,
    pub confirm: Option<Transfer>,
    pub running: bool,
    receipt: Option<Result<(&'static str, String), &'static str>>,
}

impl Library {
    fn accept(&mut self, action: &Transfer, all: bool, items: &[Project], busy: bool) -> bool {
        if self.running || self.confirm.as_ref() != Some(action) {
            return false;
        }
        self.confirm = None;
        if !action.valid(all, items) {
            self.receipt = Some(Err("项目已变更，请重新打开后编辑"));
        } else if busy {
            self.receipt = Some(Err("录制项目记录正忙，请稍后再试"));
        } else {
            self.running = true;
        }
        self.running
    }
}

fn warning(capacity: ProjectCapacity) -> Option<&'static str> {
    if capacity.full {
        Some("项目容量已满。新录制的视频会保留。请先归档已移除的记录，再点「重试恢复」补登记。")
    } else if capacity.warning {
        Some("项目数或索引大小已达上限的 80%。可在「全部」中归档已移除的记录，腾出容量。")
    } else {
        None
    }
}

impl Page {
    pub(super) fn ask_transfer(&mut self, action: Transfer, cx: &mut Context<Self>) {
        if !self.library.running && action.valid(self.history_all, &self.projects) {
            self.confirm_delete = None;
            self.rename = None;
            self.library.confirm = Some(action);
            self.library.receipt = None;
            cx.notify();
        }
    }

    pub(super) fn run_transfer(&mut self, action: Transfer, cx: &mut Context<Self>) {
        if !self.visible || self.player.is_some() {
            return;
        }
        // A snapshot covers every project. Serialize with all UI writes.
        let busy = !self.jobs.idle() || self.probe_task.is_some() || self.recovering;
        self.hit = Some(search::Highlight::new("录制项目", Some(&self.scroll), cx));
        cx.notify();
        if !self
            .library
            .accept(&action, self.history_all, &self.projects, busy)
        {
            return;
        }
        let visit = self.status_sync.visit;
        cx.spawn(async move |this, cx| {
            let (action, result) = cx
                .background_spawn(async move {
                    let result = match &action {
                        Transfer::Export => host_recording::export_legacy_projects(),
                        Transfer::Archive(target) => {
                            host_recording::archive_removed_project(target)
                        }
                    };
                    (action, result)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.library.running = false;
                if !this.visible || this.status_sync.visit != visit {
                    this.refresh_projects(cx);
                    return;
                }
                if this.message.as_deref() == Some(WAIT) {
                    this.message = None;
                }
                this.library.receipt = Some(result.map(|path| {
                    let label = match action {
                        Transfer::Export => "已导出旧版项目记录",
                        Transfer::Archive(target) => {
                            this.projects.retain(|p| !target.matches(p));
                            this.library.capacity = None;
                            "项目记录已归档，素材未变动"
                        }
                    };
                    (label, path.to_string_lossy().into_owned())
                }));
                this.refresh_projects(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn library_controls(&self, mut panel: Div, cx: &mut Context<Self>) -> Div {
        let row = || div().flex().items_center().flex_wrap().gap(px(8.));
        if let Some(capacity) = self.library.capacity {
            let usage = platform_win::tr_format!(
                "项目 {n} / 1,000 · 索引 {size} B / 4 MiB",
                "Projects {n} / 1,000 · Index {size} B / 4 MiB",
                "專案 {n} / 1,000 · 索引 {size} B / 4 MiB",
                n = capacity.count,
                size = capacity.bytes
            );
            let mut bar = row().child(note(usage));
            if (capacity.full || capacity.warning) && self.projects.iter().any(|p| p.removed) {
                bar = bar.child(
                    control("history-removed", "查看已移除记录", false)
                        .on_click(cx.listener(|this, _, _, cx| this.show_removed(cx))),
                );
            }
            if !self.library.running
                && capacity.count != 0
                && self.library.confirm != Some(Transfer::Export)
            {
                bar = bar.child(control("history-export", "导出旧版项目…", false).on_click(
                    cx.listener(|this, _, _, cx| this.ask_transfer(Transfer::Export, cx)),
                ));
            }
            panel = panel
                .child(bar)
                .when_some(warning(capacity), |p, text| {
                    p.child(note(text).text_color(rgb(0x9c580c)))
                })
                .when(capacity.discovery_failed, |p| {
                    p.child(note("发现的视频未能登记，已保留原记录。请检查数据目录和磁盘空间后刷新。").text_color(rgb(0xb42318)))
                })
                .when(capacity.split, |p| {
                    p.child(note(
                        "旧版无法读取分开保存的编辑记录。降级前请导出最新项目，切勿覆盖旧库。",
                    ))
                });
        }
        if self.library.running {
            panel = panel.child(note(WAIT));
        } else if self.library.confirm == Some(Transfer::Export) {
            panel = panel
                .child(note("常规备份不含录屏项目和素材。此次仅导出项目记录和编辑历史，写入新目录，超出旧版容量时自动分卷。"))
                .child(row()
                    .child(control("history-export-ok", "导出项目记录", true)
                        .on_click(cx.listener(|this, _, _, cx| this.run_transfer(Transfer::Export, cx))))
                    .child(control("history-export-no", "取消", false)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.library.confirm = None;
                            cx.notify();
                        }))));
        } else if let Some(receipt) = &self.library.receipt {
            panel = match receipt {
                Ok((label, path)) => {
                    let reveal = path.clone();
                    panel
                        .child(row().child(note(*label).text_color(rgb(0x2e7d51))).child(
                            control("history-show-file", "定位", false).on_click(cx.listener(
                                move |this, _, _, cx| this.reveal_saved_path(reveal.clone(), cx),
                            )),
                        ))
                        .child(note(path.clone()))
                }
                Err(error) => panel.child(note(*error).text_color(rgb(0xb42318))),
            };
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_requires_one_fresh_confirmation_for_the_same_removed_session() {
        let mut items = [Project {
            id: "A".into(),
            path: "a.mp4".into(),
            session_id: "take".into(),
            removed: true,
            ..Default::default()
        }];
        let archive = Transfer::Archive(items[0].target());
        let mut state = Library::default();
        assert!(!state.accept(&archive, true, &items, false));
        state.confirm = Some(archive.clone());
        assert!(!state.accept(&archive, false, &items, false));
        state.confirm = Some(archive.clone());
        items[0].removed = false;
        assert!(!state.accept(&archive, true, &items, false));
        state.confirm = Some(archive.clone());
        items[0].removed = true;
        items[0].session_id = "recovered".into();
        assert!(!state.accept(&archive, true, &items, false));
        items[0].session_id = "take".into();
        assert!(!state.accept(&archive, true, &items, false));
        state.confirm = Some(archive.clone());
        assert!(!state.accept(&Transfer::Export, true, &items, false));
        assert!(state.accept(&archive, true, &items, false));
        assert!(!state.accept(&archive, true, &items, false));
    }

    #[test]
    fn snapshots_never_overlap_a_pending_job_or_reuse_a_confirmation() {
        let mut state = Library {
            confirm: Some(Transfer::Export),
            ..Default::default()
        };
        assert!(!state.accept(&Transfer::Export, true, &[], true));
        assert!(!state.accept(&Transfer::Export, true, &[], false));
        state.confirm = Some(Transfer::Export);
        assert!(state.accept(&Transfer::Export, false, &[], false));
        assert!(state.running);
        assert!(!state.accept(&Transfer::Export, false, &[], false));
    }

    #[test]
    fn full_warning_takes_priority_over_early_cleanup_advice() {
        let mut capacity = ProjectCapacity::default();
        assert_eq!(warning(capacity), None);
        capacity.warning = true;
        assert!(warning(capacity).unwrap().contains("80%"));
        capacity.full = true;
        assert!(warning(capacity).unwrap().contains("重试恢复"));
    }
}
