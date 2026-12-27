//! Project writes and disk reads never run in event handlers. The underlying
//! store lock remains authoritative across applications and recovery.
use super::*;
use host_recording::{Project, ProjectEdit, ProjectTarget};
use std::collections::HashSet;

const MAX_JOBS: usize = 4;

// Recovery may repair the audio or replace an interrupted take while the
// background worker is reading the edit history and probing the source.
pub(super) fn can_open(item: &Project, loaded: &Project) -> bool {
    !item.missing
        && !item.removed
        && !loaded.removed
        && item.same_edit_version(loaded)
        && item.system_track == loaded.system_track
        && item.microphone_track == loaded.microphone_track
        && item.captured_tracks == loaded.captured_tracks
}

#[derive(Default)]
pub(super) struct ProjectJobs {
    active: HashSet<String>,
    deleting: HashSet<String>,
    directory: bool,
    deletion_errors: HashMap<String, (ProjectTarget, bool, String)>,
    epoch: u64,
    repeat_refresh: bool,
    pub notes: HashMap<String, String>,
}

impl ProjectJobs {
    pub fn idle(&self) -> bool {
        self.active.is_empty()
    }

    pub fn busy(&self, id: &str) -> bool {
        self.active.contains(id)
    }

    pub fn deletion_error(&self, project: &Project) -> Option<&String> {
        self.deletion_errors
            .get(&project.id)
            .filter(|(target, _, _)| target.matches(project))
            .map(|(_, _, error)| error)
    }

    fn begin(&mut self, id: &str) -> Option<u64> {
        if self.active.len() == MAX_JOBS || !self.active.insert(id.to_owned()) {
            return None;
        }
        self.notes.remove(id);
        Some(self.epoch)
    }

    fn finish(&mut self, id: &str, epoch: u64) -> bool {
        self.deleting.remove(id);
        self.active.remove(id) && epoch == self.epoch
    }

    pub fn invalidate(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.repeat_refresh = false;
        self.notes.clear();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AfterSave {
    Close,
    Export(bool),
}

#[derive(Default)]
pub(super) struct Draft {
    baseline: Option<String>,
    revision: u64,
    pub dirty: Option<Instant>,
    pub error: Option<&'static str>,
    pub saved: bool,
    pub saving: bool,
    pub blocked: bool,
    after: Option<AfterSave>,
}

impl Draft {
    pub fn new(project: &Project) -> Self {
        Self {
            baseline: project.latest_plan().map(|e| e.id.clone()),
            ..Default::default()
        }
    }

    pub fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.dirty = Some(Instant::now());
        self.error = None;
        self.after = None;
        self.blocked = false;
    }

    pub(super) fn revision(&self) -> u64 {
        self.revision
    }

    pub(super) fn pending(&self) -> bool {
        self.dirty.is_some() || self.saving || self.error.is_some()
    }

    fn start(&mut self) -> Option<u64> {
        if self.saving || self.dirty.is_none() {
            return None;
        }
        self.error = None;
        self.saving = true;
        Some(self.revision)
    }

    fn finish(
        &mut self,
        revision: u64,
        result: Result<&ProjectEdit, &'static str>,
    ) -> Option<AfterSave> {
        self.saving = false;
        match result {
            Ok(edit) => {
                // A second change during I/O still needs saving against the
                // new baseline. Never dismiss it with the first completion.
                self.saved = true;
                self.baseline = Some(edit.id.clone());
                if self.revision == revision {
                    self.dirty = None;
                    self.blocked = false;
                    return self.after.take();
                }
            }
            Err(error) if revision == self.revision => {
                self.error = Some(error);
                self.after = None;
            }
            Err(_) => {}
        }
        None
    }
}

impl Page {
    pub(super) fn refresh_projects(&mut self, cx: &mut Context<Self>) {
        if !self.visible {
            return;
        }
        if self.project_refresh_task.is_some() {
            self.jobs.repeat_refresh = true;
            return;
        }
        let settings = self.settings.clone();
        let epoch = self.jobs.epoch;
        let target = self.player.as_ref().map(|p| p.target.clone());
        self.project_refresh_task = Some(cx.spawn(async move |this, cx| {
            let projects = cx
                .background_spawn(async move {
                    let (items, capacity) = host_recording::list_projects_with_capacity(&settings)?;
                    let split = target.and_then(|t| {
                        items
                            .iter()
                            .find(|p| t.matches(p))
                            .map(|p| (t, p.split_available()))
                    });
                    Ok::<_, &'static str>((items, capacity, split))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.project_refresh_task = None;
                if !this.visible {
                    return;
                }
                if std::mem::take(&mut this.jobs.repeat_refresh) || epoch != this.jobs.epoch {
                    this.refresh_projects(cx);
                    return;
                }
                match projects {
                    Ok((mut items, capacity, split)) => {
                        if let Some(p) = &mut this.player
                            && let Some(fresh) =
                                items.iter_mut().find(|item| p.target.matches(item))
                        {
                            if audio::needs_probe(fresh)
                                && let Some(old) =
                                    this.projects.iter().find(|item| p.target.matches(item))
                                && old.duration_ms > 0
                            {
                                fresh.duration_ms = old.duration_ms;
                                audio::apply_probe(fresh, old.tracks.clone());
                            }
                            if let Some((target, available)) = split
                                && target == p.target
                            {
                                // A3 may repair WAV paths. Retain the current edit and all mutes.
                                p.audio.reload(fresh, available);
                            }
                        }
                        this.jobs.deletion_errors.retain(|_, (target, _, _)| {
                            items.iter().any(|item| target.matches(item))
                        });
                        this.library.capacity = Some(capacity);
                        this.projects = items;
                        this.try_open_last_take(cx);
                    }
                    Err(message) => {
                        this.library.capacity = None;
                        this.open_after_refresh = None;
                        this.message = Some(message.to_owned());
                    }
                }
                cx.notify();
            });
        }));
    }

    fn project_job<T: Send + 'static>(
        &mut self,
        target: ProjectTarget,
        run: impl FnOnce(&ProjectTarget) -> Result<T, &'static str> + Send + 'static,
        done: impl FnOnce(&mut Self, &ProjectTarget, Result<T, &'static str>, &mut Context<Self>)
        + 'static,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.visible || self.exporting() || self.library.running || self.probing(&target.id) {
            return false;
        }
        let Some(epoch) = self.jobs.begin(&target.id) else {
            if !self.jobs.busy(&target.id) {
                self.message = Some("录制项目记录正忙，请稍后再试".into());
                cx.notify();
            }
            return false;
        };
        cx.spawn(async move |this, cx| {
            let (target, result) = cx
                .background_spawn(async move {
                    let result = run(&target);
                    (target, result)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let current = this.jobs.finish(&target.id, epoch);
                if !this.visible {
                    return;
                }
                if !current {
                    // The previous page may have committed. Reload from the
                    // store without applying its response to the new editor.
                    this.refresh_projects(cx);
                } else if this.projects.iter().any(|p| target.matches(p))
                    || this.player.as_ref().is_some_and(|p| p.target == target)
                {
                    done(this, &target, result, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        true
    }

    pub(super) fn player_save_edit(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &mut self.player else {
            return;
        };
        if !self.visible
            || p.exporting
            || self.jobs.busy(&p.target.id)
            || self.jobs.active.len() == MAX_JOBS
        {
            return;
        }
        let Some(revision) = p.draft.start() else {
            return;
        };
        let target = p.target.clone();
        let duration = p.duration_ms;
        let plan = p.plan();
        let baseline = p.draft.baseline.clone();
        let replace = p.draft.saved;
        self.project_job(
            target,
            move |target| {
                host_recording::save_project_edit_plan(
                    target,
                    duration,
                    &plan,
                    baseline.as_deref(),
                    replace,
                )
            },
            move |this, target, result, cx| {
                let Some(p) = this.player.as_mut().filter(|p| p.target == *target) else {
                    return;
                };
                let after = p.draft.finish(revision, result.as_ref().map_err(|e| *e));
                if result.is_ok() {
                    // The list never holds edits. Coalesce successful saves into
                    // one metadata refresh on close, unless a read is in flight.
                    if this.project_refresh_task.is_some() {
                        this.jobs.repeat_refresh = true;
                    }
                } else {
                    this.scroll.set_offset(gpui::point(px(0.), px(0.)));
                }
                match after {
                    Some(AfterSave::Close) => this.player_close(cx),
                    Some(AfterSave::Export(confirmed)) => this.player_start_export(confirmed, cx),
                    None if p.draft.after.is_some() => this.player_save_edit(cx),
                    None => {}
                }
            },
            cx,
        );
    }

    pub(super) fn defer_save(&mut self, action: AfterSave, cx: &mut Context<Self>) -> bool {
        let Some(p) = &mut self.player else {
            return false;
        };
        if p.exporting {
            self.message = Some("请等待导出完成或先取消导出".into());
        } else if self.jobs.busy(&p.target.id) && !p.draft.saving {
            self.message = Some("录制项目记录正忙，请稍后再试".into());
        } else if p.draft.pending() {
            if p.draft.error.is_none() {
                p.draft.after = Some(action);
                self.player_save_edit(cx);
            } else {
                p.draft.blocked = true;
            }
        } else {
            return false;
        }
        self.scroll.set_offset(gpui::point(px(0.), px(0.)));
        cx.notify();
        true
    }

    pub(in crate::home) fn project_write_pending(&self) -> bool {
        self.library.running || !self.jobs.deleting.is_empty()
    }

    pub(in crate::home) fn can_leave(&mut self, cx: &mut Context<Self>) -> bool {
        if self.end_steps(false, cx) {
            return false;
        }
        if self.project_write_pending() {
            self.message = Some(
                if self.library.running {
                    library::WAIT
                } else {
                    "正在删除素材，请等待删除结果后再离开。"
                }
                .into(),
            );
            self.scroll.set_offset(gpui::point(px(0.), px(0.)));
            cx.notify();
            return false;
        }
        let Some(p) = &mut self.player else {
            return true;
        };
        if !p.exporting && !p.draft.pending() && !self.jobs.busy(&p.target.id) {
            return true;
        }
        if p.draft.pending() {
            p.draft.blocked = true;
            if p.draft.error.is_none() {
                self.player_save_edit(cx);
            }
        } else {
            self.message = Some(
                if p.exporting {
                    "请等待导出完成或先取消导出"
                } else {
                    "录制项目记录正忙，请稍后再试"
                }
                .into(),
            );
        }
        self.scroll.set_offset(gpui::point(px(0.), px(0.)));
        cx.notify();
        false
    }

    pub(in crate::home) fn player_close(&mut self, cx: &mut Context<Self>) {
        if self.end_steps(false, cx) || self.defer_save(AfterSave::Close, cx) {
            return;
        }
        if let Some(mut p) = self.player.take() {
            p.stop_preview(cx);
            p.clear_image(cx);
            if p.draft.saved || p.export_task.is_some() {
                self.refresh_projects(cx);
            }
        }
        self.player_tick = None;
        self.message = None;
        self.rename = None;
        cx.emit(EditorChanged);
        self.hit = Some(search::Highlight::new("录制项目", Some(&self.scroll), cx));
        cx.notify();
    }

    pub(super) fn discard_draft(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &mut self.player else {
            return;
        };
        if p.draft.error.is_none() || p.draft.saving || p.exporting || self.jobs.busy(&p.target.id)
        {
            return;
        }
        p.draft = Draft::default();
        self.player_close(cx);
        self.refresh_projects(cx);
    }

    pub(super) fn save_rename(&mut self, cx: &mut Context<Self>) {
        let Some((target, field)) = &self.rename else {
            return;
        };
        if field.read(cx).composing() || self.jobs.busy(&target.id) {
            return;
        }
        if !self.projects.iter().any(|p| target.matches(p)) {
            self.message = Some("项目已变更，请重新打开后编辑".into());
            cx.notify();
            return;
        }
        let input = field.clone();
        let name = field.read(cx).query().trim().to_owned();
        self.project_job(
            target.clone(),
            move |target| {
                host_recording::rename_project(target, &name)?;
                Ok(name)
            },
            move |this, target, result, cx| {
                let current = this.rename.as_ref().is_some_and(|(_, f)| f == &input);
                match result {
                    Ok(name) => {
                        if let Some(p) = &mut this.player
                            && p.target == *target
                        {
                            p.name.clone_from(&name);
                        }
                        if let Some(p) = this.projects.iter_mut().find(|p| target.matches(p)) {
                            p.name.clone_from(&name);
                        }
                        if current
                            && input.read(cx).query().trim() == name
                            && !input.read(cx).composing()
                        {
                            this.rename = None;
                        }
                        this.refresh_projects(cx);
                    }
                    Err(e) if current => this.project_error(target, e),
                    _ => {}
                }
            },
            cx,
        );
    }

    fn project_error(&mut self, target: &ProjectTarget, message: &str) {
        if self.player.as_ref().is_some_and(|p| p.target == *target) {
            self.message = Some(message.into());
        } else {
            self.jobs
                .notes
                .insert(target.id.clone(), tr(message).to_owned());
        }
    }

    pub(super) fn reveal_project(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(project) = self.projects.get(index) else {
            return;
        };
        self.open_file(project.target(), project.path.clone(), true, cx);
    }

    pub(super) fn open_file(
        &mut self,
        target: ProjectTarget,
        path: String,
        reveal: bool,
        cx: &mut Context<Self>,
    ) {
        self.project_job(
            target,
            move |_| {
                if reveal {
                    highlighter_host::local_search::reveal_path(&path)
                } else {
                    highlighter_host::local_search::open_path(&path)
                }
            },
            |this, target, result, _| {
                if let Err(e) = result {
                    this.project_error(target, e);
                }
            },
            cx,
        );
    }

    pub(super) fn open_directory(&mut self, cx: &mut Context<Self>) {
        let settings = self.settings.clone();
        self.explorer_job(move || host_recording::open_output_dir(&settings), cx);
    }

    pub(super) fn reveal_saved_path(&mut self, path: String, cx: &mut Context<Self>) {
        self.explorer_job(
            move || highlighter_host::local_search::reveal_path(&path),
            cx,
        );
    }

    fn explorer_job(
        &mut self,
        run: impl FnOnce() -> Result<(), &'static str> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.jobs.directory {
            return;
        }
        self.jobs.directory = true;
        let epoch = self.jobs.epoch;
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { run() }).await;
            let _ = this.update(cx, |this, cx| {
                this.jobs.directory = false;
                if this.visible
                    && this.jobs.epoch == epoch
                    && this.player.is_none()
                    && let Err(error) = result
                {
                    this.message = Some(error.into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn set_project_removed(
        &mut self,
        index: usize,
        removed: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.projects.get(index) else {
            return;
        };
        if self.player.is_some() || project.removed == removed {
            return;
        }
        self.confirm_delete = None;
        self.library.confirm = None;
        self.project_job(
            project.target(),
            move |target| host_recording::set_project_removed(target, removed),
            move |this, target, result, cx| match result {
                Ok(()) => {
                    if let Some(p) = this.projects.iter_mut().find(|p| target.matches(p)) {
                        p.removed = removed;
                    }
                    this.refresh_projects(cx);
                }
                Err(e) => this.project_error(target, e),
            },
            cx,
        );
    }

    pub(super) fn delete_project(&mut self, index: usize, confirmed: bool, cx: &mut Context<Self>) {
        let Some(project) = self.projects.get(index) else {
            return;
        };
        if self.player.is_some() || self.jobs.busy(&project.id) {
            return;
        }
        let target = project.target();
        let tracks = [
            project.system_track.clone(),
            project.microphone_track.clone(),
        ];
        let missing = project.missing
            || self
                .jobs
                .deletion_errors
                .get(&project.id)
                .is_some_and(|(old, removed, _)| old == &target && *removed);
        if !confirmed {
            self.library.confirm = None;
            self.confirm_delete = Some((target, tracks, missing));
            cx.notify();
            return;
        }
        if self.confirm_delete.take() != Some((target.clone(), tracks.clone(), missing)) {
            self.project_error(&target, "项目已变更，请重新打开后编辑");
            cx.notify();
            return;
        }
        let id = target.id.clone();
        if self.project_job(
            target,
            move |target| host_recording::delete_project_media(target, missing, &tracks),
            |this, target, result, cx| {
                if !this.project_write_pending()
                    && this.message.as_deref() == Some("正在删除素材，请等待删除结果后再离开。")
                {
                    this.message = None;
                }
                match result {
                    Err(e) => this.project_error(target, e),
                    Ok(report) => {
                        this.jobs.deletion_errors.remove(&target.id);
                        let complete = report.remaining.is_empty();
                        if let Some(p) = this.projects.iter_mut().find(|p| target.matches(p)) {
                            p.missing = report.video_removed;
                            if complete && report.index_error.is_none() {
                                p.removed = true;
                            }
                        }
                        if let Some(reason) = report.index_error {
                            this.jobs.deletion_errors.insert(
                                target.id.clone(),
                                (
                                    target.clone(),
                                    report.video_removed,
                                    format!(
                                        "{} · {}",
                                        tr("素材已删除，项目记录更新失败"),
                                        tr(reason)
                                    ),
                                ),
                            );
                        } else if !complete {
                            let files = report
                                .remaining
                                .iter()
                                .map(|(kind, path)| format!("{} · {}", tr(kind), path))
                                .collect::<Vec<_>>()
                                .join("\n");
                            this.jobs.deletion_errors.insert(
                                target.id.clone(),
                                (
                                    target.clone(),
                                    report.video_removed,
                                    format!("{}\n{files}", tr("未删除以下素材，请检查文件后重试")),
                                ),
                            );
                        } else {
                            this.message = None;
                            this.recovery_message = Some(tr("已删除录制素材").to_owned());
                        }
                        this.request_status(cx);
                        this.refresh_projects(cx);
                    }
                }
            },
            cx,
        ) {
            self.jobs.deleting.insert(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(id: &str) -> ProjectEdit {
        ProjectEdit {
            id: id.into(),
            created_at: 1,
            kind: "trim-audio".into(),
            note: String::new(),
            data: String::new(),
        }
    }

    #[test]
    fn late_player_load_rejects_replaced_media_tracks_or_edit_version() {
        let item = Project {
            id: "A".into(),
            session_id: "take".into(),
            path: "a.mp4".into(),
            edits: vec![edit("draft")],
            ..Default::default()
        };
        let mut loaded = item.clone();
        loaded.name = "renamed".into();
        loaded.duration_ms = 550;
        assert!(can_open(&item, &loaded));
        loaded.edits[0] = edit("other");
        assert!(!can_open(&item, &loaded));
        loaded = item.clone();
        loaded.microphone_track = "repaired.wav".into();
        assert!(!can_open(&item, &loaded));
        loaded = item.clone();
        loaded.session_id = "other".into();
        assert!(!can_open(&item, &loaded));
        loaded = item.clone();
        loaded.removed = true;
        assert!(!can_open(&item, &loaded));
        assert!(!can_open(&loaded, &item));
    }

    #[test]
    fn same_project_is_serial_and_old_page_cannot_accept_its_result() {
        let mut jobs = ProjectJobs::default();
        let first = jobs.begin("a").unwrap();
        for _ in 0..50 {
            assert_eq!(jobs.begin("a"), None);
        }
        for id in ["b", "c", "d"] {
            assert!(jobs.begin(id).is_some());
        }
        assert_eq!(jobs.begin("e"), None);
        jobs.invalidate();
        assert!(jobs.busy("a"));
        assert!(!jobs.finish("a", first));
        let current = jobs.begin("a").unwrap();
        assert_ne!(current, first);
        assert!(jobs.finish("a", current));
    }

    #[test]
    fn failure_preserves_draft_and_blocks_exit_until_explicit_retry() {
        let mut draft = Draft::new(&Project {
            edits: vec![edit("base")],
            ..Default::default()
        });
        draft.changed();
        let version = draft.start().unwrap();
        draft.after = Some(AfterSave::Close);
        assert!(draft.pending());
        assert_eq!(draft.start(), None);
        assert_eq!(draft.finish(version, Err("busy")), None);
        assert_eq!(draft.baseline.as_deref(), Some("base"));
        assert!(draft.pending() && draft.dirty.is_some() && !draft.saving);
        assert_eq!(draft.error, Some("busy"));
        assert_eq!(draft.start(), Some(version));
        assert_eq!(draft.finish(version, Ok(&edit("retry"))), None);
        assert!(!draft.pending());
        assert_eq!(draft.baseline.as_deref(), Some("retry"));
    }

    #[test]
    fn newer_change_cancels_old_close_but_advances_committed_baseline() {
        let mut draft = Draft::default();
        draft.changed();
        let first = draft.start().unwrap();
        draft.after = Some(AfterSave::Close);
        draft.changed();
        assert_eq!(draft.finish(first, Ok(&edit("older"))), None);
        assert!(draft.pending());
        assert_eq!(draft.baseline.as_deref(), Some("older"));
        let next = draft.start().unwrap();
        draft.after = Some(AfterSave::Export(false));
        draft.changed();
        assert_eq!(draft.finish(next, Err("outdated")), None);
        assert!(draft.pending() && draft.error.is_none());
        let latest = draft.start().unwrap();
        draft.after = Some(AfterSave::Close);
        assert_eq!(
            draft.finish(latest, Ok(&edit("last"))),
            Some(AfterSave::Close)
        );
        assert!(!draft.pending());
    }

    #[test]
    fn partial_delete_receipt_survives_navigation_but_is_bound_to_the_source() {
        let mut jobs = ProjectJobs::default();
        let mut project = Project {
            id: "a".into(),
            path: "source".into(),
            ..Default::default()
        };
        let epoch = jobs.begin("a").unwrap();
        jobs.deleting.insert("a".into());
        assert!(jobs.finish("a", epoch));
        assert!(jobs.deleting.is_empty());
        jobs.deletion_errors
            .insert("a".into(), (project.target(), true, "mic.wav".into()));
        jobs.invalidate();
        assert_eq!(jobs.deletion_error(&project).unwrap(), "mic.wav");
        project.path = "recovered".into();
        assert!(jobs.deletion_error(&project).is_none());
    }
}
