//! Never request document text, value patterns, or a clipboard fallback.
use super::model::{Area, Target, selected};
use windows::Win32::{
    System::{
        Com::*,
        Ole::*,
        Variant::{VT_BOOL, VT_R8},
    },
    UI::Accessibility::*,
};
use windows_sys::Win32::{
    Foundation::*,
    System::DataExchange::{GetClipboardOwner, GetClipboardSequenceNumber},
    UI::{Controls::EM_GETPASSWORDCHAR, WindowsAndMessaging::*},
};

#[cfg(test)]
#[path = "owned_edit.rs"]
mod owned_edit;

impl Target {
    pub fn current() -> Option<Self> {
        unsafe {
            let window = GetForegroundWindow();
            let mut pid = 0;
            let thread = GetWindowThreadProcessId(window, &mut pid);
            let mut info = GUITHREADINFO {
                cbSize: size_of::<GUITHREADINFO>() as _,
                ..Default::default()
            };
            let mut focus_pid = 0;
            if window.is_null()
                || thread == 0
                || pid == 0
                || pid == std::process::id()
                || IsWindowVisible(window) == 0
                || IsIconic(window) != 0
                || GetGUIThreadInfo(thread, &mut info) == 0
                || info.hwndActive != window
                || info.flags & (GUI_INMENUMODE | GUI_SYSTEMMENUMODE | GUI_INMOVESIZE) != 0
                || info.hwndFocus.is_null()
                || GetAncestor(info.hwndFocus, GA_ROOT) != window
                || GetWindowThreadProcessId(info.hwndFocus, &mut focus_pid) == 0
                || focus_pid != pid
            {
                return None;
            }
            let sequence = GetClipboardSequenceNumber();
            (sequence != 0).then_some(Self {
                window: window as usize,
                pid,
                thread,
                focus: info.hwndFocus as usize,
                sequence,
                owner: GetClipboardOwner() as usize,
            })
        }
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

fn confirmed(element: &IUIAutomationElement, target: Target) -> Option<()> {
    unsafe {
        if element.CurrentProcessId().ok()? as u32 != target.pid
            || element.CurrentIsOffscreen().ok()?.as_bool()
            || !element.CurrentIsEnabled().ok()?.as_bool()
        {
            return None;
        }
        // UIA's default IsPassword=false is not positive evidence of support.
        let property = element
            .GetCurrentPropertyValueEx(UIA_IsPasswordPropertyId, true)
            .ok()?;
        if property.vt() != VT_BOOL || property.Anonymous.Anonymous.Anonymous.boolVal.0 != 0 {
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
        Some(rows)
    }
}

struct Span {
    range: IUIAutomationTextRange,
    lines: Vec<[f64; 4]>,
}

impl Span {
    fn inspect(
        client: &IUIAutomation2,
        element: &IUIAutomationElement,
        target: Target,
        screen: Area,
    ) -> Option<(Self, Area)> {
        unsafe {
            confirmed(element, target)?;
            let pattern: IUIAutomationTextPattern =
                element.GetCurrentPatternAs(UIA_TextPatternId).ok()?;
            let selection = pattern.GetSelection().ok()?;
            if selection.Length().ok()? != 1 {
                return None;
            }
            let range = selection.GetElement(0).ok()?;
            if range
                .CompareEndpoints(
                    TextPatternRangeEndpoint_Start,
                    &range,
                    TextPatternRangeEndpoint_End,
                )
                .ok()?
                >= 0
            {
                return None;
            }
            let container = range.GetEnclosingElement().ok()?;
            if !client.CompareElements(element, &container).ok()?.as_bool() {
                confirmed(&container, target)?;
            }
            let lines = rectangles(&range)?;
            let bounds = screen.selection(&lines)?;
            Some((Self { range, lines }, bounds))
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

pub(super) struct Selection {
    element: IUIAutomationElement,
    span: Span,
    pub bounds: Area,
    pub text: String,
}

impl Selection {
    pub fn read(client: &IUIAutomation2, target: Target, screen: Area) -> Option<Self> {
        Self::read_matching(client, target, screen, None)
    }

    fn read_matching(
        client: &IUIAutomation2,
        target: Target,
        screen: Area,
        previous: Option<&Self>,
    ) -> Option<Self> {
        unsafe {
            if !target.accepts(Target::current()) || !safe_native(target.focus as HWND, target) {
                return None;
            }
            let element = client.GetFocusedElement().ok()?;
            if !element.CurrentHasKeyboardFocus().ok()?.as_bool() {
                return None;
            }
            // Virtual controls can share one Win32 focus HWND. Do not read a
            // different control's selection just to discover the mismatch.
            if let Some(old) = previous
                && !client
                    .CompareElements(&old.element, &element)
                    .ok()?
                    .as_bool()
            {
                return None;
            }
            let (span, bounds) = Span::inspect(client, &element, target, screen)?;
            if previous.is_some_and(|old| !old.span.matches(&span)) {
                return None;
            }
            if !element.CurrentHasKeyboardFocus().ok()?.as_bool()
                || !target.accepts(Target::current())
            {
                return None;
            }
            let text = span.text()?;
            target.accepts(Target::current()).then_some(Self {
                element,
                span,
                bounds,
                text,
            })
        }
    }

    pub fn unchanged(&self, client: &IUIAutomation2, target: Target, screen: Area) -> bool {
        Self::read_matching(client, target, screen, Some(self))
            .is_some_and(|now| self.text == now.text)
    }
}
