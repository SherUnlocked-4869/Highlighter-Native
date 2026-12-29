//! One background read per home window. Focus changes and edits supersede
//! outstanding work, including a read delayed by the host's message timeout.
use super::*;
use snapshot::{Reply, Revision};

pub(super) const UNAVAILABLE: &str = "托盘暂时无响应";
const PAUSED: &str = "游戏模式已开启，截图和快捷键已暂停。可在「启动与托盘」或托盘关闭。";
pub(super) const PAUSED_ACTION: &str = "请先在「启动与托盘」或托盘关闭游戏模式";

#[derive(Default)]
pub(super) struct SettingsSync {
    revision: Option<Revision>,
    running: bool,
    pending: bool,
    disconnected: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Ignore,
    Again,
    Retry,
    Offline,
    Apply,
}

impl SettingsSync {
    #[cfg(all(test, todo_view_tests))]
    pub(super) fn synthetic_reading(reading: bool) -> Self {
        Self { running: reading, ..Default::default() }
    }

    // A zero snapshot while waiting for the first reply is not an error.
    // Explicit action errors must still be visible even during a read.
    pub(super) fn status(&self, states: usize, message: Option<&'static str>) -> Option<&'static str> {
        message.or_else(|| {
            if (states == 0 || self.disconnected) && !self.reading() {
                Some(UNAVAILABLE)
            } else if states & 128 != 0 {
                Some(PAUSED)
            } else {
                None
            }
        })
    }

    pub(super) fn disconnected(&self) -> bool {
        self.disconnected
    }

    pub(super) fn reading(&self) -> bool {
        self.running || self.pending
    }

    fn begin(&mut self, editing: bool) -> bool {
        if self.running {
            self.pending = true;
            return false;
        }
        self.running = !editing;
        self.running
    }

    pub(super) fn edited(&mut self) {
        // Even an edit followed by a revert can leave the host on the
        // previously cached revision while local fields have changed.
        self.revision = None;
        self.pending = self.running;
    }

    fn finish(&mut self, editing: bool, success: bool, retried: bool) -> Outcome {
        self.running = false;
        let superseded = std::mem::take(&mut self.pending);
        if editing {
            return Outcome::Ignore;
        }
        if superseded {
            return Outcome::Again;
        }
        if success {
            return Outcome::Apply;
        }
        self.disconnected = true;
        self.revision = None;
        if retried {
            Outcome::Offline
        } else {
            Outcome::Retry
        }
    }
}

struct Read {
    owner: usize,
    known: Option<Revision>,
    states: usize,
    clipboard: bool,
}

impl Read {
    fn run(self) -> Option<(Reply, Option<history::Counts>)> {
        let reply = snapshot::fetch(self.owner, self.known)?;
        let states = match &reply {
            Reply::Changed(_, settings) => settings.states,
            Reply::Unchanged => self.states,
        };
        let counts = self
            .clipboard
            .then(|| history::Counts::read(self.owner, states));
        Some((reply, counts))
    }
}

impl Home {
    // An unconfirmed bit is not "off". Give the first real switch a fresh
    // thumb so loading an enabled setting doesn't look like a user action.
    pub(super) fn pending_switch(&self, name: &'static str) -> Stateful<Div> {
        let status = tr(if self.settings_sync.reading() { "读取中…" } else { "读取失败" });
        div().id(name).role(Role::Status).aria_label(format!("{} · {status}", tr(name)))
            .debug_selector(move || format!("pending-{name}"))
            .flex_none().w(px(44.)).h(px(28.)).flex().items_center().justify_center()
            .child(div().w(px(24.)).h(px(4.)).rounded_full().bg(gpui::rgb(general::colors().outline)))
    }

    pub(super) fn status_banner(&self, message: &'static str, cx: &Context<Self>) -> Div {
        use platform_win::locale::pick;
        let retry = message == UNAVAILABLE || (self.states == 0 && self.settings_sync.disconnected());
        let paused = matches!(message, PAUSED | PAUSED_ACTION);
        let busy = self.settings_sync.reading() || self.recording.is_some();
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .mx(px(16.))
            .px(px(12.))
            .py(px(6.))
            .rounded(general::edge(6.))
            .bg(rgb(0xe3edf9))
            .child(
                div().id("home-status").role(Role::Status).flex_1().min_w_0()
                    .child(platform_win::locale::tr_error(message)),
            )
            .when(retry, |d| {
                let label = if self.settings_sync.reading() {
                    tr("读取中…")
                } else {
                    pick("重新读取状态", "Refresh status", "重新讀取狀態")
                };
                d.child(action_button("retry-host", label.into(), false, !busy)
                    .flex_none().when(!busy, |button| button.on_click(cx.listener(|this, _, w, cx| {
                        // Never replay an action that may already have succeeded.
                        this.refresh(w, cx);
                        cx.notify();
                    }))))
            })
            .when(!retry && paused && self.page != STARTUP_PAGE, |d| {
                d.child(control("open-game-settings", "启动与托盘", false).flex_none()
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.open_hit(STARTUP_PAGE, 0, "游戏模式", w, cx);
                    })))
            })
    }

    pub(super) fn refresh(&mut self, w: &Window, cx: &mut Context<Self>) {
        if let Some(owner) = handle(w) {
            self.read_settings(owner as usize, false, cx);
        }
    }

    pub(super) fn read_settings(&mut self, owner: usize, retry: bool, cx: &mut Context<Self>) {
        if !self.settings_sync.begin(self.recording.is_some()) {
            return;
        }
        // An older in-flight read must not erase a newer command failure.
        let recover_notice = self.message == Some(UNAVAILABLE);
        if recover_notice {
            cx.notify();
        }
        let read = Read {
            owner,
            known: self.settings_sync.revision,
            states: self.states,
            clipboard: self.page == 2,
        };
        cx.spawn(async move |home, cx| {
            if retry {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(400))
                    .await;
                // Do not touch a closed window or sample suspended shortcuts.
                if !home
                    .update(cx, |home, cx| {
                        if home.recording.is_none() && !home.settings_sync.pending {
                            return true;
                        }
                        home.settings_sync.running = false;
                        home.settings_sync.pending = false;
                        home.read_settings(owner, false, cx);
                        false
                    })
                    .unwrap_or(false)
                {
                    return;
                }
            }
            let result = cx.background_spawn(async move { read.run() }).await;
            let _ = home.update(cx, |home, cx| {
                match home
                    .settings_sync
                    .finish(home.recording.is_some(), result.is_some(), retry)
                {
                    Outcome::Ignore => return,
                    Outcome::Again => return home.read_settings(owner, false, cx),
                    Outcome::Retry => return home.read_settings(owner, true, cx),
                    Outcome::Offline => {
                        if home.message.is_none() {
                            home.message = Some(UNAVAILABLE);
                        }
                        cx.notify();
                        return;
                    }
                    Outcome::Apply => {}
                }
                let Some((reply, counts)) = result else {
                    return;
                };
                let mut reconnected = std::mem::take(&mut home.settings_sync.disconnected);
                if let Reply::Changed(revision, settings) = reply {
                    reconnected |= home
                        .settings_sync
                        .revision
                        .is_some_and(|old| !old.same_host(revision));
                    home.settings_sync.revision = Some(revision);
                    home.states = settings.states;
                    home.toolbar = settings.toolbar;
                    for (i, &key) in settings.keys.iter().enumerate() {
                        if home.keys[i] as u32 != key as u32 {
                            home.key_labels[i] = chord(key as u32).into();
                        }
                    }
                    if home.keys != settings.keys {
                        home.keys = settings.keys;
                        if !home.search_query.is_empty() {
                            home.refresh_hits(true);
                        }
                    }
                    cx.notify();
                }
                if recover_notice && home.message == Some(UNAVAILABLE) {
                    home.message = None;
                    cx.notify();
                }
                if reconnected {
                    home.capture_form.ocr.refresh_runtime(owner, cx);
                    if home.page == 11
                        && let Some(video) = &home.video_page
                    {
                        video.update(cx, |video, cx| video.request_status(cx));
                    } else if home.shows_recording() {
                        home.sync_quick_recording(owner, None, cx);
                    }
                }
                if home.page == 2
                    && let Some(counts) = counts
                {
                    counts.apply(home);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_load_and_automatic_retry_do_not_flash_an_offline_banner() {
        let mut sync = SettingsSync::default();
        assert!(sync.begin(false));
        assert_eq!(sync.status(0, None), None);
        assert_eq!(sync.finish(false, false, false), Outcome::Retry);
        assert!(sync.begin(false));
        assert_eq!(sync.status(0, None), None);
        assert_eq!(sync.status(0, Some("error")), Some("error"));
        assert_eq!(sync.finish(false, false, true), Outcome::Offline);
        assert_eq!(sync.status(0, None), Some(UNAVAILABLE));
        assert!(sync.begin(false));
        assert_eq!(sync.status(0, Some(UNAVAILABLE)), Some(UNAVAILABLE));
        assert_eq!(sync.finish(false, true, true), Outcome::Apply);
    }

    #[test]
    fn action_feedback_takes_precedence_over_game_mode_and_connection_hints() {
        let sync = SettingsSync::default();
        assert_eq!(sync.status(64, None), None);
        assert_eq!(sync.status(64 | 128, None), Some(PAUSED));
        assert_eq!(sync.status(64 | 128, Some(PAUSED_ACTION)), Some(PAUSED_ACTION));
        assert_eq!(sync.status(0, Some("error")), Some("error"));
    }

    #[test]
    fn focus_storm_coalesces_and_discards_slow_reply() {
        let mut sync = SettingsSync::default();
        assert!(sync.begin(false));
        for _ in 0..50 {
            assert!(!sync.begin(false));
        }
        assert_eq!(sync.finish(false, true, false), Outcome::Again);
        assert!(sync.begin(false));
        assert_eq!(sync.finish(false, true, false), Outcome::Apply);
        assert!(!sync.running);
    }

    #[test]
    fn local_changes_or_shortcut_capture_win_over_a_late_read() {
        let mut sync = SettingsSync::default();
        assert!(sync.begin(false));
        sync.edited();
        assert_eq!(sync.finish(false, true, false), Outcome::Again);
        assert!(sync.begin(false));
        sync.edited();
        assert_eq!(sync.finish(true, true, false), Outcome::Ignore);
        assert!(!sync.begin(true));
        assert!(sync.begin(false));
        assert_eq!(sync.finish(false, true, false), Outcome::Apply);
    }

    #[test]
    fn timeout_never_applies_defaults_and_only_retries_once() {
        let mut sync = SettingsSync::default();
        assert!(sync.begin(false));
        assert_eq!(sync.finish(false, false, false), Outcome::Retry);
        assert!(sync.begin(false));
        assert_eq!(sync.finish(false, false, true), Outcome::Offline);
        assert!(!sync.running);
        assert!(sync.disconnected);
        assert!(sync.begin(false));
        assert_eq!(sync.finish(false, true, false), Outcome::Apply);
    }
}
