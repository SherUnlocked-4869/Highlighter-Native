//! Membership lives only on a pin's current identity. A drag or key step
//! freezes offsets temporarily. Zoom, opacity, recovery and export stay local.
use super::*;
use std::cell::Cell;

mod menu;
pub(super) use menu::append as menu;

type Pins = HashMap<HWND, Canvas>;
thread_local! {
    static SELECTED: Cell<Option<u64>> = const { Cell::new(None) };
    static LEADER: Cell<HWND> = const { Cell::new(null_mut()) };
    static MOVE: Cell<Option<Move>> = const { Cell::new(None) };
}

fn available(hwnd: HWND, c: &Canvas) -> bool {
    motion::ordinary(c)
        && !session::hidden(hwnd)
        && !live::pointer_zoom(hwnd)
        && unsafe { IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 }
}

fn ungroup(pins: &mut Pins, group: u64) {
    for c in pins
        .values_mut()
        .filter(|c| c.editor.pin.group == Some(group))
    {
        if SELECTED.get() == Some(c.editor.pin.id) {
            SELECTED.set(None);
        }
        c.editor.pin.group = None;
    }
}

fn count(pins: &Pins, group: u64) -> usize {
    pins.values()
        .filter(|c| c.editor.pin.group == Some(group))
        .count()
}

fn remove(pins: &mut Pins, id: u64, group: Option<u64>) {
    if SELECTED.get() == Some(id) {
        SELECTED.set(None);
    }
    if let Some(group) = group
        && count(pins, group) < 2
    {
        ungroup(pins, group);
    }
}

pub(in crate::surface) fn retire(pin: &Info) {
    CANVASES.with_borrow_mut(|pins| remove(pins, pin.id, pin.group));
}

#[derive(Clone, Copy)]
struct Member {
    window: HWND,
    id: u64,
    area: Area,
}

impl Member {
    fn new(window: HWND, c: &Canvas) -> Self {
        Self {
            window,
            id: c.editor.pin.id,
            area: c.screen,
        }
    }

    fn matches(self, c: &Canvas, group: u64) -> bool {
        c.pinned
            && c.editor.pin.id == self.id
            && c.editor.pin.group == Some(group)
            && c.pass.interactive()
            && !c.editor.pin.batch_hidden
            && !c.editor.recognition.occupies_pin()
            && c.screen == self.area
    }

    fn current(self, group: u64) -> bool {
        CANVASES.with_borrow(|pins| {
            pins.get(&self.window)
                .is_some_and(|c| self.matches(c, group) && available(self.window, c))
        })
    }
}

struct Move {
    group: u64,
    anchor: Member,
    others: Vec<Member>,
    next: Option<Area>,
}

pub(in crate::surface) struct Link;

impl Drop for Link {
    fn drop(&mut self) {
        cancel_move();
    }
}

pub(in crate::surface) fn leading(hwnd: HWND) -> bool {
    LEADER.get() == hwnd
}

pub(in crate::surface) fn cancel_move() {
    LEADER.set(null_mut());
    MOVE.set(None);
}

pub(in crate::surface) fn link(hwnd: HWND) -> Option<Link> {
    if !LEADER.get().is_null() {
        return None;
    }
    let batch = CANVASES.with_borrow(|pins| {
        let c = pins.get(&hwnd)?;
        let group = c.editor.pin.group?;
        if !available(hwnd, c) {
            return None;
        }
        let others: Vec<_> = pins
            .iter()
            .filter(|(other, pin)| {
                **other != hwnd && pin.editor.pin.group == Some(group) && available(**other, pin)
            })
            .map(|(&other, pin)| Member::new(other, pin))
            .collect();
        (!others.is_empty()).then(|| Move {
            group,
            anchor: Member::new(hwnd, c),
            others,
            next: None,
        })
    })?;
    LEADER.set(hwnd);
    MOVE.set(Some(batch));
    Some(Link)
}

fn offset(a: Area, (dx, dy): Pt) -> Option<Area> {
    Some(Area {
        x: a.x.checked_add(dx)?,
        y: a.y.checked_add(dy)?,
        ..a
    })
}

fn delta(origin: Area, target: Area) -> Option<Pt> {
    Some((
        target.x.checked_sub(origin.x)?,
        target.y.checked_sub(origin.y)?,
    ))
}

// Limit the entire group to one common displacement. On a staggered
// desktop the nearest work area can change as we shorten a step, so
// validate the final placement of every pin, including the anchor.
fn bounded(
    anchor: Area,
    target: Area,
    others: &[Member],
    limit: impl Fn(Area) -> Option<Area>,
) -> Option<Area> {
    let shorten = |requested: i32, allowed: i32| allowed.clamp(requested.min(0), requested.max(0));
    let requested = delta(anchor, target)?;
    let mut step = requested;
    for member in others {
        // Choose each nearest monitor from the same original request. The
        // hash map's iteration order must not change the group's placement.
        let actual = limit(offset(member.area, requested)?)?;
        let available = delta(member.area, actual)?;
        step = (shorten(step.0, available.0), shorten(step.1, available.1));
    }
    for a in std::iter::once(anchor).chain(others.iter().map(|m| m.area)) {
        let requested = offset(a, step)?;
        if limit(requested)? != requested {
            return None;
        }
    }
    offset(anchor, step)
}

pub(in crate::surface) fn constrain(hwnd: HWND, proposed: Area) -> Area {
    if !leading(hwnd) {
        return proposed;
    }
    let Some(mut batch) = MOVE.take() else {
        return proposed;
    };
    if !CANVASES.with_borrow(|pins| {
        pins.get(&hwnd)
            .is_some_and(|c| batch.anchor.matches(c, batch.group))
    }) {
        cancel_move();
        return proposed;
    }
    batch.others.retain(|m| m.current(batch.group));
    let target = bounded(
        batch.anchor.area,
        proposed,
        &batch.others,
        placement::pin_target,
    )
    .unwrap_or(batch.anchor.area);
    batch.next = Some(target);
    MOVE.set(Some(batch));
    target
}

pub(in crate::surface) fn moved(hwnd: HWND, point: Pt) {
    if !leading(hwnd) {
        return;
    }
    // Take the batch out of thread-local storage across all synchronous
    // WM_WINDOWPOS* messages. A follower cannot recursively move its peers.
    let Some(mut batch) = MOVE.take() else { return };
    let Some(next) = batch.next.take().filter(|next| (next.x, next.y) == point) else {
        MOVE.set(Some(batch));
        return;
    };
    let Some(step) = delta(batch.anchor.area, next) else {
        cancel_move();
        return;
    };
    batch.anchor.area = next;
    if step != (0, 0) {
        batch.others.retain_mut(|m| {
            let Some(target) = offset(m.area, step) else {
                return false;
            };
            if !leading(hwnd)
                || !CANVASES.with_borrow(|pins| {
                    pins.get(&hwnd)
                        .is_some_and(|c| batch.anchor.matches(c, batch.group))
                })
                || !m.current(batch.group)
                || placement::pin_target(target) != Some(target)
            {
                return false;
            }
            session::changed(m.window);
            if !motion::move_to(m.window, m.id, target) {
                return false;
            }
            m.area = target;
            m.current(batch.group)
        });
    }
    if leading(hwnd) {
        MOVE.set(Some(batch));
    }
}

#[cfg(test)]
fn sample(x: i32) -> Canvas {
    let screen = Area {
        x,
        y: 20,
        w: 120,
        h: 80,
    };
    let mut c = Canvas::allocate_dib(screen, BitmapSource::Fill(225)).unwrap();
    c.pinned = true;
    c.selection = Area {
        x: 0,
        y: 0,
        ..screen
    };
    c.editor.pin.id = new_id();
    c.editor.pin.opacity = 75;
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limit(a: Area) -> Option<Area> {
        let work = if a.x < -60 {
            RECT {
                left: -1920,
                top: 0,
                right: 0,
                bottom: 1040,
            }
        } else {
            RECT {
                left: 0,
                top: -480,
                right: 1280,
                bottom: 560,
            }
        };
        placement::reachable(a, work)
    }

    #[test]
    fn simultaneous_motion_keeps_offsets_and_reachable_edges_across_negative_origins() {
        let anchor = sample(-100);
        let far = sample(1240);
        let member = Member::new(2usize as HWND, &far);
        let origin = anchor.screen;
        let wanted = offset(origin, (600, 1000)).unwrap();
        let moved = bounded(origin, wanted, &[member], limit).unwrap();
        let step = delta(origin, moved).unwrap();
        assert_eq!(step, (16, 516));
        let next = offset(member.area, step).unwrap();
        assert_eq!(delta(origin, member.area), delta(moved, next));
        assert_eq!(limit(next), Some(next));
        let far = sample(-800);
        let other = Member::new(3usize as HWND, &far);
        let across = offset(origin, (330, 5)).unwrap();
        assert_eq!(bounded(origin, across, &[other], limit), Some(across));
        assert_eq!(
            bounded(origin, wanted, &[member, other], limit),
            bounded(origin, wanted, &[other, member], limit)
        );
        assert!(bounded(origin, across, &[other], |_| None).is_none());
        assert!(offset(origin, (i32::MIN, 0)).is_none());
    }

    #[test]
    fn temporarily_unavailable_members_resume_at_their_own_location_only() {
        let mut c = sample(-450);
        c.editor.pin.group = Some(42);
        let pin = Member::new(1usize as HWND, &c);
        assert!(pin.matches(&c, 42));
        c.editor.pin.batch_hidden = true;
        assert!(!pin.matches(&c, 42));
        c.editor.pin.batch_hidden = false;
        assert!(pin.matches(&c, 42));
        c.pass = Mode::Through;
        assert!(!pin.matches(&c, 42));
        c.pass = Mode::Interactive;
        c.screen.w += 10;
        assert!(!pin.matches(&c, 42));
        c.screen.w -= 10;
        c.editor.pin = renew(&c.editor.pin);
        assert!(!pin.matches(&c, 42));
        assert!(c.editor.pin.group.is_none());
        assert_eq!(c.editor.pin.opacity, 75);
    }

    #[test]
    fn followers_and_unrelated_windows_never_drive_the_active_move() {
        let leader = 77usize as HWND;
        let follower = 78usize as HWND;
        let mut c = sample(-230);
        c.editor.pin.group = Some(4);
        let proposal = c.screen;
        LEADER.set(leader);
        MOVE.set(Some(Move {
            group: 4,
            anchor: Member::new(leader, &c),
            others: vec![],
            next: None,
        }));
        moved(follower, (100, 0));
        assert_eq!(constrain(follower, proposal), proposal);
        assert!(leading(leader));
        // A recycled/closed leader cannot drive a later move.
        assert_eq!(constrain(leader, proposal), proposal);
        assert!(!leading(leader));
        assert!(MOVE.take().is_none());
    }
}
