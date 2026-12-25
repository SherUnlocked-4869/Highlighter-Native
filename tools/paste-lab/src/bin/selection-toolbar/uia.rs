//! Direct UIA selection first. An opted-in host may service one bounded
//! standard edit selection or local Winc OCR when UIA cannot expose text.
use super::model::{Anchor, Area, Target, selected};
use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::{HWND as NativeWindow, POINT as ScreenPoint},
    System::{
        Com::*,
        Ole::*,
        Variant::{VT_BOOL, VT_R8},
    },
    UI::Accessibility::*,
};
use windows::core::Interface;
use windows_sys::Win32::{
    Foundation::*,
    UI::{Controls::EM_GETPASSWORDCHAR, WindowsAndMessaging::*},
};

#[cfg(test)]
#[path = "owned_edit.rs"]
mod owned_edit;

#[path = "discovery.rs"]
mod discovery;
#[path = "web_focus.rs"]
mod web_focus;
use discovery::{Probe, chromium_window, discover};
#[path = "winc.rs"]
mod winc;

#[derive(Clone, Copy)]
pub(super) struct Gesture {
    start: ScreenPoint,
    end: ScreenPoint,
}

impl Gesture {
    pub fn parse(arg: &str) -> Option<Self> {
        let mut coords = arg.strip_prefix("--selection-gesture:")?.split(':');
        let mut point = || {
            Some(ScreenPoint {
                x: coords.next()?.parse().ok()?,
                y: coords.next()?.parse().ok()?,
            })
        };
        let gesture = Self {
            start: point()?,
            end: point()?,
        };
        coords.next().is_none().then_some(gesture)
    }

    fn window_at(point: ScreenPoint) -> HWND {
        unsafe {
            WindowFromPoint(POINT {
                x: point.x,
                y: point.y,
            })
        }
    }

    pub fn starts_in(self, focus: usize) -> bool {
        Self::window_at(self.start) as usize == focus
    }

    fn touches(self, span: &Span) -> bool {
        // The caret can snap to the nearest glyph. Allow a small margin,
        // but never use an unrelated editor's lingering selection.
        span.lines.iter().any(|&[x, y, w, h]| {
            let pad = (h * 0.5).clamp(4., 20.);
            [self.start, self.end].into_iter().any(|p| {
                (x - pad..=x + w + pad).contains(&f64::from(p.x))
                    && (y - pad..=y + h + pad).contains(&f64::from(p.y))
            })
        })
    }
}

fn safe_native(hwnd: HWND, target: Target) -> bool {
    unsafe {
        let mut pid = 0;
        let mut class = [0u16; 128];
        let len = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
        if len <= 0
            || GetAncestor(hwnd, GA_ROOT) as usize != target.window
            || GetWindowThreadProcessId(hwnd, &mut pid) == 0
            || pid != target.pid
        {
            return false;
        }
        let name = String::from_utf16_lossy(&class[..len as usize]).to_ascii_lowercase();
        if name == "edit" || name.starts_with("richedit") {
            let mut mask = 0;
            let style = GetWindowLongW(hwnd, GWL_STYLE);
            return style != 0
                && style & ES_PASSWORD == 0
                && SendMessageTimeoutW(
                    hwnd,
                    EM_GETPASSWORDCHAR,
                    0,
                    0,
                    SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT,
                    150,
                    &mut mask,
                ) != 0
                && mask == 0;
        }
        true
    }
}

fn non_password(element: &IUIAutomationElement) -> bool {
    // UIA's default IsPassword=false is not positive evidence of support.
    unsafe {
        element
            .GetCurrentPropertyValueEx(UIA_IsPasswordPropertyId, true)
            .is_ok_and(|property| {
                property.vt() == VT_BOOL && property.Anonymous.Anonymous.Anonymous.boolVal.0 == 0
            })
    }
}

fn confirmed(element: &IUIAutomationElement, target: Target) -> Option<()> {
    unsafe {
        if element.CurrentProcessId().ok()? as u32 != target.pid
            || element.CurrentIsOffscreen().ok()?.as_bool()
            || !element.CurrentIsEnabled().ok()?.as_bool()
            || !non_password(element)
        {
            return None;
        }
        let hwnd = element.CurrentNativeWindowHandle().ok()?.0;
        (hwnd.is_null() || safe_native(hwnd, target)).then_some(())
    }
}

struct Rectangles(*mut SAFEARRAY);
impl Drop for Rectangles {
    fn drop(&mut self) {
        unsafe {
            let _ = SafeArrayDestroy(self.0);
        }
    }
}
fn rectangles(range: &IUIAutomationTextRange) -> Option<Vec<[f64; 4]>> {
    unsafe {
        let raw = range.GetBoundingRectangles().ok()?;
        if raw.is_null() {
            return None;
        }
        let array = Rectangles(raw);
        if SafeArrayGetDim(array.0) != 1
            || SafeArrayGetVartype(array.0).ok()? != VT_R8
            || SafeArrayGetElemsize(array.0) as usize != size_of::<f64>()
        {
            return None;
        }
        let first = SafeArrayGetLBound(array.0, 1).ok()?;
        let last = SafeArrayGetUBound(array.0, 1).ok()?;
        let n = last.checked_sub(first)?.checked_add(1)?;
        if !(4..=1024).contains(&n) || n % 4 != 0 {
            return None;
        }
        let mut rows = vec![[0f64; 4]; n as usize / 4];
        for (index, value) in (first..=last).zip(rows.as_flattened_mut()) {
            SafeArrayGetElement(array.0, &index, (value as *mut f64).cast()).ok()?;
        }
        // Some web providers include an empty rectangle for each line break.
        // Area::selection still requires at least one visible line.
        rows.retain(|&[_, _, w, h]| w != 0. && h != 0.);
        Some(rows)
    }
}

struct Span {
    provider: IUIAutomationElement,
    range: IUIAutomationTextRange,
    container: IUIAutomationElement,
    lines: Vec<[f64; 4]>,
}

// Some providers expose the pattern through IUnknown even though the
// typed GetCurrentPatternAs call fails. Both routes ask for the same
// interface on the already verified element, never its value or document.
fn pattern<T: Interface>(element: &IUIAutomationElement, id: UIA_PATTERN_ID) -> Option<T> {
    unsafe {
        element
            .GetCurrentPatternAs::<T>(id)
            .or_else(|_| element.GetCurrentPattern(id)?.cast::<T>())
            .ok()
    }
}

fn explicit_range(element: &IUIAutomationElement) -> Option<IUIAutomationTextRange> {
    let text = pattern::<IUIAutomationTextPattern>(element, UIA_TextPatternId)?;
    unsafe {
        let ranges = text.GetSelection().ok()?;
        let count = ranges.Length().ok()?;
        // Multi-caret editors may report collapsed insertion points alongside
        // the actual selection. Require exactly one forward, nonempty range
        // before requesting any text. The same rule runs again on click.
        if !(1..=8).contains(&count) {
            return None;
        }
        let until = Instant::now() + Duration::from_millis(350);
        let mut selected = None;
        for index in 0..count {
            if Instant::now() >= until {
                return None;
            }
            let range = ranges.GetElement(index).ok()?;
            let order = range
                .CompareEndpoints(
                    TextPatternRangeEndpoint_Start,
                    &range,
                    TextPatternRangeEndpoint_End,
                )
                .ok()?;
            if order == 0 {
                continue;
            }
            if order > 0 || selected.is_some() {
                return None;
            }
            selected = Some(range);
        }
        selected
    }
}

impl Span {
    fn inspect(
        client: &IUIAutomation2,
        element: &IUIAutomationElement,
        target: Target,
        screen: Area,
    ) -> Option<(Self, Area)> {
        confirmed(element, target)?;
        Self::from_confirmed(client, element, target, screen)
    }

    fn from_confirmed(
        client: &IUIAutomation2,
        element: &IUIAutomationElement,
        target: Target,
        screen: Area,
    ) -> Option<(Self, Area)> {
        unsafe {
            let range = explicit_range(element)?;
            let container = range.GetEnclosingElement().ok()?;
            if !client.CompareElements(element, &container).ok()?.as_bool() {
                confirmed(&container, target)?;
            }
            let lines = rectangles(&range)?;
            let bounds = screen.selection(&lines)?;
            let span = Self {
                provider: element.clone(),
                range,
                container,
                lines,
            };
            Some((span, bounds))
        }
    }

    fn matches(&self, other: &Self) -> bool {
        self.lines == other.lines
            && unsafe { self.range.Compare(&other.range).is_ok_and(|b| b.as_bool()) }
    }

    fn text(&self) -> Option<String> {
        let units = unsafe { self.range.GetText(4097).ok()? };
        selected(&units)
    }
}

// Chromium can leave keyboard focus on a link or in the composer while the
// Document owns a selection in the transcript. Ask only for GetSelection
// on the hits, focus, native peers, text containers or ancestors. Never
// enumerate children or read a DocumentRange, control value or accessible name.
fn locate(
    client: &IUIAutomation2,
    focus: &IUIAutomationElement,
    target: Target,
    screen: Area,
    gesture: Option<Gesture>,
) -> Probe<(Span, Area)> {
    let inspect = |node: &IUIAutomationElement| {
        if !target.accepts(Target::current()) {
            return None;
        }
        let (span, bounds) = Span::from_confirmed(client, node, target, screen)?;
        gesture
            .is_none_or(|g| g.touches(&span))
            .then_some((span, bounds))
    };
    unsafe {
        // A virtual password field can share the same HWND as the document.
        let hit = if let Some(g) = gesture
            && let Ok(hit) = client.ElementFromPoint(g.start)
        {
            let Ok(same) = client.CompareElements(&hit, focus) else {
                return Probe::Missing;
            };
            if same.as_bool() {
                None
            } else {
                if confirmed(&hit, target).is_none() {
                    return Probe::Stop;
                }
                Some(hit)
            }
        } else {
            None
        };
        if let Some(result) = inspect(focus) {
            return Probe::Ready(result);
        }
        if let Some(node) = &hit
            && let Some(result) = inspect(node)
        {
            return Probe::Ready(result);
        }
        // Extra candidates all share the same budget. The release point can
        // belong to the actual document when a drag starts on the gutter.
        let until = Instant::now() + Duration::from_millis(700);
        let active = || Instant::now() < until && target.accepts(Target::current());
        let same = |a: &IUIAutomationElement, b: &IUIAutomationElement| {
            client.CompareElements(a, b).is_ok_and(|v| v.as_bool())
        };
        let release = if let Some(g) = gesture
            && (g.start.x != g.end.x || g.start.y != g.end.y)
            && active()
            && safe_native(Gesture::window_at(g.end), target)
            && let Ok(node) = client.ElementFromPoint(g.end)
            && !same(&node, focus)
            && !hit.as_ref().is_some_and(|h| same(h, &node))
        {
            if confirmed(&node, target).is_none() {
                return Probe::Stop;
            }
            if active()
                && let Some(result) = inspect(&node)
            {
                return Probe::Ready(result);
            }
            Some(node)
        } else {
            None
        };
        let mut paths = [hit, Some(focus.clone()), release];
        // A link or inline object may refer directly to a text provider
        // that is missing from the filtered Control View ancestor chain.
        // TextContainer identifies the provider, not the object's own text.
        let mut containers: [Option<IUIAutomationElement>; 3] = Default::default();
        for (index, path) in paths.iter_mut().enumerate() {
            let Some(node) = path else { continue };
            if !active() {
                return Probe::Missing;
            }
            if let Some(child) =
                pattern::<IUIAutomationTextChildPattern>(node, UIA_TextChildPatternId)
                && let Ok(container) = child.TextContainer()
            {
                if containers.iter().flatten().any(|p| same(p, &container)) {
                    continue;
                }
                if confirmed(&container, target).is_none() {
                    *path = None;
                    continue;
                }
                if Instant::now() >= until {
                    return Probe::Missing;
                }
                if let Some(result) = inspect(&container) {
                    return Probe::Ready(result);
                }
                containers[index] = Some(container);
            }
        }
        if paths.iter().all(Option::is_none) {
            return Probe::Missing;
        }
        // A native editor may expose its TextPattern on the HWND peer
        // outside the virtual control's filtered parent chain. Only use this
        // fallback when the selection also matches the mouse gesture.
        let peers = gesture.into_iter().flat_map(|_| {
            [
                Some(target.focus),
                (target.focus != target.window).then_some(target.window),
            ]
            .into_iter()
            .flatten()
        });
        for hwnd in peers {
            if !active() {
                return Probe::Missing;
            }
            let Ok(peer) = client.ElementFromHandle(NativeWindow(hwnd as HWND)) else {
                continue;
            };
            if paths
                .iter()
                .chain(&containers)
                .flatten()
                .any(|p| same(p, &peer))
                || peer.CurrentNativeWindowHandle().ok().map(|h| h.0 as usize) != Some(hwnd)
                || confirmed(&peer, target).is_none()
            {
                continue;
            }
            if active()
                && let Some(result) = inspect(&peer)
            {
                return Probe::Ready(result);
            }
        }
        if !active() {
            return Probe::Missing;
        }
        let Ok(walker) = client.ControlViewWalker() else {
            return Probe::Missing;
        };
        // Advance one level at a time. A missing or untrusted parent stops
        // only that path. Once they converge, keep just one walk.
        for _ in 0..16 {
            for index in 0..paths.len() {
                let Some(node) = paths[index].take() else {
                    continue;
                };
                if !active() {
                    return Probe::Missing;
                }
                let Ok(parent) = walker.GetParentElement(&node) else {
                    continue;
                };
                if paths.iter().flatten().any(|p| same(p, &parent))
                    || confirmed(&parent, target).is_none()
                {
                    continue;
                }
                if Instant::now() >= until {
                    return Probe::Missing;
                }
                if let Some(result) = inspect(&parent) {
                    return Probe::Ready(result);
                }
                paths[index] = Some(parent);
            }
            if paths.iter().all(Option::is_none) {
                break;
            }
        }
        Probe::Missing
    }
}

enum Source {
    Direct(Span),
    Copied([u32; 2]),
    Optical(Gesture, winc::Sample),
}

pub(super) struct Selection {
    element: IUIAutomationElement,
    source: Source,
    pub bounds: Area,
    pub text: String,
}

// Span::inspect already rejects password controls before requesting a range.
// GetText may wait on the provider while virtual focus or protection changes
// without a change to the Win32 HWND. Discard that reply without a second read.
fn guarded_text(
    mut focused: impl FnMut() -> bool,
    read: impl FnOnce() -> Option<String>,
    still_non_password: impl FnOnce() -> bool,
) -> Option<String> {
    if !focused() {
        return None;
    }
    let text = read()?;
    (still_non_password() && focused()).then_some(text)
}

impl Selection {
    /// Only a single verified UIA range gives us precise pixels. A multiline
    /// union may include unrelated columns, and an Edit anchor is just a point.
    pub fn image_bounds(&self) -> Option<[i32; 4]> {
        let Source::Direct(span) = &self.source else {
            return None;
        };
        let Area(l, t, r, b) = self.bounds;
        (span.lines.len() == 1).then_some([l, t, r, b])
    }

    pub fn is_optical(&self) -> bool {
        matches!(&self.source, Source::Optical(..))
    }

    pub fn from_winc(
        client: &IUIAutomation2,
        target: Target,
        screen: Area,
        gesture: Gesture,
        pipe: &mut platform_win::session::Pipe,
        source: &crate::watch::Source,
    ) -> Option<Self> {
        if !target.is_winc_editor() {
            return None;
        }
        let current =
            |p: &platform_win::session::Pipe| source.pending(p, platform_win::selection::WINC_READ);
        let (element, sample) =
            winc::sample(client, target, screen, gesture, None, &|| current(pipe))?;
        let mask = sample.mask()?;
        if !current(pipe) {
            return None;
        }
        let text = match pipe.winc_ocr(Some(&mask)).ok()? {
            Some(text) => text,
            None if current(pipe) => sample.windows_text()?,
            None => return None,
        };
        let selection = Self {
            element,
            bounds: sample.bounds,
            source: Source::Optical(gesture, sample),
            text,
        };
        selection
            .unchanged(client, target, screen, |mode| {
                mode == platform_win::selection::WINC_READ && current(pipe)
            })
            .then_some(selection)
    }

    pub fn toolbar_anchor(&self) -> Option<Anchor> {
        let Source::Direct(span) = &self.source else {
            return None;
        };
        let [_, top, _, height] = *span.lines.first()?;
        let [x, y, w, h] = *span.lines.last()?;
        Some(Anchor {
            start_bottom: (top + height) as i32,
            end_right: (x + w) as i32,
            end_bottom: (y + h) as i32,
        })
    }

    pub fn read(
        client: &IUIAutomation2,
        target: Target,
        screen: Area,
        gesture: Option<Gesture>,
        pending: impl Fn() -> bool,
    ) -> Option<Self> {
        let retry =
            gesture.is_some() && (chromium_window(target.window) || chromium_window(target.focus));
        let started = Instant::now();
        let mut web_focus = web_focus::Focus::default();
        let (element, span, bounds) = discover(
            retry,
            || {
                if let Some(g) = gesture {
                    let window = Gesture::window_at(g.start);
                    if window as usize != target.focus && !safe_native(window, target) {
                        return Probe::Stop;
                    }
                }
                if !Self::safe_focus(target) {
                    return Probe::Stop;
                }
                let Ok(element) = (unsafe { client.GetFocusedElement() }) else {
                    return Probe::Missing;
                };
                if confirmed(&element, target).is_none() {
                    return Probe::Stop;
                }
                if retry && let Some(g) = gesture {
                    match web_focus.observe(client, target, g, &element) {
                        Probe::Ready(()) => {}
                        Probe::Missing => return Probe::Missing,
                        Probe::Stop => return Probe::Stop,
                    }
                }
                match locate(client, &element, target, screen, gesture) {
                    Probe::Ready((span, _)) if !web_focus.accepts(client, &span) => Probe::Stop,
                    Probe::Ready((span, bounds)) => Probe::Ready((element, span, bounds)),
                    Probe::Missing => Probe::Missing,
                    Probe::Stop => Probe::Stop,
                }
            },
            &pending,
            || started.elapsed(),
            std::thread::sleep,
        )?;
        Self::read_span(client, target, element, span, bounds, || {
            gesture.is_none() || pending()
        })
    }

    fn safe_focus(target: Target) -> bool {
        // The native password probe can wait for another thread.
        target.accepts(Target::current())
            && safe_native(target.focus as HWND, target)
            && target.accepts(Target::current())
    }

    fn read_matching(
        &self,
        client: &IUIAutomation2,
        target: Target,
        screen: Area,
        first: &Span,
        permitted: impl Fn() -> bool,
    ) -> Option<Self> {
        unsafe {
            if !Self::safe_focus(target) {
                return None;
            }
            let element = client.GetFocusedElement().ok()?;
            confirmed(&element, target)?;
            // Virtual controls can share one Win32 focus HWND. Do not read a
            // different control's selection just to discover the mismatch.
            if !client
                .CompareElements(&self.element, &element)
                .ok()?
                .as_bool()
            {
                return None;
            }
            // Reopen the same provider. The pointer is now on the toolbar.
            let (span, bounds) = Span::inspect(client, &first.provider, target, screen)?;
            if !first.matches(&span)
                || !client
                    .CompareElements(&first.container, &span.container)
                    .ok()?
                    .as_bool()
            {
                return None;
            }
            Self::read_span(client, target, element, span, bounds, permitted)
        }
    }

    fn read_span(
        client: &IUIAutomation2,
        target: Target,
        element: IUIAutomationElement,
        span: Span,
        bounds: Area,
        permitted: impl Fn() -> bool,
    ) -> Option<Self> {
        unsafe {
            let text = guarded_text(
                || {
                    // A document need not own keyboard focus. The actual
                    // focused UIA element must stay the same on both sides
                    // of GetText, even when several elements share an HWND.
                    client
                        .GetFocusedElement()
                        .and_then(|now| client.CompareElements(&element, &now))
                        .is_ok_and(|same| same.as_bool())
                        && target.accepts(Target::current())
                },
                || permitted().then(|| span.text()).flatten(),
                || {
                    non_password(&element)
                        && non_password(&span.provider)
                        && non_password(&span.container)
                },
            )?;
            Some(Self {
                element,
                source: Source::Direct(span),
                bounds,
                text,
            })
        }
    }

    fn focused_edit(client: &IUIAutomation2, target: Target) -> Option<IUIAutomationElement> {
        unsafe {
            let element = client.GetFocusedElement().ok()?;
            confirmed(&element, target)?;
            let hwnd = element.CurrentNativeWindowHandle().ok()?.0;
            if hwnd as usize != target.focus
                || !element.CurrentHasKeyboardFocus().ok()?.as_bool()
                || !target.accepts(Target::current())
            {
                return None;
            }
            Some(element)
        }
    }

    pub fn from_edit(
        client: &IUIAutomation2,
        target: Target,
        screen: Area,
        pipe: &mut platform_win::session::Pipe,
    ) -> Option<(Self, Target)> {
        use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
        let range = target.edit_range()?;
        let element = Self::focused_edit(client, target)?;
        let host = pipe.toolbar_window()?;
        let mut info = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetGUIThreadInfo(target.thread, &mut info) } == 0 {
            return None;
        }
        let mut point = POINT {
            x: info.rcCaret.left,
            y: info.rcCaret.top,
        };
        let caret = info.hwndCaret as usize == target.focus
            && unsafe { ClientToScreen(info.hwndCaret, &mut point) } != 0;
        if !caret
            && (unsafe { GetCursorPos(&mut point) } == 0
                || unsafe { WindowFromPoint(point) } as usize != target.focus)
        {
            return None;
        }
        let bounds = Area(
            point.x,
            point.y,
            point.x.checked_add(1)?,
            point.y.checked_add(1)?,
        );
        if !screen.contains(bounds) {
            return None;
        }
        let (seq, text) = pipe.selection_source(Some(range)).ok()??;
        let next = Target::current()?;
        if seq != next.sequence || !target.accepts_after_clear(Some(next), host) {
            return None;
        }
        let selection = Self {
            element,
            source: Source::Copied(range),
            bounds,
            text,
        };
        selection
            .unchanged(client, next, screen, |_| false)
            .then_some((selection, next))
    }

    pub fn unchanged(
        &self,
        client: &IUIAutomation2,
        target: Target,
        screen: Area,
        permitted: impl Fn(isize) -> bool,
    ) -> bool {
        let winc_allowed = || permitted(platform_win::selection::WINC_READ);
        match &self.source {
            Source::Direct(first) => self
                .read_matching(client, target, screen, first, || {
                    permitted(platform_win::selection::AUTO_READ)
                })
                .is_some_and(|now| self.text == now.text),
            Source::Optical(gesture, original) => {
                winc::sample(
                    client,
                    target,
                    screen,
                    *gesture,
                    Some(&self.element),
                    &winc_allowed,
                )
                .is_some_and(|(_, now)| &now == original)
                    && winc_allowed()
            }
            Source::Copied(range) => {
                screen.contains(self.bounds)
                    && target.edit_range().as_ref() == Some(range)
                    && Self::focused_edit(client, target).is_some_and(|element| unsafe {
                        client
                            .CompareElements(&self.element, &element)
                            .is_ok_and(|v| v.as_bool())
                    })
            }
        }
    }
}

#[test]
fn tool_batch_discard_provider_reply_on_virtual_focus_or_password_change() {
    use std::cell::Cell;

    let focus = Cell::new(true);
    let reply = guarded_text(
        || focus.get(),
        || {
            focus.set(false);
            Some("sample".into())
        },
        || true,
    );
    assert!(reply.is_none());
    assert!(guarded_text(|| false, || panic!("must not read without focus"), || true).is_none());
    assert!(guarded_text(|| true, || Some("sample".into()), || false).is_none());
    assert_eq!(
        guarded_text(|| true, || Some("sample".into()), || true).as_deref(),
        Some("sample")
    );
}
