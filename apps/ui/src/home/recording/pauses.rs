//! Review a bounded list of joint detections. The persistent timeline is
//! touched only by the final checked application, as one undoable operation.
use super::*;
use host_recording::{Clip, FrameSource, IdleSuggestion, PauseCandidates, PauseInput};
use platform_win::{locale::pick, tr_format};
use timeline::stamp;
const PAGE: usize = 20;

pub(super) fn changed() -> &'static str {
    pick(
        "剪辑已变化，请重新分析",
        "Edits changed. Analyze again.",
        "剪輯已變化，請重新分析",
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Audition {
    pub source: FrameSource,
    pub range: Clip,
    // Consent belongs to this pair of cut edges, never the full player.
    pub allow_original: bool,
    next: Option<Clip>,
}

impl Audition {
    pub fn after(self) -> Option<Self> {
        Some(Self {
            range: self.next?,
            next: None,
            ..self
        })
    }
}

fn sides(clips: &[Clip], span: &IdleSuggestion) -> Option<(Clip, Clip)> {
    let c = clips
        .iter()
        .find(|c| c.start < span.start_ms && c.end > span.end_ms)?;
    (span.start_ms < span.end_ms).then_some((
        Clip {
            start: c.start.max(span.start_ms.saturating_sub(1300)),
            end: span.start_ms,
        },
        Clip {
            start: span.end_ms,
            end: c.end.min(span.end_ms.saturating_add(1300)),
        },
    ))
}

pub(super) struct Review {
    visit: Arc<()>,
    snapshot: Snapshot,
    output: PauseCandidates,
    selected: Vec<bool>,
    page: usize,
}

// Undo can restore byte-for-byte equal clip data. A later draft must never
// inherit an earlier analysis or a checked batch awaiting source verification.
struct Snapshot {
    revision: u64,
    input: PauseInput,
}

impl Snapshot {
    fn capture(draft: &Draft, input: PauseInput) -> Self {
        Self {
            revision: draft.revision(),
            input,
        }
    }

    fn matches(&self, draft: &Draft, current: &PauseInput) -> bool {
        self.revision == draft.revision() && self.input == *current
    }
}

fn input(p: &PlayerState) -> PauseInput {
    let protected = p
        .markers
        .iter()
        .map(|&start| Clip {
            start,
            end: start.saturating_add(1),
        })
        .chain(p.annotations.iter().map(|a| Clip {
            start: a.start_ms,
            end: a.end_ms,
        }))
        .chain(p.options.zooms.iter().map(|z| Clip {
            start: z.start,
            end: z.end,
        }))
        .collect();
    PauseInput {
        duration: p.duration_ms,
        kept: p.timeline.clips.clone(),
        protected,
    }
}

fn ready(p: &PlayerState) -> bool {
    !p.timeline.dragging()
        && !p.exporting
        && p.time_fields.is_none()
        && p.pick_zoom.is_none()
        && p.steps.is_none()
        && p.audio.prompt.is_none()
        && !p.draft.blocked
}

impl Review {
    fn matches(&self, p: &PlayerState) -> bool {
        self.snapshot.matches(&p.draft, &input(p))
    }
    fn chosen(&self) -> Vec<IdleSuggestion> {
        self.output
            .spans
            .iter()
            .zip(&self.selected)
            .filter(|(_, on)| **on)
            .map(|(s, _)| s.clone())
            .collect()
    }
}

impl Page {
    pub(super) fn analyze_pauses(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.player.as_mut() else {
            return;
        };
        if self.status.active() || p.idle_cancel.is_some() || !ready(p) || !p.audio.mix.mixed_audio
        {
            return;
        }
        p.cancel_audition(cx);
        let target = p.target.clone();
        let snapshot = Snapshot::capture(&p.draft, input(p));
        let request = snapshot.input.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        p.idle_cancel = Some(AnalysisCancel(cancel.clone()));
        p.idle_suggestions.clear();
        p.pauses = None;
        p.idle_note = None;
        p.idle_task = Some(cx.spawn(async move |this, cx| {
            let stop = cancel.clone();
            let path = target.path.clone();
            let result = cx
                .background_spawn(async move {
                    host_recording::suggest_quiet_stills(&path, &request, &stop)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(p) = this.player.as_mut().filter(|p| p.target == target) else {
                    return;
                };
                let Some(cancelled) = AnalysisCancel::take_cancelled(&mut p.idle_cancel, &cancel)
                else {
                    return;
                };
                p.idle_task = None;
                if cancelled {
                    p.idle_note = Some("已取消分析".into());
                } else if !snapshot.matches(&p.draft, &input(p))
                    || !ready(p)
                    || this.status.active()
                {
                    p.idle_note = Some(changed().into());
                } else {
                    match result {
                        Ok(output) => {
                            let selected = vec![false; output.spans.len()];
                            p.pauses = Some(Review {
                                visit: Arc::new(()),
                                snapshot,
                                output,
                                selected,
                                page: 0,
                            });
                        }
                        Err(e) => p.idle_note = Some(e.into()),
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn audition_pause(
        &mut self,
        visit: &Arc<()>,
        i: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.player.as_mut() else {
            return;
        };
        if !ready(p) || p.idle_cancel.is_some() || self.status.active() {
            return;
        }
        let Some(review) = p
            .pauses
            .as_ref()
            .filter(|r| Arc::ptr_eq(&r.visit, visit) && r.matches(p))
        else {
            return;
        };
        let Some((range, next)) = review
            .output
            .spans
            .get(i)
            .and_then(|s| sides(&p.timeline.clips, s))
        else {
            return;
        };
        let part = Audition {
            source: review.output.source,
            range,
            allow_original: false,
            next: Some(next),
        };
        p.audio.preview_original = false;
        p.playing = true;
        self.player_seek_part(range.start, Some(part), cx);
        self.start_player_tick(w, cx);
    }

    fn apply_pauses(&mut self, visit: Arc<()>, cx: &mut Context<Self>) {
        let Some(p) = self.player.as_mut() else {
            return;
        };
        if !ready(p) || p.idle_cancel.is_some() || self.status.active() {
            return;
        }
        let Some(r) = p
            .pauses
            .as_ref()
            .filter(|r| Arc::ptr_eq(&r.visit, &visit) && r.matches(p))
        else {
            return;
        };
        let chosen = r.chosen();
        if p.timeline.checked_savings(&chosen).is_none() {
            return;
        }
        let source = r.output.source;
        p.cancel_audition(cx);
        let path = p.target.path.clone();
        let token = Arc::new(AtomicBool::new(false));
        p.idle_cancel = Some(AnalysisCancel(token.clone()));
        p.idle_task = Some(cx.spawn(async move |this, cx| {
            let guard = cx
                .background_spawn(async move { source.hold_if_current(&path) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(p) = this.player.as_mut() else {
                    return;
                };
                let Some(cancelled) = AnalysisCancel::take_cancelled(&mut p.idle_cancel, &token)
                else {
                    return;
                };
                p.idle_task = None;
                if cancelled {
                    p.idle_note = Some("已取消分析".into());
                } else if let Err(reason) = &guard {
                    p.idle_note = Some((*reason).into());
                    p.pauses = None;
                } else if !ready(p)
                    || this.status.active()
                    || p.timeline.checked_savings(&chosen).is_none()
                    || !p.pauses.as_ref().is_some_and(|r| {
                        Arc::ptr_eq(&r.visit, &visit) && r.matches(p) && r.chosen() == chosen
                    })
                {
                    p.idle_note = Some(changed().into());
                } else {
                    p.idle_suggestions = chosen;
                    p.pauses = None;
                    this.edit_cut(Cut::SkipAll, cx);
                    if let Some(p) = &mut this.player {
                        p.idle_suggestions.clear();
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn pause_panel(&self, p: &PlayerState, r: &Review, cx: &Context<Self>) -> Div {
        let candidates = &r.output;
        let n = candidates.spans.len();
        let chosen = r.chosen();
        let savings = p.timeline.checked_savings(&chosen);
        let active = ready(p) && !self.status.active() && p.idle_cancel.is_none();
        let count = chosen.len();
        let protected = candidates.protected;
        let summary = tr_format!(
            "原片时间 · {n} 处候选，另跳过 {protected} 处标记或效果",
            "Source time · {n} candidates, {protected} protected",
            "原片時間 · {n} 處候選，另跳過 {protected} 處標記或效果"
        );
        let row = || div().flex().flex_wrap().items_center().gap_2();
        let mut list = review_panel().child(note(summary)).child(note(pick(
            "按原片首条音轨和画面检测，两侧各保留 180 毫秒。试听按当前音轨设置播放切口前后。",
            "Detected on the first audio and video streams. Each edge keeps 180 ms. Preview follows the current mix.",
            "按原片首條音軌和畫面偵測，兩側各保留 180 毫秒。試聽按目前音軌設定播放切口前後。",
        )));
        if let Some(t) = candidates.unlisted_from {
            let at = stamp(t);
            list = list.child(
                note(tr_format!(
                    "只列前 60 处，{at} 起未列入本次核对。",
                    "Showing 60. Not reviewed from {at}.",
                    "只列前 60 處，{at} 起未列入本次核對。"
                ))
                .text_color(gpui::rgb(general::colors().warning)),
            );
        }
        for (i, span) in candidates
            .spans
            .iter()
            .enumerate()
            .skip(r.page * PAGE)
            .take(PAGE)
        {
            let visit = r.visit.clone();
            let listen = visit.clone();
            let title = format!(
                "{}   {} – {}",
                if r.selected[i] { "☑" } else { "☐" },
                stamp(span.start_ms),
                stamp(span.end_ms)
            );
            list =
                list.child(
                    row()
                        .child(
                            action_button(("pause-pick", i), title.into(), r.selected[i], active)
                                .when(active, |b| {
                                    b.on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(r) = this
                                            .player
                                            .as_mut()
                                            .filter(|p| p.idle_cancel.is_none())
                                            .and_then(|p| p.pauses.as_mut())
                                            .filter(|r| Arc::ptr_eq(&r.visit, &visit))
                                        {
                                            r.selected[i] = !r.selected[i];
                                            cx.notify();
                                        }
                                    }))
                                }),
                        )
                        .child(note(stamp(span.end_ms - span.start_ms)))
                        .child(
                            action_button(
                                ("pause-listen", i),
                                pick("试听切口", "Preview cut", "試聽切口").into(),
                                false,
                                active,
                            )
                            .when(active, |b| {
                                b.on_click(cx.listener(move |this, _, w, cx| {
                                    this.audition_pause(&listen, i, w, cx)
                                }))
                            }),
                        ),
                )
        }
        let pages = n.div_ceil(PAGE);
        if pages > 1 {
            let mut nav = row();
            for (id, label, delta, allowed) in [
                ("pause-prev", "上一页", -1, r.page > 0),
                ("pause-next", "下一页", 1, r.page + 1 < pages),
            ] {
                let visit = r.visit.clone();
                nav = nav.child(action_button(id, tr(label).into(), false, allowed).when(
                    allowed,
                    |b| {
                        b.on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(r) = this
                                .player
                                .as_mut()
                                .and_then(|p| p.pauses.as_mut())
                                .filter(|r| Arc::ptr_eq(&r.visit, &visit))
                            {
                                r.page = r.page.saturating_add_signed(delta).min(pages - 1);
                                cx.notify();
                            }
                        }))
                    },
                ));
            }
            list = list.child(nav.child(note(format!("{} / {pages}", r.page + 1))));
        }
        let detail = if count == 0 {
            pick(
                "默认不选。先试听，再勾选要移除的部分。",
                "Preview and select the cuts to apply.",
                "預設不選。先試聽，再勾選要移除的部分。",
            )
            .to_owned()
        } else if let Some(ms) = savings {
            let time = stamp(ms);
            tr_format!(
                "已选 {count} 处 · 可缩短 {time}",
                "{count} selected · save {time}",
                "已選 {count} 處 · 可縮短 {time}"
            )
        } else {
            tr("最多保留 20 段，每段至少 0.1 秒且不能重叠").to_owned()
        };
        let apply = active && savings.is_some();
        let visit = r.visit.clone();
        list.child(
            row()
                .child(note(detail))
                .child(
                    action_button(
                        "pause-apply",
                        pick("移除所选", "Remove selected", "移除所選").into(),
                        true,
                        apply,
                    )
                    .when(apply, |b| {
                        b.on_click(
                            cx.listener(move |this, _, _, cx| this.apply_pauses(visit.clone(), cx)),
                        )
                    }),
                )
                .child(
                    control("pause-clear", tr("收起"), false).on_click(cx.listener(
                        |this, _, _, cx| {
                            if let Some(p) = this.player.as_mut()
                                && p.idle_cancel.is_none()
                            {
                                p.cancel_audition(cx);
                                p.pauses = None;
                                cx.notify();
                            }
                        },
                    )),
                ),
        )
    }
}

#[test]
fn identical_ranges_after_undo_or_a_mix_change_do_not_revive_an_analysis() {
    let input = PauseInput {
        duration: 8000,
        kept: vec![Clip {
            start: 0,
            end: 8000,
        }],
        protected: vec![],
    };
    let mut draft = Draft::default();
    let analysis = Snapshot::capture(&draft, input.clone());
    assert!(analysis.matches(&draft, &input));

    let mut split = input.clone();
    split.kept = vec![
        Clip {
            start: 0,
            end: 4000,
        },
        Clip {
            start: 4000,
            end: 8000,
        },
    ];
    assert!(!analysis.matches(&draft, &split)); // Handle moved before release.
    draft.changed(); // Commit split.
    draft.changed(); // Undo to the original ranges.
    assert!(!analysis.matches(&draft, &input));

    let applying = Snapshot::capture(&draft, input.clone());
    draft.changed(); // Mute a track, without changing the retained ranges.
    assert!(!applying.matches(&draft, &input));
}

#[test]
fn cancelled_is_captured_before_guard_cleanup_and_stale_jobs_leave_the_slot_intact() {
    for cancelled in [false, true] {
        let current = Arc::new(AtomicBool::new(false));
        let stale = Arc::new(AtomicBool::new(false));
        let mut slot = Some(AnalysisCancel(current.clone()));
        assert_eq!(AnalysisCancel::take_cancelled(&mut slot, &stale), None);
        assert!(slot.is_some() && !current.load(Ordering::Acquire));
        current.store(cancelled, Ordering::Release);
        assert_eq!(
            AnalysisCancel::take_cancelled(&mut slot, &current),
            Some(cancelled)
        );
        assert!(slot.is_none() && current.load(Ordering::Acquire));
        assert_eq!(AnalysisCancel::take_cancelled(&mut slot, &current), None);
    }
}

#[test]
fn audition_clips_to_the_current_retained_span_on_each_side() {
    let clips = [
        Clip {
            start: 500,
            end: 6000,
        },
        Clip {
            start: 8000,
            end: 14000,
        },
    ];
    let span = |start_ms, end_ms| IdleSuggestion { start_ms, end_ms };
    assert_eq!(
        sides(&clips, &span(680, 5820)),
        Some((
            Clip {
                start: 500,
                end: 680
            },
            Clip {
                start: 5820,
                end: 6000
            }
        ))
    );
    assert_eq!(
        sides(&clips, &span(9500, 11140)),
        Some((
            Clip {
                start: 8200,
                end: 9500
            },
            Clip {
                start: 11140,
                end: 12440
            }
        ))
    );
    assert_eq!(sides(&clips, &span(5000, 9000)), None);
}
