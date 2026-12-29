use super::*;
use crate::{chrome::round, surface::UiText};
use platform_win::appearance::colorref;

impl Hud {
    pub(super) fn accent(&self) -> u32 {
        let t = self.theme.tones;
        match self.status.phase {
            PHASE_RECORDING | PHASE_ERROR => t.danger,
            PHASE_PAUSED => t.warning,
            _ => t.link,
        }
    }

    pub(super) fn draw(&self, dc: HDC, area: RECT) {
        let t = self.theme.tones;
        let px = |n: i32| ((n * area.right + WIDTH / 2) / WIDTH).max(1);
        let buttons = self.buttons(area.right, area.bottom);
        let end = buttons.last().map_or(area.right, |v| v.2.left) - px(8);
        unsafe {
            SetDCBrushColor(dc, colorref(t.surface));
            FillRect(dc, &area, GetStockObject(DC_BRUSH));
            SetBkMode(dc, TRANSPARENT as _);
        }
        for (action, name, r) in buttons {
            if unsafe { RectVisible(dc, &r) } == 0 {
                continue;
            }
            let hot = self.hover == Some(action);
            let down = self.pressed == Some(action) && hot;
            let primary = action == Action::Keep
                || (action == Action::Stop && self.status.phase != PHASE_STARTING);
            let selected = matches!(action, Action::Tool(tool) if tool == self.style.tool);
            let danger = match action {
                Action::Ask | Action::Discard => true,
                Action::System => recorder().system_muted.load(Ordering::Acquire),
                Action::Mic => recorder().mic_muted.load(Ordering::Acquire),
                _ => false,
            };
            let mut b = self.theme.button(primary, selected, hot, down, false);
            if danger && !t.high_contrast() {
                b.ink = t.danger;
                if !down {
                    b.fill = t.danger_soft;
                }
                b.edge = if hot { b.ink } else { b.fill };
            } else if !primary && !selected && !hot && !down {
                b.fill = t.raised;
                b.edge = if t.high_contrast() { t.ink } else { t.divider };
            }
            let radius = if t.high_contrast() || self.theme.button_radius == 0 {
                0
            } else {
                px(self.theme.button_radius * 2)
            };
            round(dc, r, colorref(b.fill), colorref(b.edge), radius);
            if action == Action::Color {
                // The current annotation color is data, including pure white.
                let d = px(15);
                let x = (r.left + r.right - d) / 2;
                let y = (r.top + r.bottom - d) / 2;
                round(
                    dc,
                    RECT {
                        left: x,
                        top: y,
                        right: x + d,
                        bottom: y + d,
                    },
                    colorref(self.style.rgb()),
                    colorref(t.outline),
                    d,
                );
            } else {
                let symbol = matches!(action, Action::Pointer | Action::Tool(_) | Action::More);
                let font = UiText::new(dc, px(if symbol { 18 } else { 13 }));
                font.draw(
                    r,
                    &wide(tr(name)),
                    b.ink,
                    DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
                );
            }
        }
        if unsafe { RectVisible(dc, &RECT { right: end, ..area }) } == 0 {
            return;
        }
        let s = &self.status;
        let label = match s.phase {
            PHASE_STARTING if s.countdown_secs != 0 => {
                format!("{}  {} s", tr("准备中"), s.countdown_secs)
            }
            PHASE_STARTING => tr("准备中").to_owned(),
            PHASE_STOPPING => tr("正在保存录制").to_owned(),
            PHASE_RECORDING | PHASE_PAUSED if self.confirm => tr("丢弃本次录制？").to_owned(),
            PHASE_RECORDING | PHASE_PAUSED => {
                let t = s.elapsed_secs;
                if t < 3600 {
                    format!("{:02}:{:02}", t / 60, t % 60)
                } else {
                    format!("{:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
                }
            }
            _ => tr(super::result_label(s.phase)).to_owned(),
        };
        let phase = tr(if s.phase == PHASE_PAUSED {
            "已暂停"
        } else {
            "录制中"
        });
        let mut info = vec![phase];
        let count;
        if self.markers.count != 0 && !self.more {
            count = format!(
                "{} {}",
                tr(if self.markers.volatile {
                    "标记暂存内存"
                } else if self.markers.count == markers::LIMIT {
                    "标记已满"
                } else {
                    "标记"
                }),
                self.markers.count
            );
            info.insert(0, &count);
        }
        if self.system && recorder().system_muted.load(Ordering::Acquire) {
            info.push(tr(if s.application_audio {
                "应用声已静音"
            } else {
                "系统声已静音"
            }));
        } else if s.audio_tracks & AUDIO_TRACK_SYSTEM != 0 {
            info.push(tr(if s.application_audio {
                "应用声音"
            } else {
                "系统声音"
            }));
        }
        if self.mic && recorder().mic_muted.load(Ordering::Acquire) {
            info.push(tr("麦克风已静音"));
        } else if s.audio_tracks & AUDIO_TRACK_MIC != 0 {
            info.push(tr("麦克风"));
        }
        if !self.more {
            info.push(&self.target);
        }
        let info = info.join("  ·  ");
        let detail = if self.confirm {
            tr("丢弃后无法恢复")
        } else if let Some(warning) = s.input_warning().filter(|_| s.active()) {
            tr(warning)
        } else if self.drawing {
            tr("右键退出绘制")
        } else if self.ink_error && self.more {
            tr("无法打开标注层")
        } else if s.error_code == ERROR_WINDOW_MINIMIZED {
            tr("请先还原录制窗口")
        } else if s.error_code != 0 {
            tr(error_key(s.error_code))
        } else if s.audio_warning != 0 {
            tr(s.warning_key())
        } else if self.more {
            phase
        } else if matches!(s.phase, PHASE_RECORDING | PHASE_PAUSED) {
            info.as_str()
        } else {
            self.target.as_str()
        };
        let accent = colorref(self.accent());
        let d = px(11);
        let y = (area.bottom - d) / 2;
        round(
            dc,
            RECT {
                left: px(12),
                top: y,
                right: px(12) + d,
                bottom: y + d,
            },
            accent,
            accent,
            d,
        );
        let flags = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_LEFT;
        let timer = !self.confirm && matches!(s.phase, PHASE_RECORDING | PHASE_PAUSED);
        let size = if timer {
            if self.more { 16 } else { 18 }
        } else {
            15
        };
        let title = UiText::new(dc, px(size)).heading();
        let text = UiText::new(dc, px(12));
        let mut line = RECT {
            left: px(33),
            top: px(5),
            right: end,
            bottom: px(33),
        };
        let budget = s.phase == PHASE_RECORDING && !self.more && !self.drawing && !self.confirm;
        if budget {
            line.right = px(125);
        }
        title.draw(line, &wide(&label), t.ink, flags);
        if budget {
            let ink = if self.space.warn() {
                t.warning
            } else {
                t.secondary
            };
            text.draw(
                RECT {
                    left: px(130),
                    right: end,
                    ..line
                },
                &wide(&self.space.label()),
                ink,
                flags,
            );
        }
        let ink = if s.capture_failed != 0 || s.error_code != 0 {
            t.warning
        } else {
            t.secondary
        };
        text.draw(
            RECT {
                left: px(33),
                top: px(31),
                right: end,
                bottom: px(55),
            },
            &wide(detail),
            ink,
            flags,
        );
    }
}
