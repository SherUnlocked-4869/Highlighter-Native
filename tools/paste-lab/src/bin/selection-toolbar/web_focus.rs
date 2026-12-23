//! On a new Chromium page the first UIA focus can be a virtual, unfocused
//! Pane. A hit test starts publication of the page. Never ask that shell for
//! text. A faster query can already return the document, with focus events
//! still queued. Bind the final focused provider to the original hit.
use super::*;
use crate::watch::LoadingDocument;

#[derive(Default)]
pub(super) struct Focus {
    fixed: Option<IUIAutomationElement>,
    loading: Option<LoadingDocument>,
    initial_document: Option<IUIAutomationElement>,
    hit: Option<IUIAutomationElement>,
    require_owner: bool,
}

fn same(client: &IUIAutomation2, a: &IUIAutomationElement, b: &IUIAutomationElement) -> bool {
    unsafe { client.CompareElements(a, b).is_ok_and(|v| v.as_bool()) }
}

fn owns_hit(
    client: &IUIAutomation2,
    target: Target,
    focus: &IUIAutomationElement,
    hit: IUIAutomationElement,
) -> bool {
    if same(client, focus, &hit) {
        return true;
    }
    unsafe {
        if let Some(child) = pattern::<IUIAutomationTextChildPattern>(&hit, UIA_TextChildPatternId)
            && let Ok(container) = child.TextContainer()
            && same(client, &container, focus)
        {
            return true;
        }
        let Ok(walker) = client.RawViewWalker() else {
            return false;
        };
        let until = Instant::now() + Duration::from_millis(150);
        let mut node = hit;
        for _ in 0..16 {
            if Instant::now() >= until || !target.accepts(Target::current()) {
                break;
            }
            let Ok(parent) = walker.GetParentElement(&node) else {
                break;
            };
            if same(client, focus, &parent) {
                return true;
            }
            if confirmed(&parent, target).is_none()
                || parent.CurrentControlType().ok() == Some(UIA_DocumentControlTypeId)
            {
                break;
            }
            node = parent;
        }
    }
    false
}

// The two WinEvent children use MSAA ids, not UIA runtime ids. Read only
// their roles, focus flags and rectangles. Never request names or values.
fn document_state(role: u32, state: u32, focused: bool) -> bool {
    use windows_sys::Win32::UI::Controls::{
        STATE_SYSTEM_INVISIBLE, STATE_SYSTEM_OFFSCREEN, STATE_SYSTEM_UNAVAILABLE,
    };
    role == ROLE_SYSTEM_DOCUMENT
        && state
            & (STATE_SYSTEM_PROTECTED
                | STATE_SYSTEM_UNAVAILABLE
                | STATE_SYSTEM_INVISIBLE
                | STATE_SYSTEM_OFFSCREEN)
            == 0
        && (state & STATE_SYSTEM_FOCUSED != 0) == focused
}

fn event_document(renderer: usize, child: i32, focused: bool) -> Option<Area> {
    use windows::Win32::System::Variant::{VARIANT, VT_I4};
    let integer = |v: &VARIANT| (v.vt() == VT_I4).then(|| i32::try_from(v).ok()).flatten();
    let mut object = None;
    let mut id = VARIANT::default();
    unsafe {
        AccessibleObjectFromEvent(
            NativeWindow(renderer as HWND),
            OBJID_CLIENT as u32,
            child as u32,
            &mut object,
            &mut id,
        )
        .ok()?;
        let object = object?;
        if integer(&id)? != 0
            || !document_state(
                integer(&object.get_accRole(&id).ok()?)? as u32,
                integer(&object.get_accState(&id).ok()?)? as u32,
                focused,
            )
        {
            return None;
        }
        let (mut x, mut y, mut w, mut h) = (0, 0, 0, 0);
        object
            .accLocation(&mut x, &mut y, &mut w, &mut h, &id)
            .ok()?;
        (w > 0 && h > 0).then_some(Area(x, y, x.checked_add(w)?, y.checked_add(h)?))
    }
}

// A hit on the document can become a hit on its text. Both original
// objects must still belong to the verified document pair.
fn original_documents<T>(
    originals: [Option<&T>; 2],
    focus: &T,
    outer: Option<&T>,
    same: impl Fn(&T, &T) -> bool,
) -> bool {
    originals
        .into_iter()
        .flatten()
        .all(|old| same(old, focus) || outer.is_some_and(|parent| same(old, parent)))
}

// Prove the nested relationship independently in UIA. A second event from
// another field, a sibling frame, or an unverifiable provider still cancels.
fn published_document(
    client: &IUIAutomation2,
    target: Target,
    focus: &IUIAutomationElement,
    renderer: usize,
    [first, last]: [i32; 2],
    originals: [Option<&IUIAutomationElement>; 2],
) -> Option<()> {
    let until = Instant::now() + Duration::from_millis(150);
    let active = || Instant::now() < until && target.accepts(Target::current());
    let bounds = |element: &IUIAutomationElement| {
        let r = unsafe { element.CurrentBoundingRectangle() }.ok()?;
        Some(Area(r.left, r.top, r.right, r.bottom))
    };
    let originals_match = |outer: Option<&IUIAutomationElement>| {
        original_documents(originals, focus, outer, |a, b| same(client, a, b))
    };
    if last == 0 {
        // A real Document observed on the first query may only confirm itself.
        return (originals_match(None)
            && first != 0
            && event_document(renderer, first, true)? == bounds(focus)?
            && active())
        .then_some(());
    }
    let outer = event_document(renderer, first, false)?;
    if !active() {
        return None;
    }
    let inner = event_document(renderer, last, true)?;
    if !active() || inner == outer || !outer.contains(inner) || bounds(focus)? != inner {
        return None;
    }
    unsafe {
        let walker = client.RawViewWalker().ok()?;
        let mut node = focus.clone();
        for _ in 0..8 {
            if !active() {
                break;
            }
            node = walker.GetParentElement(&node).ok()?;
            confirmed(&node, target)?;
            if node.CurrentControlType().ok()? == UIA_DocumentControlTypeId
                && !node.CurrentHasKeyboardFocus().ok()?.as_bool()
                && bounds(&node)? == outer
                && originals_match(Some(&node))
                && active()
            {
                return Some(());
            }
        }
    }
    None
}

#[test]
fn both_the_first_focus_and_the_first_hit_must_belong_to_the_same_documents() {
    let accept = |focus, hit, outer| original_documents([focus, hit], &2, outer, i32::eq);
    assert!(accept(Some(&1), Some(&2), Some(&1)));
    assert!(accept(Some(&2), Some(&1), Some(&1)));
    assert!(accept(None, Some(&2), None));
    assert!(!accept(Some(&1), Some(&2), None));
    assert!(!accept(Some(&3), Some(&2), Some(&1)));
    assert!(!accept(Some(&2), Some(&3), Some(&1)));
}

#[test]
fn paired_events_must_be_visible_documents_with_the_expected_focus_state() {
    assert!(document_state(ROLE_SYSTEM_DOCUMENT, 0, false));
    assert!(document_state(
        ROLE_SYSTEM_DOCUMENT,
        STATE_SYSTEM_FOCUSED,
        true
    ));
    assert!(!document_state(ROLE_SYSTEM_DOCUMENT, 0, true));
    assert!(!document_state(
        ROLE_SYSTEM_DOCUMENT,
        STATE_SYSTEM_FOCUSED,
        false
    ));
    assert!(!document_state(
        ROLE_SYSTEM_DOCUMENT,
        STATE_SYSTEM_PROTECTED,
        false
    ));
    assert!(!document_state(
        ROLE_SYSTEM_TEXT,
        STATE_SYSTEM_FOCUSED,
        true
    ));
}

impl Focus {
    pub fn observe(
        &mut self,
        client: &IUIAutomation2,
        target: Target,
        gesture: Gesture,
        focus: &IUIAutomationElement,
    ) -> Probe<()> {
        if let Some(first) = &self.fixed {
            return if same(client, first, focus) {
                Probe::Ready(())
            } else {
                Probe::Stop
            };
        }
        let kind = unsafe { focus.CurrentControlType() }.ok();
        let pane = kind == Some(UIA_PaneControlTypeId);
        let renderer = Gesture::window_at(gesture.start) as usize;
        let mut published = false;
        if !pane && self.loading.is_none() {
            if kind == Some(UIA_DocumentControlTypeId)
                && discovery::renderer(renderer)
                && let Some(notices) = LoadingDocument::queued(renderer)
            {
                self.loading = Some(notices);
                self.initial_document = Some(focus.clone());
                published = true;
            } else {
                if kind != Some(UIA_WindowControlTypeId) {
                    self.fixed = Some(focus.clone());
                }
                return Probe::Ready(());
            }
        }
        if self.loading.as_ref().is_some_and(|old| old.0 != renderer) {
            return Probe::Stop;
        }
        let keyboard = unsafe { focus.CurrentHasKeyboardFocus() }
            .ok()
            .map(|v| v.as_bool());
        let shell = pane
            && keyboard == Some(false)
            && discovery::renderer(renderer)
            && pattern::<IUIAutomationTextPattern>(focus, UIA_TextPatternId).is_none();
        if shell {
            self.loading
                .get_or_insert_with(|| LoadingDocument::start(renderer));
        } else if self.loading.is_none() {
            return Probe::Ready(());
        }
        let Ok(hit) = (unsafe { client.ElementFromPoint(gesture.start) }) else {
            return Probe::Missing;
        };
        let previous = self.hit.as_ref().filter(|old| !same(client, old, &hit));
        if confirmed(&hit, target).is_none()
            || previous.is_some_and(|old| {
                shell
                    || published
                    || unsafe { old.CurrentControlType() }.ok() != Some(UIA_DocumentControlTypeId)
            })
        {
            return Probe::Stop;
        }
        if shell || published {
            if self.hit.is_none()
                && unsafe { hit.CurrentControlType() }
                    .is_ok_and(|t| t != UIA_PaneControlTypeId && t != UIA_WindowControlTypeId)
            {
                self.hit = Some(hit);
            }
            return Probe::Missing;
        }
        // INPUT is usually Edit, contenteditable can be Group. Each must
        // hold keyboard focus and own the original hit.
        if keyboard != Some(true)
            || !kind.is_some_and(|k| {
                [
                    UIA_DocumentControlTypeId,
                    UIA_EditControlTypeId,
                    UIA_GroupControlTypeId,
                ]
                .contains(&k)
            })
            || !owns_hit(client, target, focus, hit)
        {
            return Probe::Stop;
        }
        if let Some(loading) = self.loading.take() {
            let events = loading.finish();
            let initial = self.initial_document.take();
            let document = kind == Some(UIA_DocumentControlTypeId);
            if (events[1] != 0
                || initial.is_some()
                || previous.is_some()
                || (document && events[0] != 0))
                && (!document
                    || published_document(
                        client,
                        target,
                        focus,
                        renderer,
                        events,
                        [initial.as_ref(), previous],
                    )
                    .is_none())
            {
                return Probe::Stop;
            }
        }
        self.hit.take();
        self.fixed = Some(focus.clone());
        self.require_owner = true;
        Probe::Ready(())
    }

    pub fn accepts(&self, client: &IUIAutomation2, span: &Span) -> bool {
        // Chromium sometimes publishes the Edit selection via its Document.
        // The verified range must then be enclosed by this very same Edit.
        !self.require_owner
            || self.fixed.as_ref().is_some_and(|first| {
                same(client, first, &span.provider) || same(client, first, &span.container)
            })
    }
}
