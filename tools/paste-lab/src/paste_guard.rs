//! Manual gestures keep the original destination. Never acquire a new ticket
//! from a double-click or button release. No retries after EM_REPLACESEL.
use super::*;
use std::{cell::Cell, ops::Range};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Source {
    List,
    Bar,
}

#[derive(Debug, PartialEq)]
struct Target {
    edit: HWND,
    selection: Range<usize>,
    ticket: Ticket,
}

thread_local! {
    static PENDING: Cell<Option<(Source, Target)>> = const { Cell::new(None) };
}

pub(super) fn cancel() {
    PENDING.set(None);
}

fn consume(source: Source, now: impl FnOnce() -> Option<Target>) -> Option<Target> {
    let (origin, saved) = PENDING.take()?;
    (origin == source && now().as_ref() == Some(&saved)).then_some(saved)
}

fn selection(edit: HWND) -> Range<usize> {
    let (mut start, mut end) = (u32::MAX, u32::MAX);
    unsafe {
        SendMessageW(
            edit,
            EM_GETSEL,
            (&mut start as *mut u32) as usize,
            (&mut end as *mut u32) as isize,
        );
    }
    start as usize..end as usize
}

fn target(parent: HWND, ticket: Ticket) -> Option<Target> {
    if !matches!(ticket.field, 1 | 2) || ticket.sequence == 0 {
        return None;
    }
    unsafe {
        let edit = GetDlgItem(parent, ticket.field as _);
        let mut pid = 0;
        if edit.is_null()
            || GetParent(edit) != parent
            || GetWindowThreadProcessId(edit, &mut pid) == 0
            || pid != std::process::id()
            || IsWindowEnabled(edit) == 0
            || IsWindowVisible(edit) == 0
            || GetWindowLongW(edit, GWL_STYLE) & (ES_PASSWORD | ES_READONLY) != 0
            || SendMessageW(edit, EM_GETPASSWORDCHAR, 0, 0) != 0
        {
            return None;
        }
        Some(Target {
            edit,
            selection: selection(edit),
            ticket,
        })
    }
}

pub(super) fn arm(parent: HWND, source: Source) -> bool {
    cancel();
    let Some(saved) = target(parent, current()) else {
        return false;
    };
    unsafe {
        if GetForegroundWindow() != parent || (source == Source::Bar && GetFocus() != saved.edit) {
            return false;
        }
    }
    PENDING.set(Some((source, saved)));
    true
}

#[derive(Debug, PartialEq)]
pub(super) enum Receipt {
    Refused,
    Confirmed,
    Unknown,
}

impl Receipt {
    pub(super) fn show(&self, parent: HWND) {
        let title = match self {
            Self::Refused => w!("未写入 · 请重新选定有效的输入框并检查容量"),
            Self::Confirmed => w!("已核对写入内容 · 选择目标后双击样本"),
            Self::Unknown => w!("写入结果未确认 · 请先检查输入框，未自动重发"),
        };
        unsafe {
            SetWindowTextW(parent, title);
        }
    }
}

pub(super) fn activate(parent: HWND, source: Source, index: usize) {
    // Take before SetFocus, which synchronously sends more WM_COMMAND messages.
    let Some(saved) = consume(source, || target(parent, current())) else {
        return Receipt::Refused.show(parent);
    };
    unsafe {
        let focus = match source {
            Source::List => GetDlgItem(parent, 3),
            Source::Bar => saved.edit,
        };
        if focus.is_null() || GetForegroundWindow() != parent || GetFocus() != focus {
            return Receipt::Refused.show(parent);
        }
        if source == Source::List {
            SetFocus(saved.edit);
            if target(parent, current()).as_ref() != Some(&saved) {
                return Receipt::Refused.show(parent);
            }
        }
    }
    if source == Source::Bar && SELECTING.load(Ordering::Relaxed) {
        // accept() additionally checks the original offered selection. If it
        // reaches deliver(), that call publishes the final receipt instead.
        Receipt::Refused.show(parent);
        selection::accept(parent, true);
    } else {
        deliver(parent, &mut Some(saved.ticket), index, true);
    }
}

// Bound temporary storage even if a control receives an oversized WM_SETTEXT.
const MAX_UNITS: usize = 65_535;

fn read(edit: HWND) -> Option<Vec<u16>> {
    unsafe {
        SetLastError(0);
        let len = usize::try_from(GetWindowTextLengthW(edit)).ok()?;
        if len > MAX_UNITS || (len == 0 && GetLastError() != 0) {
            return None;
        }
        let mut units = vec![0; len + 1];
        SetLastError(0);
        let n = GetWindowTextW(edit, units.as_mut_ptr(), units.len() as i32);
        if n != len as i32 || (n == 0 && GetLastError() != 0) {
            return None;
        }
        units.truncate(len);
        Some(units)
    }
}

struct Expected {
    text: Vec<u16>,
    caret: usize,
}
impl Expected {
    fn new(mut text: Vec<u16>, range: Range<usize>, insert: &[u16], limit: usize) -> Option<Self> {
        let old = text.get(range.clone())?;
        let length = (text.len() - old.len()).checked_add(insert.len())?;
        if length > limit.min(MAX_UNITS)
            || insert.is_empty()
            || insert.contains(&0)
            || [range.start, range.end]
                .into_iter()
                .any(|i| matches!(text.get(i).copied(), Some(0xdc00..=0xdfff)))
        {
            return None;
        }
        let caret = range.start + insert.len();
        text.splice(range, insert.iter().copied());
        Some(Self { text, caret })
    }

    fn receipt(&self, actual: Option<&[u16]>, cursor: Range<usize>) -> Receipt {
        if actual == Some(&self.text) && cursor == (self.caret..self.caret) {
            Receipt::Confirmed
        } else {
            Receipt::Unknown
        }
    }
}

pub(super) fn send(parent: HWND, ticket: Ticket, text: &str, live: bool) -> Receipt {
    let Some(dest) = target(parent, ticket) else {
        return Receipt::Refused;
    };
    let edit = dest.edit;
    let Some(before) = read(edit) else {
        return Receipt::Refused;
    };
    let insert = wide(text);
    unsafe {
        let limit = SendMessageW(edit, EM_GETLIMITTEXT, 0, 0);
        let Some(expected) = Expected::new(
            before,
            dest.selection.clone(),
            &insert[..insert.len() - 1],
            limit.max(0) as usize,
        ) else {
            return Receipt::Refused;
        };
        if target(parent, current()).as_ref() != Some(&dest)
            || (live && (GetForegroundWindow() != parent || GetFocus() != edit))
        {
            return Receipt::Refused;
        }
        SendMessageW(edit, EM_REPLACESEL, 1, insert.as_ptr() as _);
        expected.receipt(read(edit).as_deref(), selection(edit))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gesture_binds_origin_destination_and_selection_before_focus_restore() {
        // Synthetic handles are compared only. No Win32 calls or clipboard access.
        let saved = || Target {
            edit: std::ptr::dangling_mut(),
            selection: 1..4,
            ticket: Ticket {
                field: 2,
                sequence: 17,
                revision: 8,
            },
        };
        let arm_list = || PENDING.set(Some((Source::List, saved())));
        assert!(consume(Source::List, || Some(saved())).is_none());
        arm_list();
        assert!(consume(Source::Bar, || Some(saved())).is_none());
        assert!(consume(Source::List, || Some(saved())).is_none());
        for changed in [
            Target {
                selection: 2..4,
                ..saved()
            },
            Target {
                edit: null_mut(),
                ..saved()
            },
            Target {
                ticket: Ticket {
                    sequence: 18,
                    ..saved().ticket
                },
                ..saved()
            },
            Target {
                ticket: Ticket {
                    revision: 9,
                    ..saved().ticket
                },
                ..saved()
            },
        ] {
            arm_list();
            assert!(consume(Source::List, || Some(changed)).is_none());
        }
        arm_list();
        cancel();
        assert!(consume(Source::List, || Some(saved())).is_none());
        PENDING.set(Some((Source::Bar, saved())));
        assert_eq!(
            consume(Source::Bar, || {
                assert!(consume(Source::Bar, || Some(saved())).is_none());
                Some(saved())
            }),
            Some(saved())
        );
        assert!(consume(Source::Bar, || Some(saved())).is_none());
    }

    #[test]
    fn edit_budget_and_receipt_are_exact_utf16() {
        let units = |s: &str| s.encode_utf16().collect::<Vec<_>>();
        let edit = |range, limit| Expected::new(units("左😀右"), range, &units("新🧪"), limit);
        assert!(edit(2..3, 8).is_none());
        assert!(edit(1..2, 8).is_none());
        assert!(edit(1..5, 8).is_none());
        assert!(edit(1..3, 4).is_none());
        let expected = edit(1..3, 5).unwrap();
        let full = units("左新🧪右");
        assert_eq!(expected.receipt(Some(&full), 4..4), Receipt::Confirmed);
        assert_eq!(expected.receipt(Some(&full), 3..3), Receipt::Unknown);
        assert_eq!(expected.receipt(Some(&full[..4]), 4..4), Receipt::Unknown);
        assert_eq!(expected.receipt(None, 4..4), Receipt::Unknown);
    }

    #[test]
    fn incomplete_or_focus_changing_smoke_fails() {
        assert!(smoke_complete(100, Some(100), true));
        assert!(smoke_complete(100, None, true));
        assert!(!smoke_complete(100, Some(99), true));
        assert!(!smoke_complete(99, None, true));
        assert!(!smoke_complete(100, None, false));
    }
}
