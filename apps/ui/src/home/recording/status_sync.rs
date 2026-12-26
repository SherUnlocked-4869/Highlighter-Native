//! Host hints only invalidate the snapshot. A page keeps one read in flight
//! across navigation, and schedules a single wake-up only while work is active.
use super::*;

#[derive(Default)]
pub(super) struct StatusSync {
    reading: bool,
    queued: bool,
    suspended: bool,
    sending: bool,
    reply: Option<(usize, bool)>,
    pub(super) visit: u64,
    failures: u8,
    timer: Option<gpui::Task<()>>,
    pub(super) refresh_targets: bool,
    pub(super) open_requested: bool,
    pub(super) recovery_floor: usize,
    recovery_uncertain: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Completion {
    Apply,
    Refresh,
    Ignore,
}

impl StatusSync {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Page>) -> Self {
        cx.observe_window_visibility(w, |page, visibility, _, cx| {
            page.status_sync.suspended = !visibility.is_visible();
            page.status_sync.timer = None;
            if visibility.is_visible() {
                page.request_status(cx);
            }
        })
        .detach();
        Self {
            suspended: !w.is_visible(),
            ..Default::default()
        }
    }

    pub(super) fn hide(&mut self) {
        self.timer = None;
        self.queued = false;
        self.open_requested = false;
        self.reply = None;
        self.failures = 0;
        self.visit = self.visit.wrapping_add(1);
        // Dropping the GPUI waiter cannot interrupt a SendMessageTimeoutW
        // already in progress. Leave its slot occupied until it returns.
    }

    fn begin(&mut self, visible: bool) -> bool {
        self.timer = None;
        if !visible || self.suspended || self.sending {
            return false;
        }
        if self.reading {
            self.queued = true;
            return false;
        }
        self.reading = true;
        true
    }

    fn finish(&mut self, visible: bool) -> Completion {
        self.reading = false;
        let stale = std::mem::take(&mut self.queued);
        if !visible || self.suspended || self.sending {
            Completion::Ignore
        } else if stale {
            Completion::Refresh
        } else {
            Completion::Apply
        }
    }

    pub(super) fn command_pending(&self) -> bool {
        self.sending || self.reply.is_some()
    }

    fn begin_command(&mut self) -> Option<u64> {
        if self.command_pending() || self.suspended {
            return None;
        }
        self.sending = true;
        self.timer = None;
        Some(self.visit)
    }

    fn command_finished(&mut self, visit: u64, cmd: usize, accepted: bool) {
        self.sending = false;
        if cmd == RECORD_RECOVER {
            // The host retains its last result. A lost start reply is
            // insufficient evidence that the old result is ours.
            self.recovery_uncertain = !accepted;
        }
        if self.visit == visit {
            self.reply = Some((cmd, accepted));
        }
    }

    fn recovery_answer(&mut self, answer: usize) -> usize {
        if answer == host_recording::RECOVERY_BUSY {
            self.recovery_uncertain = false;
        }
        if self.recovery_uncertain { 0 } else { answer }
    }

    fn take_open_request(&mut self, status: &host_recording::Status, editor_busy: bool) -> bool {
        std::mem::take(&mut self.open_requested)
            && !editor_busy
            && matches!(
                status.phase,
                host_recording::PHASE_SAVED | host_recording::PHASE_PARTIAL
            )
            && status.error_code != host_recording::ERROR_INDEX
    }

    pub(super) fn timed_out(&self) -> bool {
        self.failures > 0
    }

    fn next_delay(&self, status: &host_recording::Status, recovering: bool) -> Option<Duration> {
        if self.suspended {
            return None;
        }
        // A lost host must not turn an idle workbench into an endless poller.
        // Activation, reconnection, a notification or a manual retry can wake it.
        if self.timed_out() {
            return match self.failures {
                1..=3 => Some(Duration::from_millis(500 << (self.failures - 1))),
                _ if status.active() || recovering => Some(Duration::from_secs(5)),
                _ => None,
            };
        }
        match status.phase {
            host_recording::PHASE_STARTING | host_recording::PHASE_STOPPING => {
                Some(Duration::from_millis(500))
            }
            host_recording::PHASE_PAUSED => Some(Duration::from_secs(2)),
            _ if status.active() || recovering => Some(Duration::from_secs(1)),
            _ => None,
        }
    }
}

struct Snapshot {
    status: host_recording::Status,
    recovery: usize,
    outputs: Option<Outputs>,
    targets: Option<(
        Vec<host_recording::MonitorInfo>,
        Vec<host_recording::MicrophoneInfo>,
    )>,
}

struct Outputs {
    pending: usize,
    last: Option<String>,
    published: Vec<String>,
}

impl Snapshot {
    fn host_status(
        request: impl Fn(usize) -> usize,
        recovering: bool,
    ) -> Option<(host_recording::Status, usize)> {
        // Read the recording status *after* a recovery completes. Never
        // interpret a timed-out recovery query as a terminal failure.
        let mut recovery = if recovering {
            request(RECORD_RECOVERY_STATUS)
        } else {
            0
        };
        if recovering && recovery == 0 {
            return None;
        }
        let packed = request(RECORD_STATUS);
        if packed == 0 {
            return None;
        }
        let status = host_recording::unpack(packed);
        if !status.active() && !recovering {
            recovery = request(RECORD_RECOVERY_STATUS);
            if recovery == 0 {
                return None;
            }
        }
        Some((status, recovery))
    }

    fn read(
        owner: usize,
        recovering: bool,
        settings: &RecordingSettings,
        refresh_targets: bool,
    ) -> Option<Self> {
        let (status, recovery) =
            Self::host_status(|cmd| Home::request_from(owner as HWND, cmd), recovering)?;
        let outputs = (!status.active() && recovery != host_recording::RECOVERY_BUSY).then(|| {
            let pending = host_recording::recovery_pending(settings);
            Outputs {
                pending,
                last: recording_settings::last_output(),
                // The last-output preference can point to an older recording
                // when its own write failed. Only receipts identify pending files.
                published: if pending == 0 {
                    Vec::new()
                } else {
                    host_recording::pending_published_outputs(settings)
                },
            }
        });
        let targets = (refresh_targets && !status.active())
            .then(|| (host_recording::monitors(), host_recording::microphones()));
        Some(Self {
            status,
            recovery,
            outputs,
            targets,
        })
    }
}

impl Page {
    pub(in crate::home) fn request_status(&mut self, cx: &mut Context<Self>) {
        if !self.status_sync.begin(self.visible) {
            return;
        }
        let owner = self.owner;
        let settings = self.settings.clone();
        let targets = self.status_sync.refresh_targets;
        let recovering = self.recovering;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(
                    async move { Snapshot::read(owner, recovering, &settings, targets) },
                )
                .await;
            let _ = this.update(cx, |this, cx| match this.status_sync.finish(this.visible) {
                Completion::Ignore => {}
                Completion::Refresh => this.request_status(cx),
                Completion::Apply => this.accept_status(result, cx),
            });
        })
        .detach();
    }

    pub(super) fn send_recording_command(&mut self, cmd: usize, cx: &mut Context<Self>) {
        self.send_with_scope(cmd, None, cx);
    }

    pub(super) fn send_application_request(
        &mut self,
        request: host_recording::WindowAudioRequest,
        cx: &mut Context<Self>,
    ) {
        let command = RECORD_START_WINDOW | (request.payload() << 8);
        self.send_with_scope(command, Some(request), cx);
    }

    fn send_with_scope(
        &mut self,
        cmd: usize,
        request: Option<host_recording::WindowAudioRequest>,
        cx: &mut Context<Self>,
    ) {
        if !self.visible || (!self.status_known && !matches!(cmd, RECORD_STOP | RECORD_SHOW_BAR)) {
            return;
        }
        let Some(visit) = self.status_sync.begin_command() else {
            return;
        };
        if cmd == RECORD_RECOVER {
            self.recovering = true;
            self.recovery_message = Some(tr("正在恢复录制，请稍候").to_owned());
        }
        self.message = None;
        let owner = self.owner;
        cx.spawn(async move |this, cx| {
            let accepted = cx
                .background_spawn(async move {
                    let reply = Home::request_from(owner as HWND, cmd);
                    drop(request);
                    reply != 0
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.status_sync.command_finished(visit, cmd, accepted);
                this.request_status(cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn accept_status(&mut self, snapshot: Option<Snapshot>, cx: &mut Context<Self>) {
        let reply = self.status_sync.reply.take();
        let mut redraw = true;
        if let Some(snapshot) = snapshot {
            // Paused recordings and lengthy recoveries usually have no new
            // information. Rearm their wake-up without repainting the page.
            redraw = !self.status_known
                || self.status != snapshot.status
                || self.recovering != (snapshot.recovery == host_recording::RECOVERY_BUSY)
                || reply.is_some()
                || snapshot.targets.is_some()
                || snapshot.outputs.is_some();
            self.status_sync.failures = 0;
            self.apply_snapshot(snapshot, cx);
            if let Some((cmd, false)) = reply
                && cmd != RECORD_RECOVER
                && self.message.is_none()
                && self.status.phase != host_recording::PHASE_ERROR
            {
                self.message = Some(
                    if cmd == RECORD_REGION {
                        "无法开始区域录制"
                    } else if self.status.active()
                        && matches!(cmd & 0xff, RECORD_START | RECORD_START_WINDOW)
                    {
                        "已有录制正在进行"
                    } else {
                        "录制状态不可用"
                    }
                    .to_owned(),
                );
            }
        } else {
            if !self.status_known && !self.status_sync.timed_out() && !self.status.active() {
                // Recorded projects remain accessible while the host is down.
                self.refresh_projects(cx);
            }
            self.status_known = false;
            self.status_sync.failures = self.status_sync.failures.saturating_add(1);
            if self.recovering {
                self.recovery_message = Some(tr("无法确认恢复结果，请稍后重试。").to_owned());
            }
        }
        if let Some(delay) = self.status_sync.next_delay(&self.status, self.recovering) {
            self.status_sync.timer = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(delay).await;
                let _ = this.update(cx, |this, cx| this.request_status(cx));
            }));
        }
        if redraw {
            cx.notify();
        }
    }

    fn apply_snapshot(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        let mut reload = !self.status_known || self.status.active() || snapshot.targets.is_some();
        self.status = snapshot.status;
        self.status_known = true;
        let answer = self.status_sync.recovery_answer(snapshot.recovery);
        if answer == host_recording::RECOVERY_BUSY {
            self.recovering = true;
            self.recovery_message = Some(tr("正在恢复录制，请稍候").to_owned());
        } else if self.recovering {
            self.recovery_finished(answer, snapshot.outputs.as_ref().map_or(0, |v| v.pending));
            reload = true;
        } else if let Some(outputs) = &snapshot.outputs {
            self.pending_recovery = outputs.pending.max(self.status_sync.recovery_floor);
        }
        if self.status.active() {
            self.published = Default::default();
            self.mic_check = None;
            self.mic_tick = None;
            self.window_task = None;
            self.open_after_refresh = None;
            self.status_sync.open_requested = false;
            self.probe_task = None;
            if let Some(p) = self.player.as_mut() {
                p.idle_cancel = None;
                p.idle_task = None;
                p.position_ms = player_position(p);
                p.playing = false;
                p.play_started = None;
                p.stop_preview(cx);
                p.loading = false;
            }
            return;
        }
        if let Some((monitors, microphones)) = snapshot.targets {
            self.status_sync.refresh_targets = false;
            self.monitors = monitors;
            self.microphones = microphones;
            if self.selected.is_empty()
                && let [first] = self.monitors.as_slice()
            {
                self.selected = first.id.clone();
            }
            if self.mode == "window" {
                self.refresh_windows(cx);
            }
        }
        if let Some(outputs) = snapshot.outputs {
            reload |= self.last_output != outputs.last;
            self.last_output = outputs.last;
            self.published.replace(outputs.published);
            if self.status_sync.take_open_request(
                &self.status,
                self.player.is_some() || self.probe_task.is_some(),
            ) {
                self.open_after_refresh = self.last_output.clone();
                reload = true;
            }
        }
        if reload {
            self.refresh_projects(cx);
        }
    }

    pub(super) fn try_open_last_take(&mut self, cx: &mut Context<Self>) {
        if self.open_after_refresh.is_none() {
            return;
        }
        // The async project callback holds the page entity. Re-enter it
        // after the update and only through the original, still-live window.
        let page = cx.weak_entity();
        let window = self.window;
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, w, cx| {
                let _ = page.update(cx, |this, cx| {
                    if (this.status_sync.suspended || !this.status_known)
                        && this.open_after_refresh.take().is_some()
                    {
                        this.status_sync.open_requested = true;
                        return;
                    }
                    if let Some(path) = this.open_after_refresh.take()
                        && this.visible
                        && this.status_known
                        && !this.status.active()
                        && this.player.is_none()
                        && this.probe_task.is_none()
                        && this.last_output.as_ref() == Some(&path)
                        && let Some(index) = this.projects.iter().position(|p| p.path == path)
                    {
                        this.player_open(index, false, w, cx);
                    }
                });
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use host_recording::{
        PHASE_PAUSED, PHASE_RECORDING, PHASE_SAVED, PHASE_STARTING, PHASE_STOPPING, RECOVERY_BUSY,
        RECOVERY_DONE, Status,
    };

    fn status(phase: u8) -> Status {
        Status {
            phase,
            ..Default::default()
        }
    }

    #[test]
    fn notifications_coalesce_across_leave_and_reopen_without_applying_old_data() {
        let mut sync = StatusSync::default();
        assert!(sync.begin(true));
        for _ in 0..50 {
            assert!(!sync.begin(true));
        }
        sync.open_requested = true;
        sync.hide();
        assert!(!sync.open_requested);
        assert!(!sync.begin(false));
        assert!(!sync.begin(true));
        assert_eq!(sync.finish(true), Completion::Refresh);
        assert!(sync.begin(true));
        assert_eq!(sync.finish(true), Completion::Apply);
        assert!(sync.begin(true));
        sync.hide();
        assert_eq!(sync.finish(false), Completion::Ignore);
    }

    #[test]
    fn suspended_window_discards_late_work_and_restores_once() {
        let mut sync = StatusSync::default();
        assert!(sync.begin(true));
        sync.suspended = true;
        assert!(!sync.begin(true));
        assert_eq!(sync.finish(true), Completion::Ignore);
        assert!(sync.next_delay(&status(PHASE_RECORDING), false).is_none());
        assert!(sync.next_delay(&idle_status(), true).is_none());
        sync.suspended = false;
        assert!(sync.begin(true));
        assert_eq!(sync.finish(true), Completion::Apply);
        assert_eq!(sync.next_delay(&idle_status(), false), None);
    }

    #[test]
    fn open_last_take_never_replaces_an_editor_or_reuses_an_unindexed_output() {
        let mut sync = StatusSync::default();
        let saved = status(PHASE_SAVED);
        sync.open_requested = true;
        assert!(!sync.take_open_request(&saved, true));
        assert!(!sync.take_open_request(&saved, false));
        sync.open_requested = true;
        let mut unindexed = status(PHASE_SAVED);
        unindexed.error_code = host_recording::ERROR_INDEX;
        assert!(!sync.take_open_request(&unindexed, false));
        sync.open_requested = true;
        assert!(sync.take_open_request(&saved, false));
        assert!(!sync.take_open_request(&saved, false));
    }

    #[test]
    fn missed_pause_resume_and_stop_hints_converge_without_idle_polling() {
        let mut sync = StatusSync::default();
        for phase in [
            PHASE_STARTING,
            PHASE_RECORDING,
            PHASE_PAUSED,
            PHASE_RECORDING,
            PHASE_STOPPING,
            PHASE_SAVED,
        ] {
            assert!(sync.begin(true));
            let (observed, _) = Snapshot::host_status(
                |cmd| match cmd {
                    RECORD_STATUS => host_recording::pack(&status(phase)),
                    RECORD_RECOVERY_STATUS if phase == PHASE_SAVED => RECOVERY_DONE,
                    _ => panic!("unexpected request"),
                },
                false,
            )
            .unwrap();
            assert_eq!(sync.finish(true), Completion::Apply);
            assert_eq!(observed.phase, phase);
            assert_eq!(
                sync.next_delay(&observed, false).is_some(),
                phase != PHASE_SAVED
            );
        }
    }

    #[test]
    fn command_suppresses_duplicates_through_acknowledgment_and_rejects_stale_reads() {
        let mut sync = StatusSync::default();
        assert!(sync.begin(true));
        let visit = sync.begin_command().unwrap();
        assert!(!sync.begin(true));
        assert_eq!(sync.begin_command(), None);
        assert_eq!(sync.finish(true), Completion::Ignore);
        sync.command_finished(visit, RECORD_PAUSE, true);
        assert_eq!(sync.begin_command(), None);
        assert!(sync.begin(true));
        assert_eq!(sync.finish(true), Completion::Apply);
        assert_eq!(sync.reply.take(), Some((RECORD_PAUSE, true)));
        let visit = sync.begin_command().unwrap();
        sync.hide();
        assert_eq!(sync.begin_command(), None);
        sync.command_finished(visit, RECORD_RESUME, false);
        assert!(sync.reply.is_none());
        assert!(sync.begin(true));
    }

    #[test]
    fn recovery_completion_precedes_status_and_preserves_each_result() {
        let partial = RECOVERY_DONE | (4 << 8) | (3 << 16) | (2 << 24) | (1 << 32);
        for result in [
            RECOVERY_BUSY,
            RECOVERY_DONE,
            partial,
            3, /* recovery failed */
        ] {
            let requests = RefCell::new(Vec::new());
            let (observed, answer) = Snapshot::host_status(
                |cmd| {
                    requests.borrow_mut().push(cmd);
                    if cmd == RECORD_RECOVERY_STATUS {
                        result
                    } else {
                        host_recording::pack(&idle_status())
                    }
                },
                true,
            )
            .unwrap();
            assert_eq!(
                requests.into_inner(),
                [RECORD_RECOVERY_STATUS, RECORD_STATUS]
            );
            assert_eq!(answer, result);
            assert_eq!(
                StatusSync::default()
                    .next_delay(&observed, answer == RECOVERY_BUSY)
                    .is_some(),
                result == RECOVERY_BUSY
            );
        }
    }

    #[test]
    fn timeout_does_not_consume_a_previous_recovery_or_report_success() {
        let mut sync = StatusSync::default();
        let visit = sync.begin_command().unwrap();
        sync.command_finished(visit, RECORD_RECOVER, false);
        assert_eq!(sync.recovery_answer(RECOVERY_DONE), 0);
        assert!(Snapshot::host_status(|_| 0, true).is_none());
        assert!(
            Snapshot::host_status(
                |cmd| if cmd == RECORD_STATUS {
                    0
                } else {
                    RECOVERY_DONE
                },
                true
            )
            .is_none()
        );
        assert_eq!(sync.recovery_answer(RECOVERY_BUSY), RECOVERY_BUSY);
        assert_eq!(sync.recovery_answer(RECOVERY_DONE), RECOVERY_DONE);
        for failure in 1..=4 {
            sync.failures = failure;
            assert_eq!(
                sync.next_delay(&idle_status(), false).is_some(),
                failure <= 3
            );
            assert!(sync.next_delay(&idle_status(), true).is_some());
        }
        assert!(sync.begin(true));
        assert_eq!(sync.finish(true), Completion::Apply);
    }
}
