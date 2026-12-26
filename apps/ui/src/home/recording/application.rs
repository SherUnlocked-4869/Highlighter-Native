//! Explicit window-audio scope. A consent is valid for this take, target and
//! microphone choice only. Leaving the page drops any outstanding prompt.
use super::*;

// A settings search may bring the user to the prerequisite, but never
// changes mode or enables a playback source on the user's behalf.
pub(super) fn search_target(mode: &str, playback: bool) -> (&'static str, Option<&'static str>) {
    if mode != "window" {
        ("窗口录制", Some("请先选择窗口录制，并开启播放声音。"))
    } else if !playback {
        // Shared anchor for the playback switch in all three modes.
        ("系统声音", Some("请先开启播放声音。"))
    } else {
        ("仅录目标应用声音", None)
    }
}

fn caption(text: &str) -> String {
    text.chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(*c,
                    '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{2028}' | '\u{2029}'
                )
        })
        .take(100)
        .collect()
}

impl Page {
    pub(super) fn application_audio(&self) -> bool {
        if self.status.active() {
            self.status.application_audio
        } else {
            self.mode == "window" && self.settings.application_audio()
        }
    }

    pub(super) fn application_option(&self, cx: &mut Context<Self>) -> Div {
        self.spot("仅录目标应用声音", toolbar::entry(false))
            .child(icon("\u{e8b7}"))
            .child(general::label(
                "仅录目标应用声音",
                "包含目标窗口所属进程及其子进程，可能录入同一应用的其他窗口或标签页。麦克风单独设置。",
            ))
            .child(
                switch("record-application-audio", "仅录目标应用声音", self.settings.audio_window_only)
                    .tab_index(0)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.require_idle(cx) {
                            return;
                        }
                        let mut next = this.settings.clone();
                        next.audio_window_only = !next.audio_window_only;
                        this.save_settings(next, cx);
                    })),
            )
    }

    pub(super) fn confirm_application(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(window) = self
            .windows
            .iter()
            .find(|v| v.handle == self.selected_window && v.application_available())
            .cloned()
        else {
            self.message = Some("无法核验目标应用，请刷新窗口列表后重选。未改录系统声音。".into());
            cx.notify();
            return;
        };
        let settings = self.settings.clone();
        let mic = if settings.audio_microphone {
            let id = settings.audio_microphone_device_id.trim();
            let name = if id.is_empty() {
                tr("默认输入设备").to_owned()
            } else {
                self.microphones
                    .iter()
                    .find(|v| v.id == id)
                    .map(|v| caption(&v.name))
                    .unwrap_or_else(|| tr("已选设备不可用").to_owned())
            };
            format!("{} · {name}", tr("麦克风"))
        } else {
            tr("麦克风已关闭").to_owned()
        };
        let detail = format!(
            "{} (PID {})\n{}\n{}\n\n{}",
            caption(&window.app),
            window.process_id(),
            caption(&window.title),
            mic,
            tr(
                "将录入该进程及其子进程的播放声音，可能包括同一应用的其他窗口或标签页。失败时不会切换到全系统声音。"
            ),
        );
        let prompt = w.prompt(
            gpui::PromptLevel::Warning,
            tr("确认录制此应用及其子进程的声音？"),
            Some(&detail),
            &[tr("取消"), tr("确认录制")],
            cx,
        );
        self.application_prompt = Some(cx.spawn_in(w, async move |this, cx| {
            let accepted = matches!(prompt.await, Ok(1));
            let _ = this.update(cx, |this, cx| {
                this.application_prompt = None;
                if accepted && this.visible {
                    let valid = this.mode == "window"
                        && this.settings == settings
                        && this.status_known
                        && !this.status.active()
                        && !this.status_sync.command_pending()
                        && !this.recovering
                        && this.player.is_none()
                        && this.window_task.is_none()
                        && this.selected_window == window.handle
                        && this
                            .windows
                            .iter()
                            .any(|candidate| window.same_target(candidate));
                    if valid && let Some(request) = window.application_request(&settings) {
                        this.send_start_request(request, cx);
                    } else {
                        this.message = Some("目标应用或录音设置已变更，请重新确认录制。".into());
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}

#[test]
fn search_targets_are_visible_without_automatically_turning_audio_on() {
    for mode in ["display", "region"] {
        for playback in [true, false] {
            let (anchor, hint) = search_target(mode, playback);
            assert_eq!(anchor, "窗口录制");
            assert!(hint.is_some());
        }
    }
    assert_eq!(search_target("window", false).0, "系统声音");
    assert_eq!(search_target("window", true), ("仅录目标应用声音", None));
}

#[test]
fn target_captions_cannot_add_rows_or_reverse_consent_copy() {
    assert_eq!(caption("app\r\n\u{202e}test\u{2069}\u{2028}"), "apptest");
    assert_eq!(caption(&"窗".repeat(500)).chars().count(), 100);
}
