//! Recovery replies count completed, failed, published-but-incomplete and
//! conflicting sessions separately. Keep the retry action for all unfinished work.
use super::*;

/// Keep one locator row visible regardless of how many recordings are pending.
#[derive(Default)]
pub(super) struct Published {
    paths: Vec<String>,
    index: usize,
    pub recovered_last: Option<String>,
}

impl Published {
    pub(super) fn replace(&mut self, paths: Vec<String>) {
        if paths != self.paths {
            self.index = 0;
            self.paths = paths;
        }
    }

    fn next(&mut self) {
        if !self.paths.is_empty() {
            self.index = (self.index + 1) % self.paths.len();
        }
    }

    fn completed(&mut self, last: Option<&String>, done: usize, pending: usize) {
        self.recovered_last = last
            .filter(|path| done > 0 && pending == 0 && self.paths.contains(path))
            .cloned();
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Recovery {
    done: usize,
    failed: usize,
    incomplete: usize,
    conflicts: usize,
    fragments: usize,
    invalid: usize,
    unsaved: usize,
}

impl Recovery {
    fn decode(reply: usize) -> Option<Self> {
        (reply & 0xff == host_recording::RECOVERY_DONE).then_some(Self {
            done: (reply >> 8) & 0xff,
            failed: (reply >> 16) & 0xff,
            incomplete: (reply >> 24) & 0xff,
            conflicts: (reply >> 32) & 0xff,
            fragments: (reply >> 40) & 0xff,
            invalid: (reply >> 48) & 0xff,
            unsaved: (reply >> 56) & 0x7f,
        })
    }

    fn pending(&self, scanned: usize) -> usize {
        scanned.max(self.failed + self.incomplete + self.conflicts)
            .max(usize::from(self.unsaved > 0))
    }

    fn message(&self, pending: usize) -> String {
        let mut parts = Vec::new();
        if self.done > 0 {
            parts.push(platform_win::tr_format!(
                "已完成 {n} 项",
                "{n} completed",
                "已完成 {n} 項",
                n = self.done
            ));
        }
        if self.failed > 0 {
            parts.push(platform_win::tr_format!(
                "{n} 项恢复失败，素材已保留",
                "{n} failed, source files kept",
                "{n} 項恢復失敗，素材已保留",
                n = self.failed
            ));
        }
        if self.incomplete > 0 {
            parts.push(platform_win::tr_format!(
                "{n} 个视频已保存，待补登记、标记或分轨",
                "{n} videos saved, pending project records, completion markers or tracks",
                "{n} 部影片已儲存，待補登記、標記或分軌",
                n = self.incomplete
            ));
        }
        if self.conflicts > 0 {
            parts.push(platform_win::tr_format!(
                "{n} 项文件冲突，未覆盖已有文件",
                "{n} file conflicts, existing files kept",
                "{n} 項檔案衝突，未覆寫現有檔案",
                n = self.conflicts
            ));
        }
        if self.fragments > 0 {
            parts.push(platform_win::tr_format!(
                "{n} 条中断音轨另存至录制目录下的 PartialAudio，未混入视频",
                "{n} partial tracks saved in PartialAudio under the recording folder, separate from the video",
                "{n} 條中斷音軌另存至錄製目錄下的 PartialAudio，未混入影片",
                n = self.fragments
            ));
        }
        if self.invalid > 0 {
            parts.push(platform_win::tr_format!(
                "{n} 条空白或损坏的中断音轨未使用",
                "{n} empty or damaged partial tracks skipped",
                "{n} 條空白或損壞的中斷音軌未使用",
                n = self.invalid
            ));
        }
        if self.unsaved > 0 {
            parts.push(tr("部分音轨暂未另存，请重试中断录制恢复。").to_owned());
        } else if pending > self.pending(0) {
            parts.push(tr("仍有录制待处理，请重试恢复。").to_owned());
        }
        if parts.is_empty() {
            return tr("没有可自动恢复的录制素材").to_owned();
        }
        parts.join(" · ")
    }
}

impl Page {
    pub(super) fn recover_recordings(&mut self, cx: &mut Context<Self>) {
        if !self.status_known
            || !self.require_idle(cx)
            || self.recovering
            || self.status_sync.command_pending()
            || self.picking_directory
        {
            return;
        }
        self.send_recording_command(RECORD_RECOVER, cx);
    }

    pub(super) fn recovery_finished(&mut self, answer: usize, scanned: usize) {
        self.recovering = false;
        if let Some(result) = Recovery::decode(answer) {
            self.status_sync.recovery_floor = result.pending(0);
            self.pending_recovery = result.pending(scanned);
            self.published.completed(
                self.last_output.as_ref(),
                result.done,
                self.pending_recovery,
            );
            self.recovery_message = Some(result.message(self.pending_recovery));
        } else {
            self.published.recovered_last = None;
            self.pending_recovery = self.pending_recovery.max(scanned);
            self.status_sync.recovery_floor = self.pending_recovery;
            self.recovery_message = Some(tr("无法确认恢复结果，请稍后重试。").to_owned());
        }
    }

    pub(super) fn recovery_notice(&self) -> Option<Div> {
        let message = self.recovery_message.as_ref()?;
        let warning = self.pending_recovery > 0 && !self.recovering;
        Some(
            note(platform_win::locale::tr_error(message))
                .when(warning, |d| d.text_color(rgb(0x9c580c))),
        )
    }

    fn published_locator(&self, cx: &mut Context<Self>) -> Option<Div> {
        let path = self.published.paths.get(self.published.index)?.clone();
        let count = self.published.paths.len();
        let file = std::path::Path::new(&path)
            .file_name()?
            .to_string_lossy()
            .into_owned();
        Some(
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(6.))
                .child(note(file).min_w_0().flex_1().truncate())
                .when(count > 1, |row| {
                    row.child(note(format!("{} / {count}", self.published.index + 1)))
                        .child(
                            control("pending-next", "下一个", false).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.published.next();
                                    cx.notify();
                                },
                            )),
                        )
                })
                .child(control("pending-show", "定位已保存视频", false).on_click(
                    cx.listener(move |this, _, _, cx| this.reveal_saved_path(path.clone(), cx)),
                )),
        )
    }

    pub(super) fn recovery_section(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.status.active() || self.pending_recovery == 0 {
            return None;
        }
        let text = platform_win::tr_format!(
            "{n} 项录制待处理。恢复中断录制，或补齐已保存视频的项目记录、完成标记和分轨。",
            "{n} pending. Recover interrupted recordings or finish project records, completion markers and tracks for saved videos.",
            "{n} 項錄製待處理。恢復中斷錄製，或補齊已儲存影片的專案記錄、完成標記和分軌。",
            n = self.pending_recovery
        );
        let actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .child(
                control(
                    "record-recover",
                    if self.recovering {
                        "正在恢复录制，请稍候"
                    } else {
                        "重试恢复"
                    },
                    !self.recovering,
                )
                .tab_index(0)
                .on_click(cx.listener(|this, _, _, cx| this.recover_recordings(cx))),
            )
            .child(
                control("recovery-open", "打开保存目录", false)
                    .tab_index(0)
                    .on_click(cx.listener(|this, _, _, cx| this.open_directory(cx))),
            );
        Some(
            self.spot(
                "中断录制恢复",
                toolbar::group()
                    .px(px(18.))
                    .py(px(12.))
                    .gap(px(8.))
                    .child(toolbar::heading("录制恢复"))
                    .child(note(text))
                    .when_some(self.published_locator(cx), |panel, row| panel.child(row))
                    .child(actions),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_verified_output_and_complete_retry_can_clear_an_index_warning() {
        let mut outputs = Published::default();
        let last = "latest.mp4".to_owned();
        outputs.replace(vec![last.clone()]);
        outputs.completed(Some(&"other.mp4".to_owned()), 1, 0);
        assert!(outputs.recovered_last.is_none());
        outputs.completed(Some(&last), 1, 1);
        assert!(outputs.recovered_last.is_none());
        outputs.completed(Some(&last), 0, 0);
        assert!(outputs.recovered_last.is_none());
        outputs.completed(Some(&last), 1, 0);
        outputs.replace(Vec::new());
        assert_eq!(outputs.recovered_last, Some(last));
    }

    #[test]
    fn pending_locator_cycles_only_through_current_verified_outputs() {
        let mut outputs = Published::default();
        outputs.next();
        assert_eq!(outputs.index, 0);
        outputs.replace(vec!["first.mp4".into(), "second.webm".into()]);
        outputs.next();
        outputs.replace(vec!["first.mp4".into(), "second.webm".into()]);
        assert_eq!(outputs.paths[outputs.index], "second.webm");
        outputs.next();
        assert_eq!(outputs.paths[outputs.index], "first.mp4");
        outputs.next();
        outputs.replace(vec!["new.mp4".into()]);
        assert_eq!(outputs.paths[outputs.index], "new.mp4");
        outputs.replace(Vec::new());
        assert!(outputs.paths.get(outputs.index).is_none());
    }

    #[test]
    fn incomplete_or_conflicting_recovery_keeps_retry_available() {
        let answer = host_recording::RECOVERY_DONE | (4 << 8) | (3 << 16) | (2 << 24) | (1 << 32);
        let result = Recovery::decode(answer).unwrap();
        assert_eq!(
            result,
            Recovery {
                done: 4,
                failed: 3,
                incomplete: 2,
                conflicts: 1,
                fragments: 0,
                invalid: 0,
                unsaved: 0,
            }
        );
        assert_eq!(result.pending(0), 6);
        assert_eq!(result.pending(8), 8);
        let completed = Recovery::decode(host_recording::RECOVERY_DONE | (4 << 8)).unwrap();
        assert_eq!(completed.pending(0), 0);
        assert_eq!(completed.pending(1), 1);
        assert!(Recovery::decode(host_recording::RECOVERY_BUSY).is_none());
        assert!(Recovery::decode(0).is_none());
    }
}
