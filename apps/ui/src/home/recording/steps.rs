//! A recording editor subview. Text and proof tokens live only in this visit.
//! Retain one rendered frame and never decode an excluded marker automatically.
use super::*;
use host_recording::{Clip, FrameSource, StepExport, StepProof, StepSpec};
use std::path::PathBuf;

mod panel;
mod write;

struct Marker {
    time: u64,
    retained: bool,
    included: bool,
    description: String,
    approved: Option<StepProof>,
}

fn markers(times: &[u64], clips: &[Clip]) -> Vec<Marker> {
    times
        .iter()
        .map(|&time| {
            let retained = clips.iter().any(|clip| clip.contains(time));
            Marker {
                time,
                retained,
                included: retained,
                description: String::new(),
                approved: None,
            }
        })
        .collect()
}

fn pending(rows: &[Marker], start: usize) -> Option<usize> {
    (start..rows.len())
        .chain(0..start.min(rows.len()))
        .find(|&i| rows[i].included && rows[i].approved.is_none())
}

#[derive(PartialEq, Eq)]
enum Phase {
    Edit,
    Confirm,
    Picking,
    Writing,
    Failed,
    Saved(PathBuf),
}

pub(super) struct Review {
    rows: Vec<Marker>,
    at: usize,
    field: Entity<input::TextInput>,
    source: Option<FrameSource>,
    image: Option<Arc<gpui::RenderImage>>,
    proof: Option<StepProof>,
    loading: bool,
    phase: Phase,
    discard: bool,
    error: Option<&'static str>,
    resume: Option<StepExport>,
    progress: Arc<AtomicU32>,
    cancel: Arc<AtomicBool>,
    visit: Arc<()>,
}

impl Drop for Review {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl Review {
    pub(super) fn writing(&self) -> bool {
        matches!(self.phase, Phase::Writing | Phase::Picking)
    }
    fn count(&self) -> usize {
        self.rows.iter().filter(|m| m.included).count()
    }
    fn checked(&self) -> usize {
        self.rows
            .iter()
            .filter(|m| m.included && m.approved.is_some())
            .count()
    }
    fn capture(&mut self, cx: &gpui::App) -> bool {
        let edit = self.field.read(cx);
        if edit.composing() {
            return false;
        }
        let value = edit.query();
        if value.chars().count() > 4096 {
            self.error = Some("每步说明最多 4096 个字符");
            return false;
        }
        let m = &mut self.rows[self.at];
        if value != m.description {
            m.description = value.to_owned();
            m.approved = None;
        }
        true
    }
    fn clear(&mut self, cx: &mut gpui::App) {
        self.proof = None;
        if let Some(image) = self.image.take() {
            cx.drop_image(image, None);
        }
    }
    pub(super) fn dirty(&self, cx: &gpui::App) -> bool {
        !matches!(self.phase, Phase::Saved(_))
            && (self
                .rows
                .iter()
                .any(|m| !m.description.is_empty() || m.approved.is_some())
                || !self.field.read(cx).query().is_empty())
    }
}

fn sample(
    path: &str,
    known: Option<FrameSource>,
    at: u64,
) -> Result<(StepProof, image::RgbaImage), &'static str> {
    let origin = match known {
        Some(id) => id,
        None => FrameSource::read(path)?,
    };
    let (proof, bytes) = StepProof::preview(origin.at(at), path)?;
    let frame = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .map_err(|_| "无法读取原片帧")?;
    let mut pixels = if frame.width() > 1600 || frame.height() > 1000 {
        frame.thumbnail(1600, 1000).into_rgba8()
    } else {
        frame.into_rgba8()
    };
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Ok((proof, pixels))
}

fn field(w: &mut Window, cx: &mut Context<Page>, text: String) -> Entity<input::TextInput> {
    let field = input::field(cx, w, "步骤说明", "写下这一步的操作（可选）", 0, text);
    cx.observe(&field, |_, _, cx| cx.notify()).detach();
    field
}

impl Page {
    fn steps(&self) -> Option<&Review> {
        self.player.as_ref()?.steps.as_ref()
    }
    fn steps_mut(&mut self) -> Option<&mut Review> {
        self.player.as_mut()?.steps.as_mut()
    }
    pub(super) fn open_steps(
        &mut self,
        owner: &Arc<[u64]>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.player.as_mut() else {
            return;
        };
        if p.steps.is_some()
            || p.exporting
            || p.markers.is_empty()
            || self.status.active()
            || !Arc::ptr_eq(owner, &p.markers)
            || self.rename.is_some()
            || p.timeline.dragging()
            || p.pick_zoom.is_some()
            || p.time_fields.is_some()
            || p.audio.prompt.is_some()
            || p.pin_task.is_some()
            || p.draft.blocked
            || p.draft.saving
        {
            return;
        }
        let rows = markers(&p.markers, &p.timeline.clips);
        let at = pending(&rows, 0).unwrap_or(0);
        let source = p.presented.map(|p| p.source);
        p.position_ms = player_position(p);
        p.playing = false;
        p.play_started = None;
        p.stop_preview(cx);
        p.clear_image(cx);
        p.steps = Some(Review {
            rows,
            at,
            field: field(w, cx, String::new()),
            source,
            image: None,
            proof: None,
            loading: false,
            phase: Phase::Edit,
            discard: false,
            error: None,
            resume: None,
            progress: Default::default(),
            cancel: Default::default(),
            visit: Arc::new(()),
        });
        self.scroll.set_offset(gpui::point(px(0.), px(0.)));
        self.picker.close();
        w.focus(&self.focus, cx);
        self.load_step(cx);
        cx.notify();
    }

    fn load_step(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.player.as_ref() else {
            return;
        };
        let path = p.target.path.clone();
        let Some(s) = self.steps_mut() else { return };
        if s.phase != Phase::Edit || s.loading {
            return;
        }
        s.clear(cx);
        s.error = None;
        let m = &s.rows[s.at];
        if !m.included {
            cx.notify();
            return;
        }
        let time = m.time;
        let known = s.source;
        let visit = s.visit.clone();
        s.loading = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { sample(&path, known, time) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(s) = this.steps_mut() else { return };
                if !Arc::ptr_eq(&s.visit, &visit) || s.rows[s.at].time != time {
                    return;
                }
                s.loading = false;
                match result {
                    Ok((proof, pixels)) => {
                        if s.rows[s.at].approved.is_some_and(|old| old != proof) {
                            s.rows[s.at].approved = None;
                        }
                        s.source = Some(proof.point.source);
                        s.proof = Some(proof);
                        s.image = Some(Arc::new(gpui::RenderImage::new([image::Frame::new(
                            pixels,
                        )])));
                    }
                    Err(reason) => {
                        s.rows[s.at].approved = None;
                        s.error = Some(reason);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn select_step(&mut self, at: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.steps_mut() else { return };
        if s.loading || s.phase != Phase::Edit || at >= s.rows.len() || !s.capture(cx) {
            cx.notify();
            return;
        }
        s.at = at;
        s.field = field(w, cx, s.rows[at].description.clone());
        w.focus(&self.focus, cx);
        self.load_step(cx);
    }

    fn approve_step(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.steps_mut() else { return };
        let Some(proof) = s.proof else { return };
        if s.phase != Phase::Edit
            || s.loading
            || !s.rows[s.at].included
            || s.discard
            || s.rows[s.at].time != proof.point.time_ms()
            || !s.capture(cx)
        {
            cx.notify();
            return;
        }
        s.rows[s.at].approved = Some(proof);
        s.error = None;
        if let Some(next) = pending(&s.rows, s.at + 1) {
            self.select_step(next, w, cx);
        } else {
            w.focus(&self.focus, cx);
            cx.notify();
        }
    }

    pub(super) fn end_steps(&mut self, discard: bool, cx: &mut Context<Self>) -> bool {
        let Some(s) = self.steps_mut() else {
            return false;
        };
        if s.writing() {
            self.message = Some("请等待导出完成或先取消导出".into());
            cx.notify();
            return true;
        }
        if !discard && s.dirty(cx) {
            s.discard = true;
            self.scroll.set_offset(gpui::point(px(0.), px(0.)));
            cx.notify();
            return true;
        }
        if let Some(p) = self.player.as_mut()
            && let Some(mut s) = p.steps.take()
        {
            s.clear(cx);
            s.clear_resume(cx);
            let at = p.position_ms;
            self.message = None;
            self.player_seek_to(at, cx);
            self.scroll.set_offset(gpui::point(px(0.), px(0.)));
        }
        cx.notify();
        true
    }

    pub(super) fn step_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(s) = self.steps() else { return false };
        let key = event.keystroke.key.as_str();
        let focused = s.field.read(cx).focus_handle(cx).is_focused(w);
        if focused && s.field.read(cx).composing() {
            return false;
        }
        if key == "escape" {
            if s.discard {
                self.steps_mut().unwrap().discard = false;
                cx.notify();
            } else if s.phase == Phase::Confirm {
                self.steps_mut().unwrap().phase = Phase::Edit;
                cx.notify();
            } else {
                self.end_steps(false, cx);
            }
            return true;
        }
        if s.discard || s.phase != Phase::Edit || event.keystroke.modifiers.modified() {
            return false;
        }
        if key == "enter" && focused {
            self.approve_step(w, cx);
            return true;
        }
        if !focused && matches!(key, "left" | "right") {
            let next = if key == "left" {
                s.at.saturating_sub(1)
            } else {
                (s.at + 1).min(s.rows.len() - 1)
            };
            if next != s.at {
                self.select_step(next, w, cx);
            }
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_start_inside_kept_ranges_and_visit_the_next_unchecked_marker() {
        let clips = vec![
            Clip { start: 0, end: 500 },
            Clip {
                start: 1500,
                end: 2500,
            },
        ];
        let times = [0, 480, 500, 700, 1300, 1500, 2300, 2500];
        let mut rows = markers(&times, &clips);
        assert_eq!(
            rows.iter()
                .filter(|m| m.included)
                .map(|m| m.time)
                .collect::<Vec<_>>(),
            [0, 480, 1500, 2300]
        );
        assert_eq!(pending(&rows, 2), Some(5));
        assert_eq!(pending(&rows, 7), Some(0));
        rows[3].included = true;
        assert!(!rows[3].retained);
        assert_eq!(pending(&rows, 2), Some(3));
        assert_eq!(clips[0].end, 500);
        assert!(markers(&times, &[]).iter().all(|m| !m.included));
        assert_eq!(pending(&[], 0), None);
    }

    #[test]
    #[ignore = "requires HIGHLIGHTER_TEST_FFMPEG and a local numbered clip"]
    fn steps_reuse_a_source_and_show_distinct_original_frames() {
        let path = std::env::var("HN_NUMBERED_CLIP").unwrap();
        let (a, first) = sample(&path, None, 480).unwrap();
        let (b, next) = sample(&path, Some(a.point.source), 1300).unwrap();
        assert_eq!(first.dimensions(), (160, 90));
        assert_eq!(b.point.time_ms(), 1300);
        assert!(first.as_raw() != next.as_raw());
    }
}
