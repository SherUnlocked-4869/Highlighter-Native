//! A visit-local chapter list. No frame decoding, project writes or edits
//! to the marker clock. Copy requires the same timeline used by the preview.
use super::*;
use crate::clipboard::outgoing;
use host_recording::{Clip, chapter_time};
use platform_win::{
    locale::{pick, tr_error},
    tr_format,
};

const PAGE: usize = 8;
const LIMIT: usize = 80;

fn time(ms: u64) -> String {
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

fn chapter_label(n: usize) -> String {
    tr_format!("章节 {n:02}", "Chapter {n:02}", "章節 {n:02}")
}

struct Entry {
    at: u64,
    output: u64,
    name: Option<String>,
}

impl Entry {
    fn title(&self, index: usize) -> String {
        self.name
            .clone()
            .unwrap_or_else(|| chapter_label(index + 1))
    }
}

struct Edit {
    index: usize,
    field: Entity<input::TextInput>,
}

pub(super) struct Review {
    visit: Arc<()>,
    clips: Vec<Clip>,
    rows: Vec<Entry>,
    page: usize,
    stale: bool,
    edit: Option<Edit>,
    message: Option<String>,
}

impl Review {
    fn new(times: &[u64], clips: &[Clip]) -> Self {
        let rows = times
            .iter()
            .filter_map(|&at| {
                Some(Entry {
                    at,
                    output: chapter_time(clips, at)?,
                    name: None,
                })
            })
            .collect();
        Self {
            visit: Arc::new(()),
            clips: clips.to_vec(),
            rows,
            page: 0,
            stale: false,
            edit: None,
            message: None,
        }
    }

    pub(super) fn recheck(&mut self, clips: &[Clip]) {
        if self.clips != clips {
            self.stale = true;
            self.message = None;
            self.edit = None;
        }
    }

    fn refreshed(&self, times: &[u64], clips: &[Clip]) -> Self {
        let mut next = Self::new(times, clips);
        for entry in &mut next.rows {
            if let Ok(i) = self.rows.binary_search_by_key(&entry.at, |e| e.at) {
                entry.name.clone_from(&self.rows[i].name);
            }
        }
        next
    }

    fn set_title(&mut self, i: usize, raw: &str) -> bool {
        let value = raw.trim();
        if value.chars().count() > LIMIT
            || value
                .chars()
                .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
        {
            self.message = Some(
                pick(
                    "标题限 80 个字符，请使用单行文字。",
                    "Use a single line of up to 80 characters.",
                    "標題限 80 個字元，請使用單行文字。",
                )
                .into(),
            );
            return false;
        }
        self.rows[i].name =
            (!value.is_empty() && value != chapter_label(i + 1)).then(|| value.to_owned());
        self.message = None;
        true
    }

    pub(super) fn text(&self, clips: &[Clip]) -> Option<String> {
        if self.stale || self.clips != clips || self.rows.is_empty() || self.edit.is_some() {
            return None;
        }
        Some(
            self.rows
                .iter()
                .enumerate()
                .map(|(i, e)| format!("{} {}", time(e.output), e.title(i)))
                .collect::<Vec<_>>()
                .join("\r\n"),
        )
    }
}

fn row() -> Div {
    div().flex().items_center().flex_wrap().gap(px(6.))
}

impl Page {
    pub(super) fn chapter_button(
        &self,
        p: &PlayerState,
        enabled: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let show = p.chapters.is_none();
        let owner = p.markers.clone();
        let label = if show {
            pick("复制章节时间", "Chapter times", "複製章節時間")
        } else {
            pick("收起章节", "Hide chapters", "收起章節")
        };
        action_button("marker-chapters", label.into(), false, enabled).when(enabled, |b| {
            b.tab_index(0).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(p) = this.player.as_ref()
                    && this.can_review_markers(p)
                    && Arc::ptr_eq(&owner, &p.markers)
                    && p.chapters.is_none() == show
                    && let Some(p) = &mut this.player
                {
                    p.chapters = show.then(|| Review::new(&owner, &p.timeline.clips));
                    cx.notify();
                }
            }))
        })
    }

    fn chapter_mut(&mut self, visit: &Arc<()>) -> Option<&mut Review> {
        self.player
            .as_mut()?
            .chapters
            .as_mut()
            .filter(|r| Arc::ptr_eq(visit, &r.visit))
    }

    fn finish_title(&mut self, apply: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self.player.as_mut().and_then(|p| p.chapters.as_mut()) else {
            return;
        };
        let Some(edit) = r.edit.take() else { return };
        let field = edit.field.read(cx);
        if apply && (field.composing() || !r.set_title(edit.index, field.query())) {
            r.edit = Some(edit);
        } else {
            r.message = None;
            w.focus(&self.focus, cx);
        }
        cx.notify();
    }

    pub(super) fn chapter_key(
        &mut self,
        e: &gpui::KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        let field = self
            .player
            .as_ref()?
            .chapters
            .as_ref()?
            .edit
            .as_ref()?
            .field
            .read(cx);
        if !field.focus_handle(cx).is_focused(w) {
            return None;
        }
        if field.composing() {
            return Some(false);
        }
        match e.keystroke.key.as_str() {
            "enter" => self.finish_title(true, w, cx),
            "escape" => self.finish_title(false, w, cx),
            _ => return Some(false),
        }
        Some(true)
    }

    pub(super) fn chapter_panel(
        &self,
        p: &PlayerState,
        review: &Review,
        enabled: bool,
        cx: &Context<Self>,
    ) -> Div {
        let skipped = p.markers.len().saturating_sub(review.rows.len());
        let stale = review.stale || review.clips != p.timeline.clips;
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .rounded_md()
            .bg(rgb(0xf5f8fc))
            .child(note(tr_format!(
                "原片 → 当前剪辑 · 已跳过 {skipped} 个标记。标题仅在本次预览有效。",
                "Source → edited · {skipped} skipped. Titles apply to this preview only.",
                "原片 → 目前剪輯 · 已略過 {skipped} 個標記。標題僅在本次預覽有效。"
            )));
        let id = review.visit.clone();
        if stale {
            return panel.child(
                action_button(
                    "chapter-reload",
                    pick(
                        "剪辑已更改，重新核对",
                        "Edits changed, refresh",
                        "剪輯已變更，重新核對",
                    )
                    .into(),
                    false,
                    enabled,
                )
                .when(enabled, |b| {
                    b.on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(p) = this.player.as_mut()
                            && let Some(r) = &mut p.chapters
                            && Arc::ptr_eq(&id, &r.visit)
                        {
                            *r = r.refreshed(&p.markers, &p.timeline.clips);
                            cx.notify();
                        }
                    }))
                }),
            );
        }
        if review.rows.is_empty() {
            return panel.child(note(pick(
                "当前剪辑没有保留标记。",
                "No markers remain in this edit.",
                "目前剪輯沒有保留標記。",
            )));
        }
        let free = enabled && review.edit.is_none();
        for (i, entry) in review
            .rows
            .iter()
            .enumerate()
            .skip(review.page * PAGE)
            .take(PAGE)
        {
            let owner = id.clone();
            let mut line = row().child(note(format!(
                "{}  →  {}",
                time(entry.at),
                time(entry.output)
            )));
            if let Some(edit) = review.edit.as_ref().filter(|e| e.index == i) {
                line = line
                    .child(
                        div()
                            .min_w(px(140.))
                            .flex_1()
                            .border_1()
                            .border_color(rgb(0x88afd5))
                            .rounded_md()
                            .child(edit.field.clone()),
                    )
                    .child(
                        control("chapter-set", "完成", true)
                            .on_click(cx.listener(|this, _, w, cx| this.finish_title(true, w, cx))),
                    )
                    .child(
                        control("chapter-cancel", "取消", false).on_click(
                            cx.listener(|this, _, w, cx| this.finish_title(false, w, cx)),
                        ),
                    );
            } else {
                line = line
                    .child(
                        div()
                            .min_w(px(100.))
                            .flex_1()
                            .text_size(px(13.))
                            .child(entry.title(i)),
                    )
                    .child(
                        action_button(("chapter-name", i), tr("编辑").into(), false, free).when(
                            free,
                            |b| {
                                b.on_click(cx.listener(move |this, _, w, cx| {
                                    let Some(r) = this
                                        .chapter_mut(&owner)
                                        .filter(|r| !r.stale && r.edit.is_none())
                                    else {
                                        return;
                                    };
                                    let label = pick("章节标题", "Chapter title", "章節標題");
                                    let field =
                                        input::field(cx, w, label, label, 0, r.rows[i].title(i));
                                    field.update(cx, |f, cx| {
                                        f.compact = true;
                                        f.focus_and_select_all(w, cx);
                                    });
                                    r.edit = Some(Edit { index: i, field });
                                    r.message = None;
                                    cx.notify();
                                }))
                            },
                        ),
                    );
            }
            panel = panel.child(line);
        }
        let pages = review.rows.len().div_ceil(PAGE);
        let mut actions = row();
        if pages > 1 {
            for (key, label, delta, allowed) in [
                ("chapter-prev", "上一页", -1, review.page > 0),
                ("chapter-next", "下一页", 1, review.page + 1 < pages),
            ] {
                let v = id.clone();
                actions = actions.child(
                    action_button(key, tr(label).into(), false, free && allowed).when(
                        free && allowed,
                        |b| {
                            b.on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(r) = this.chapter_mut(&v) {
                                    r.page = r.page.saturating_add_signed(delta).min(pages - 1);
                                    cx.notify();
                                }
                            }))
                        },
                    ),
                );
            }
            actions = actions.child(note(format!("{} / {pages}", review.page + 1)));
        }
        actions = actions.child(
            action_button(
                "chapters-copy",
                pick("确认复制章节", "Copy chapters", "確認複製章節").into(),
                true,
                free,
            )
            .when(free, |b| {
                b.on_click(cx.listener(move |this, _, w, cx| {
                    if !this
                        .player
                        .as_ref()
                        .is_some_and(|p| this.can_review_markers(p))
                    {
                        return;
                    }
                    let Some(p) = this.player.as_mut() else {
                        return;
                    };
                    let Some(r) = p.chapters.as_mut().filter(|r| Arc::ptr_eq(&id, &r.visit)) else {
                        return;
                    };
                    let Some(text) = r.text(&p.timeline.clips) else {
                        return;
                    };
                    let result = crate::home::handle(w)
                        .ok_or_else(|| "窗口或剪贴板已变化，未复制".to_owned())
                        .and_then(|owner| outgoing::copy_text(owner, &text));
                    r.message = Some(match result {
                        Ok(s) => tr_error(&s),
                        Err(e) => tr_error(&e),
                    });
                    cx.notify();
                }))
            }),
        );
        panel
            .child(actions)
            .when_some(review.message.as_ref(), |d, msg| d.child(note(msg.clone())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chapter_preview_uses_output_times_and_never_invents_an_opening() {
        let clips = [
            Clip {
                start: 2000,
                end: 6000,
            },
            Clip {
                start: 9000,
                end: 13000,
            },
        ];
        let times = [2000, 5000, 6000, 8000, 9000, 11000, 13000];
        let mut r = Review::new(&times, &clips);
        assert_eq!(
            r.rows.iter().map(|e| e.output).collect::<Vec<_>>(),
            [0, 3000, 4000, 6000]
        );
        assert!(!r.set_title(1, "bad\ntext"));
        assert!(!r.set_title(1, &"字".repeat(81)));
        assert!(r.set_title(1, "Review"));
        let text = r.text(&clips).unwrap();
        assert_eq!(text.lines().nth(1), Some("00:00:03.000 Review"));
        assert_eq!(text.lines().count(), 4);
        let next = [Clip {
            start: 2100,
            end: 6000,
        }];
        assert!(r.text(&next).is_none());
        r.recheck(&next);
        assert!(r.text(&clips).is_none());
        let fresh = r.refreshed(&times, &next);
        assert_eq!(fresh.text(&next).as_deref(), Some("00:00:02.900 Review"));
        assert!(Review::new(&times, &[]).text(&[]).is_none());
    }
    #[test]
    fn chapters_are_not_rounded_or_coalesced_at_a_second_boundary() {
        let clips = [Clip {
            start: 0,
            end: 10_000_000,
        }];
        let r = Review::new(&[3_600_001, 3_600_002], &clips);
        let text = r.text(&clips).unwrap();
        assert!(text.starts_with("01:00:00.001 ") && text.contains("\r\n01:00:00.002 "));
    }
}
