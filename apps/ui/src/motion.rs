//! Non-essential GPUI transitions only. Leave timing of capture, playback,
//! hotkeys, transient messages and native menus to their existing owners.
use gpui::{App, Bounds, Div, ElementId, EntityId, Pixels, Rgba, Stateful, Window, WindowId,
    div, px, prelude::*};
use std::{cell::{Cell, RefCell}, rc::Rc, time::Instant};
use highlighter_host::settings::{REDUCE_MOTION, enabled};
use std::{ptr::addr_of_mut, time::Duration};
use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW};
#[cfg(all(test, todo_view_tests))]
mod fixture;

fn windows_allows_motion() -> bool {
    let mut animated = 0i32;
    // Always read contrast, even when client animations are already off.
    let contrast = platform_win::appearance::contrast_mode();
    crate::tones::use_system_colors(contrast == Some(true));
    let allowed = unsafe {
        SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, addr_of_mut!(animated).cast(), 0)
    } != 0;
    contrast == Some(false) && allowed && animated != 0
}

pub(crate) fn refresh(cx: &mut App) {
    cx.set_reduce_motion(!windows_allows_motion() || enabled(REDUCE_MOTION));
    crate::palette::invalidate();
    if cx.reduce_motion() { FRAMES.with_borrow_mut(Vec::clear); }
}

#[derive(Clone, Copy)]
pub(crate) enum Effect {
    Section,
    Chart,
    Drawer,
    Search,
    Overlay,
    Menu,
    Feedback,
}

// Multiple visible rows often belong to the same view. Enqueue at most one
// frame callback per window, with bounded work even during fast pointer input.
struct FrameBatch {
    window: WindowId,
    requests: u8,
    owners: Vec<EntityId>,
}

thread_local! {
    static FRAMES: RefCell<Vec<FrameBatch>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn frame(w: &Window) -> bool {
    if !w.is_window_active() { return false; }
    let id = w.window_handle().window_id();
    let owner = w.current_view();
    FRAMES.with_borrow_mut(|frames| {
        if let Some(batch) = frames.iter_mut().find(|batch| batch.window == id) {
            // Count effects, including multiple rows owned by the same view.
            // Deduplicate only the notifications, not the animation budget.
            if batch.requests >= 8 { return false; }
            batch.requests += 1;
            if !batch.owners.contains(&owner) { batch.owners.push(owner); }
            return true;
        }
        // A window may have closed between frames.
        if frames.len() >= 8 { frames.remove(0); }
        frames.push(FrameBatch { window: id, requests: 1, owners: vec![owner] });
        w.on_next_frame(move |_, cx| {
            let batch = FRAMES.with_borrow_mut(|frames| {
                frames.iter().position(|batch| batch.window == id).map(|i| frames.swap_remove(i).owners)
            });
            if let Some(views) = batch {
                for view in views { cx.notify(view); }
            }
        });
        true
    })
}

#[derive(gpui::IntoElement)]
pub(crate) struct Reveal<E: Styled + IntoElement + 'static> {
    element: E,
    id: ElementId,
    effect: Effect,
}

pub(crate) fn enter<E: Styled + IntoElement + 'static>(
    element: E, id: impl Into<ElementId>, effect: Effect,
) -> Reveal<E> {
    Reveal { element, id: id.into(), effect }
}

struct Entered(Option<Instant>);

impl Effect {
    // Start with readable content, even on the first frame of a nested menu.
    // Returning None after the deadline also stops new frame requests.
    fn opacity(self, elapsed: Duration) -> Option<f32> {
        let (ms, start) = match self {
            Self::Section => (110., 0.90),
            Self::Chart => (120., 0.84),
            Self::Drawer => (110., 0.84),
            Self::Search => (90., 0.85),
            Self::Overlay => (125., 0.84),
            Self::Menu => (85., 0.88),
            Self::Feedback => (100., 0.85),
        };
        let t = elapsed.as_secs_f32() * 1000. / ms;
        (t < 1.).then(|| 1. - (1. - start) * (1. - t).powi(3))
    }
}

#[test]
fn transitions_are_monotonic_and_stop_requesting_frames_after_the_deadline() {
    for effect in [Effect::Section, Effect::Chart, Effect::Drawer,
                   Effect::Search, Effect::Overlay, Effect::Menu, Effect::Feedback] {
        let mut previous = 0.8;
        for ms in 0..=125 {
            let opacity = effect.opacity(Duration::from_millis(ms)).unwrap_or(1.);
            assert!((previous..=1.).contains(&opacity));
            previous = opacity;
        }
        assert_eq!(effect.opacity(Duration::from_millis(125)), None);
    }
}

impl<E: Styled + IntoElement + 'static> gpui::RenderOnce for Reveal<E> {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        // Keep live controls at their final coordinates from the first frame.
        let opacity = w.with_global_id(self.id, |id, w| {
            w.with_element_state(id, |prev: Option<Entered>, w| {
                let state = prev.unwrap_or_else(|| Entered(Some(Instant::now())));
                if !cx.reduce_motion()
                    && let Some(at) = state.0
                    && let Some(alpha) = self.effect.opacity(at.elapsed())
                    && frame(w)
                {
                    return (alpha, state);
                }
                (1., Entered(None))
            })
        });
        self.element.opacity(opacity)
    }
}

// Only retain geometry on dismissal. No old content, focus handles, passwords,
// hitboxes or callbacks survive in the decorative exit layer.
#[derive(Clone, Default)]
pub(crate) struct Trail(Rc<Cell<Option<(Bounds<Pixels>, Option<Instant>)>>>);

impl Trail {
    pub(crate) fn track<D: Styled + ParentElement>(&self, panel: D) -> D {
        let slot = self.0.clone();
        panel.child(gpui::canvas(move |bounds, _, _| slot.set(Some((bounds, None))),
            |_, _, _, _| {}).absolute().top_0().left_0().size_full())
    }

    pub(crate) fn clear(&self) { self.0.set(None); }

    pub(crate) fn exit(&self, open: bool, ms: f32, color: Rgba) -> Option<gpui::Deferred> {
        if open { return None; }
        let (bounds, start) = self.0.get()?;
        let at = start.unwrap_or_else(Instant::now);
        self.0.set(Some((bounds, Some(at))));
        let slot = self.0.clone();
        let paint = gpui::canvas(|_, _, _| (), move |area, _, w, cx| {
            let t = at.elapsed().as_secs_f32() * 1000. / ms;
            if t >= 1. || cx.reduce_motion() || !frame(w) {
                slot.set(None);
                return;
            }
            let alpha = (1. - t * t) * 0.20;
            w.paint_quad(gpui::quad(area, crate::home::general::edge(8.), color.alpha(alpha),
                px(1.), color.alpha(alpha), Default::default()));
        }).w(bounds.size.width).h(bounds.size.height);
        Some(gpui::deferred(gpui::anchored().position(bounds.origin).child(paint)).priority(1))
    }
}

// A timestamp belongs to the accepted data change, never to a recycled row.
#[derive(Default, Clone, Copy)]
pub(crate) struct Pulse(Option<Instant>);

impl Pulse {
    pub(crate) fn start(&mut self, cx: &App) {
        self.0 = (!cx.reduce_motion()).then(Instant::now);
    }

    pub(crate) fn row<D: Styled + ParentElement>(&self, row: D, color: Rgba, ms: f32) -> D {
        let Some(at) = self.0.filter(|t| t.elapsed().as_secs_f32() * 1000. < ms) else { return row };
        row.relative().child(gpui::canvas(|_, _, _| (), move |bounds, _, w, cx| {
            let t = at.elapsed().as_secs_f32() * 1000. / ms;
            if t < 1. && !cx.reduce_motion() && frame(w) {
                w.paint_quad(gpui::quad(bounds, crate::home::general::edge(6.), color.alpha(0.15 * (1. - t)),
                    px(1.), color.alpha(0.6 * (1. - t)), Default::default()));
            }
        }).absolute().top_0().left_0().size_full())
    }
}

struct Hover {
    value: f32,
    from: f32,
    target: f32,
    changed: Instant,
}

/// Use the same contrast-preserving fills as the task and native toolbars.
/// A translucent film over the label would reduce its contrast on custom accents.
pub(crate) fn primary(
    button: Stateful<Div>, hover: Rgba, pressed: Rgba, ink: Rgba,
) -> Stateful<Div> {
    button.hover(move |v| {
        let v = v.bg(hover);
        if hover == pressed { v.border_color(ink) } else { v }
    })
        .active(move |v| v.bg(pressed).border_color(ink))
        .focus_visible(move |v| v.border_color(ink))
}

/// Small buttons share the hover tint. Native press and focus styles still
/// apply on the input frame. The non-blocking hitbox respects occluding menus.
pub(crate) fn interactive(button: Stateful<Div>, tint: Rgba, radius: Pixels) -> Stateful<Div> {
    button.relative().hover(|s| s).child(gpui::canvas(
        |bounds, w, _| w.insert_hitbox(bounds, gpui::HitboxBehavior::Normal),
        move |bounds, hit, w, cx| {
            let target = if hit.is_hovered(w) { 1. } else { 0. };
            let amount = w.with_global_id("hover-fill".into(), |id, w| {
                w.with_element_state(id, |state: Option<Hover>, w| {
                    let now = Instant::now();
                    let mut state = state.unwrap_or(Hover { value: 0., from: 0., target: 0., changed: now });
                    if target != state.target {
                        state.from = state.value;
                        state.target = target;
                        state.changed = now;
                    }
                    let t = now.duration_since(state.changed).as_secs_f32() * 1000.
                        / if target > 0. { 80. } else { 60. };
                    state.value = if !cx.reduce_motion() && state.value != target && t < 1. && frame(w) {
                        let f = if target > 0. { t * t * (3. - 2. * t) } else { t };
                        state.from + (target - state.from) * f
                    } else { target };
                    (state.value, state)
                })
            });
            if amount > 0. {
                let contrast = crate::tones::high_contrast();
                w.paint_quad(gpui::quad(bounds.inset(px(1.)), radius,
                    tint.alpha(if contrast { 0. } else { amount * 0.09 }),
                    px(if contrast { 1. } else { 0. }), tint, Default::default()));
            }
        },
    ).absolute().top_0().left_0().size_full())
}

// One cancellable wakeup, not a polling loop. Keep the placeholder's slot
// stable for quick loads, including when reduced motion is requested.
#[derive(Default)]
pub(crate) struct Waiting(Option<(Instant, gpui::Task<()>)>);

impl Waiting {
    pub(crate) fn visible<T: 'static>(&mut self, busy: bool, cx: &mut Context<T>) -> bool {
        if !busy {
            self.0 = None;
            return false;
        }
        // The comparison and the single wakeup must share the same clock.
        let clock = cx.background_executor();
        if let Some((deadline, _)) = &self.0 { return clock.now() >= *deadline; }
        let delay = Duration::from_millis(150);
        let deadline = clock.now() + delay;
        let wait = clock.timer(delay);
        self.0 = Some((deadline, cx.spawn(async move |owner, cx| {
            wait.await;
            let _ = owner.update(cx, |_, cx| cx.notify());
        })));
        false
    }
}

/// Call only after a successful commit. Warnings, partial writes and failures
/// are rendered by the owner and have no expiration timer.
#[derive(Default)]
pub(crate) struct Receipt(Option<(&'static str, Instant, gpui::Task<()>)>);

impl Receipt {
    pub(crate) fn confirm<T: 'static>(&mut self, label: &'static str, cx: &mut Context<T>) {
        let at = cx.background_executor().now();
        let wait = cx.background_executor().timer(Duration::from_millis(1900));
        self.0 = Some((label, at, cx.spawn(async move |owner, cx| {
            wait.await;
            let _ = owner.update(cx, |_, cx| cx.notify());
        })));
        crate::input::notify_after_edit(cx);
    }

    pub(crate) fn clear(&mut self) { self.0 = None; }

    /// A confirmation must not resize a form, displace the action that triggered
    /// it, or become invisible when that form is scrolled away from its header.
    pub(crate) fn view(&self, w: &Window, cx: &App) -> Option<Stateful<Div>> {
        let (label, at, _) = self.0.as_ref()?;
        let ms = cx.background_executor().now().duration_since(*at).as_secs_f32() * 1000.;
        let opacity = if cx.reduce_motion() {
            if ms >= 1900. { return None; }
            1.
        } else if ms < 100. {
            if frame(w) { 1. - (1. - ms / 100.).powi(3) } else { 1. }
        } else if ms < 1900. {
            1.
        } else if ms < 2000. && frame(w) {
            (2000. - ms) / 100.
        } else {
            return None;
        };
        let text = platform_win::locale::tr(label);
        let size = w.viewport_size();
        let t = crate::home::general::colors();
        let notice = div().id("save-confirmed").debug_selector(|| "save-confirmed".into())
            .role(gpui::Role::Status).aria_label(text)
            .max_w((size.width - px(48.)).clamp(px(1.), px(460.)))
            .opacity(opacity).flex().items_center().gap(px(8.)).px(px(10.)).py(px(6.))
            .rounded(crate::home::general::edge(8.)).border_1().border_color(gpui::rgb(t.divider))
            .bg(gpui::rgb(t.surface)).shadow_sm().text_size(px(13.)).text_color(gpui::rgb(t.success))
            .child(crate::home::fluent("\u{e73e}", 12.).flex_none())
            .child(div().min_w_0().child(text));
        Some(notice.absolute().right(px(24.)).bottom(px(20.)))
    }
}

#[derive(gpui::IntoElement)]
pub(crate) struct Progress(pub f32);

struct Reading { from: f32, value: f32, target: f32, at: Instant }

impl gpui::RenderOnce for Progress {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let target = self.0.clamp(0., 1.);
        let value = w.with_global_id("scan-percentage".into(), |id, w| {
            w.with_element_state(id, |previous: Option<Reading>, w| {
                let now = Instant::now();
                let mut state = previous.unwrap_or(Reading { from: target, target, value: target, at: now });
                if state.target != target {
                    state.from = state.value;
                    state.target = target;
                    state.at = now;
                }
                let t = now.duration_since(state.at).as_secs_f32() / 0.08;
                // A reset starts a new job. Completion must be immediate too.
                state.value = if !cx.reduce_motion() && target > state.value && target < 1. && t < 1. && frame(w) {
                    state.from + t * (target - state.from)
                } else { target };
                (state.value, state)
            })
        });
        div().h_full().rounded_full().bg(crate::home::field_focus_color()).w(gpui::relative(value))
    }
}


mod controls;
pub(crate) use controls::{Fold, Indicator, lift, chevron, fraction};
