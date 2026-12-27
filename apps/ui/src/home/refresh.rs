//! One background read per home window. Focus changes and edits supersede
//! outstanding work, including a read delayed by the host's message timeout.
use super::*;
use snapshot::{Reply, Revision};

const UNAVAILABLE: &str = "托盘暂时无响应";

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
    pub(super) fn refresh(&mut self, w: &Window, cx: &mut Context<Self>) {
        if let Some(owner) = handle(w) {
            self.read_settings(owner as usize, false, cx);
        }
    }

    pub(super) fn read_settings(&mut self, owner: usize, retry: bool, cx: &mut Context<Self>) {
        if !self.settings_sync.begin(self.recording.is_some()) {
            return;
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
                    home.keys = settings.keys;
                    cx.notify();
                }
                if reconnected {
                    if home.message == Some(UNAVAILABLE) {
                        home.message = None;
                        cx.notify();
                    }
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
