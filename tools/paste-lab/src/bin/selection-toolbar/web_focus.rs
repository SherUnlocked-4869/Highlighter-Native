//! On a new Chromium page the first UIA focus can be a virtual, unfocused
//! Pane. A hit test starts publication of the page. Never ask that shell for
//! text. On the next probe, bind the focused provider to the original hit.
use super::*;
use crate::watch::LoadingDocument;

#[derive(Default)]
pub(super) struct Focus {
    fixed: Option<IUIAutomationElement>,
    loading: Option<LoadingDocument>,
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
        if !pane && self.loading.is_none() {
            if kind != Some(UIA_WindowControlTypeId) {
                self.fixed = Some(focus.clone());
            }
            return Probe::Ready(());
        }
        let renderer = Gesture::window_at(gesture.start) as usize;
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
        if confirmed(&hit, target).is_none()
            || self
                .hit
                .as_ref()
                .is_some_and(|old| !same(client, old, &hit))
        {
            return Probe::Stop;
        }
        if shell {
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
        self.loading.take();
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
