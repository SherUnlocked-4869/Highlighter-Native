//! Prepare every exclusion marker before opening the clipboard. While holding
//! it, publish the payload only after Windows accepted all requested markers.
use windows_sys::Win32::{
    Foundation::*,
    System::{DataExchange::*, Memory::*},
};

const MARKERS: [(&str, u32); 4] = [
    ("ExcludeClipboardContentFromMonitorProcessing", 1),
    ("Clipboard Viewer Ignore", 1),
    ("CanIncludeInClipboardHistory", 0),
    ("CanUploadToCloudClipboard", 0),
];
const PREPARE: &str = "无法准备历史排除标记，未复制";
const MARK: &str = "剪贴板已清空，排除标记失败，未复制";
const LOST: &str = "剪贴板所有者已变，未复制";
const WRITE: &str = "剪贴板已清空，内容写入失败";

pub(super) fn clipboard_format_count() -> Option<i32> {
    unsafe {
        // CountClipboardFormats returns zero for both failure and an empty clipboard.
        SetLastError(ERROR_SUCCESS);
        let count = CountClipboardFormats();
        (GetLastError() == ERROR_SUCCESS).then_some(count)
    }
}

// A fresh sign-in can have revision zero until the first copy. Zero can
// also mean access denied, so require a successful, empty format count.
pub(super) fn verified_baseline(
    sequence: u32,
    owner: usize,
    formats: impl FnOnce() -> Option<i32>,
) -> bool {
    sequence != 0 || (owner == 0 && formats() == Some(0))
}

/// Check the original copy request again before EmptyClipboard. This never
/// opens the clipboard itself and is not proof that new data was published.
pub fn clipboard_unchanged(prior: (u32, HWND)) -> bool {
    matches_baseline(prior, clipboard_format_count, || unsafe {
        (GetClipboardSequenceNumber(), GetClipboardOwner())
    })
}

fn matches_baseline(
    prior: (u32, HWND),
    formats: impl FnOnce() -> Option<i32>,
    current: impl FnOnce() -> (u32, HWND),
) -> bool {
    verified_baseline(prior.0, prior.1 as usize, formats) && current() == prior
}

struct Marker {
    format: u32,
    handle: HGLOBAL,
}
impl Drop for Marker {
    fn drop(&mut self) {
        unsafe {
            GlobalFree(self.handle);
        }
    }
}
impl Marker {
    fn new(format: u32, value: u32) -> Result<Self, &'static str> {
        if format == 0 {
            return Err(PREPARE);
        }
        unsafe {
            let handle = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, 4);
            if handle.is_null() {
                return Err(PREPARE);
            }
            let block = Self { format, handle };
            let ptr = GlobalLock(handle);
            if ptr.is_null() {
                return Err(PREPARE);
            }
            ptr.cast::<u32>().write(value.to_le());
            SetLastError(0);
            if GlobalUnlock(handle) != 0 || GetLastError() != 0 {
                return Err(PREPARE);
            }
            Ok(block)
        }
    }
}

/// Per-copy request. Never retries a failed exclusion as an ordinary copy.
pub struct ClipboardPolicy(Vec<Marker>);
impl ClipboardPolicy {
    /// Invoke before OpenClipboard. Ordinary copies do not register any formats.
    pub fn prepare(private: bool) -> Result<Self, &'static str> {
        if !private {
            return Ok(Self(Vec::new()));
        }
        let mut markers = Vec::with_capacity(MARKERS.len());
        for (name, value) in MARKERS {
            let format = unsafe { RegisterClipboardFormatW(super::wide(name).as_ptr()) };
            markers.push(Marker::new(format, value)?);
        }
        Ok(Self(markers))
    }
    /// Call after EmptyClipboard succeeds, before CloseClipboard. The callback
    /// must return true only if SetClipboardData transferred the payload.
    pub fn publish(self, hwnd: HWND, write: impl FnOnce() -> bool) -> Result<(), &'static str> {
        self.commit(
            || unsafe {
                !hwnd.is_null() && GetOpenClipboardWindow() == hwnd && GetClipboardOwner() == hwnd
            },
            |marker| unsafe { !SetClipboardData(marker.format, marker.handle).is_null() },
            write,
        )
    }
    fn commit(
        self,
        mut owner: impl FnMut() -> bool,
        mut send: impl FnMut(&Marker) -> bool,
        write: impl FnOnce() -> bool,
    ) -> Result<(), &'static str> {
        for marker in self.0 {
            if !owner() {
                return Err(LOST);
            }
            if !send(&marker) {
                return Err(MARK);
            }
            // Windows now owns just this block. On failure the iterator drops
            // only untransferred blocks, never bytes already owned by Windows.
            std::mem::forget(marker);
        }
        if !owner() {
            return Err(LOST);
        }
        write().then_some(()).ok_or(WRITE)
    }
}

#[test]
fn first_capture_copy_requires_a_verified_empty_clipboard() {
    let initial = (0, std::ptr::null_mut());
    let owned = (0, std::ptr::dangling_mut());
    let copied = (9, owned.1);
    let empty = || Some(0);
    assert!(matches_baseline(initial, empty, || initial));
    assert!(!matches_baseline(initial, || None, || initial));
    assert!(!matches_baseline(initial, || Some(1), || initial));
    assert!(!matches_baseline(owned, empty, || owned));
    // Changes during rendering or the format probe must cancel the write.
    for changed in [owned, (9, initial.1), copied] {
        assert!(!matches_baseline(initial, empty, || changed));
    }
    let no_probe = || panic!("no format probe after the first copy");
    assert!(matches_baseline(copied, no_probe, || copied));
    assert!(!matches_baseline(copied, no_probe, || (9, initial.1)));
    assert!(!matches_baseline(copied, no_probe, || (10, copied.1)));
}

#[test]
fn exclusion_must_precede_payload() {
    // Fake format numbers, real private movable memory, no Windows clipboard.
    for fail in 0..=MARKERS.len() {
        let policy = ClipboardPolicy(
            MARKERS
                .iter()
                .enumerate()
                .map(|(i, &(_, v))| Marker::new(i as u32 + 1, v).unwrap())
                .collect(),
        );
        let mut accepted = vec![];
        let mut attempted = false;
        let result = policy.commit(
            || true,
            |m| {
                let i = accepted.len();
                assert_eq!(m.format, i as u32 + 1);
                unsafe {
                    let ptr = GlobalLock(m.handle);
                    assert!(!ptr.is_null());
                    assert_eq!(ptr.cast::<u32>().read(), MARKERS[i].1);
                    GlobalUnlock(m.handle);
                }
                if fail == i {
                    return false;
                }
                accepted.push(m.handle);
                true
            },
            || {
                attempted = true;
                true
            },
        );
        assert_eq!(attempted, fail == MARKERS.len());
        assert_eq!(result, if attempted { Ok(()) } else { Err(MARK) });
        for handle in accepted {
            assert!(unsafe { GlobalFree(handle) }.is_null());
        }
    }
    assert_eq!(
        ClipboardPolicy::prepare(false).unwrap().commit(
            || false,
            |_| unreachable!(),
            || unreachable!()
        ),
        Err(LOST)
    );
}
