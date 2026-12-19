//! Non-essential GPUI transitions only. Leave timing of capture, playback,
//! hotkeys, transient messages and native menus to their existing owners.
use gpui::{App, Bounds, Div, ElementId, EntityId, Pixels, Rgba, Stateful, Window, WindowId,
    div, px, prelude::*};
use std::{cell::{Cell, RefCell}, rc::Rc, time::Instant};
use highlighter_host::settings::{REDUCE_MOTION, enabled};
use std::{mem::size_of, ptr::addr_of_mut, time::Duration};
use windows_sys::Win32::UI::{
    Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
    WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SPI_GETHIGHCONTRAST, SystemParametersInfoW},
};

fn windows_allows_motion() -> bool {
    let mut animated = 0i32;
    let mut contrast = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    // Always read contrast, even when client animations are already off.
    let known = unsafe {
        SystemParametersInfoW(SPI_GETHIGHCONTRAST, contrast.cbSize, addr_of_mut!(contrast).cast(), 0)
    } != 0;
    let high_contrast = known && contrast.dwFlags & HCF_HIGHCONTRASTON != 0;
    crate::tones::use_system_colors(high_contrast);
    let allowed = unsafe {
        SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, addr_of_mut!(animated).cast(), 0)
    } != 0;
    known && !high_contrast && allowed && animated != 0
}

pub(crate) fn refresh(cx: &mut App) {
    cx.set_reduce_motion(!windows_allows_motion() || enabled(REDUCE_MOTION));
    crate::palette::invalidate();
    if cx.reduce_motion() { FRAMES.with_borrow_mut(Vec::clear); }
}

#[derive(Clone, Copy)]
pub(crate) enum Effect {
    Page,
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
    entry_y: f32,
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
        frames.push(FrameBatch { window: id, requests: 1, entry_y: 0., owners: vec![owner] });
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

// The current frame owns this offset. It disappears along with the frame
// callback, including when the last frame settles or motion is disabled.
pub(crate) fn entry_y(w: &Window) -> f32 {
    let id = w.window_handle().window_id();
    FRAMES.with_borrow(|frames| frames.iter()
        .find(|batch| batch.window == id).map_or(0., |batch| batch.entry_y))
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

impl<E: Styled + IntoElement + 'static> gpui::RenderOnce for Reveal<E> {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let (ms, start) = match self.effect {
            Effect::Page => (225., 0.46),
            Effect::Section => (185., 0.55),
            Effect::Chart => (180., 0.48),
            Effect::Drawer => (235., 0.45),
            Effect::Search => (175., 0.32),
            Effect::Overlay => (190., 0.30),
            Effect::Menu => (92., 0.25),
            Effect::Feedback => (100., 0.85),
        };
        let progress = w.with_global_id(self.id, |id, w| {
            w.with_element_state(id, |prev: Option<Entered>, w| {
                let state = prev.unwrap_or_else(|| Entered(Some(Instant::now())));
                if !cx.reduce_motion() && let Some(at) = state.0 {
                    let t = at.elapsed().as_secs_f32() * 1000. / ms;
                    if t < 1. && frame(w) {
                        return (1. - (1. - t).powi(3), state);
                    }
                }
                (1., Entered(None))
            })
        });
        let delta = 1. - progress;
        let item = self.element.opacity(start + (1. - start) * progress);
        // Move layout and pointer targets together. Menus stay at the cursor.
        match self.effect {
            Effect::Page | Effect::Section => {
                let travel = if matches!(self.effect, Effect::Page) { 13. } else { 7. };
                let y = travel * delta;
                if y > 0. {
                    let id = w.window_handle().window_id();
                    FRAMES.with_borrow_mut(|frames| {
                        if let Some(batch) = frames.iter_mut().find(|batch| batch.window == id) {
                            batch.entry_y += y;
                        }
                    });
                }
                item.relative().top(px(y))
            }
            Effect::Drawer => item.left(px(-38. * delta)),
            Effect::Chart => item.relative().top(px(4. * delta)),
            Effect::Search => item.top(px(46. - 10. * delta)),
            _ => item,
        }
    }
}

// Only retain geometry on dismissal. No old content, focus handles, passwords,
// hitboxes or callbacks survive in the decorative exit layer.
#[derive(Default)]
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
            w.paint_quad(gpui::quad(area, px(8.), color.alpha(alpha),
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
                w.paint_quad(gpui::quad(bounds, px(6.), color.alpha(0.15 * (1. - t)),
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
        if let Some((at, _)) = &self.0 { return at.elapsed() >= Duration::from_millis(150); }
        let at = Instant::now();
        let wait = cx.background_executor().timer(Duration::from_millis(150));
        self.0 = Some((at, cx.spawn(async move |owner, cx| {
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
        let at = Instant::now();
        let wait = cx.background_executor().timer(Duration::from_millis(1900));
        self.0 = Some((label, at, cx.spawn(async move |owner, cx| {
            wait.await;
            let _ = owner.update(cx, |_, cx| cx.notify());
        })));
        cx.notify();
    }

    pub(crate) fn clear(&mut self) { self.0 = None; }

    pub(crate) fn view(&self, w: &Window, cx: &App) -> Option<Stateful<Div>> {
        let (label, at, _) = self.0.as_ref()?;
        let ms = at.elapsed().as_secs_f32() * 1000.;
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
        let text = platform_win::locale::tr(*label);
        Some(div().id("save-confirmed").role(gpui::Role::Status).aria_label(text)
            .opacity(opacity).flex().items_center().gap(px(8.)).px(px(10.)).py(px(6.))
            .text_size(px(13.)).text_color(crate::home::panel_color(0x36865e))
            .child("✓").child(text))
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
