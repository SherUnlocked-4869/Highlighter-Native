//! Recovery replies count completed, failed, published-but-incomplete and
//! conflicting sessions separately. Keep the retry action for all unfinished work.
use super::*;

#[derive(Debug, PartialEq, Eq)]
struct Recovery {
    done: usize,
    failed: usize,
    incomplete: usize,
    conflicts: usize,
}

impl Recovery {
    fn decode(reply: usize) -> Option<Self> {
        (reply & 0xff == host_recording::RECOVERY_DONE).then_some(Self {
            done: (reply >> 8) & 0xff,
            failed: (reply >> 16) & 0xff,
            incomplete: (reply >> 24) & 0xff,
            conflicts: (reply >> 32) & 0xff,
        })
    }

    fn pending(&self, scanned: usize) -> usize {
        scanned.max(self.failed + self.incomplete + self.conflicts)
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
        if pending > self.pending(0) {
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
        if !self.require_idle(cx) || self.recovering {
            return;
        }
        if Home::request_from(self.owner as HWND, RECORD_RECOVER) != 0 {
            self.recovering = true;
            self.recovery_message = Some(tr("正在恢复录制，请稍候").to_owned());
            self.message = None;
            cx.notify();
        } else {
            self.recovery_finished(0, cx);
        }
    }

    pub(super) fn recovery_finished(&mut self, answer: usize, cx: &mut Context<Self>) {
        self.recovering = false;
        let scanned = host_recording::recovery_pending(&self.settings);
        if let Some(result) = Recovery::decode(answer) {
            self.pending_recovery = result.pending(scanned);
            self.recovery_message = Some(result.message(self.pending_recovery));
            self.message = None;
            self.refresh_projects(cx);
        } else {
            self.pending_recovery = self.pending_recovery.max(scanned);
            self.recovery_message = None;
            self.message = Some("无法确认恢复结果，请稍后重试。".to_owned());
        }
        cx.notify();
    }

    pub(super) fn recovery_notice(&self) -> Option<Div> {
        let message = self.recovery_message.as_ref()?;
        let warning = self.pending_recovery > 0 && !self.recovering;
        Some(
            note(platform_win::locale::tr_error(message))
                .when(warning, |d| d.text_color(rgb(0x9c580c))),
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
                    .child(actions),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
                conflicts: 1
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
