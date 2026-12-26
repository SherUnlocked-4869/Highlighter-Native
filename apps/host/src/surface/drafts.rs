//! One exit decision for the host and its owned editing processes.
//! Never retain a snapshot, clipboard text, provider or file name here.
use super::*;
use std::hash::{DefaultHasher, Hash, Hasher};

pub(super) fn next_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static ID: AtomicU64 = AtomicU64::new(1);
    ID.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Copy, PartialEq, Hash)]
pub(super) struct Version {
    crop: Area,
    key: u64,
}

impl Version {
    pub(super) fn of(c: &Canvas) -> Self {
        Self {
            crop: c.selection,
            key: c.editor.content_key(),
        }
    }

    // The exit prompt and any operation that would replace the canvas must
    // agree about the exact revision that still needs to be delivered.
    pub(super) fn pending(self, c: &Canvas) -> (bool, bool) {
        let (dirty, busy) = reannotate::pending(c, self.key);
        (dirty || c.editor.delivery.pending(c, self), busy)
    }
}

#[derive(Default, Clone, Copy)]
pub(super) struct Delivery {
    initial: Option<u64>,
    request: u64,
    written: Option<Version>,
}

impl Delivery {
    pub(super) fn start(editor: &Editor) -> Self {
        Self {
            initial: Some(editor.content_key()),
            request: next_id(),
            written: None,
        }
    }

    fn pending(&self, c: &Canvas, version: Version) -> bool {
        if c.pinned
            || c.editor.reedit.is_some()
            || !c.editing
            || c.selection.w <= 0
            || c.selection.h <= 0
        {
            return false;
        }
        if c.editor.composing || c.editor.previewing_annotation() {
            return true;
        }
        if let Some(last) = self.written.filter(|v| v.crop == version.crop) {
            // Undo can restore the recently exported image, or remove one
            // of its marks. The edit stack depth cannot tell these apart.
            return last != version;
        }
        c.editor.marked() || self.initial.is_some_and(|k| k != version.key)
    }
}

// File and clipboard collection workers can complete out of order. Only a
// receipt for this canvas's current request may change its clean baseline.
#[derive(Clone, Copy)]
pub(super) struct Output {
    request: u64,
    version: Version,
}

impl Output {
    pub(super) fn submit(c: &mut Canvas) -> Option<Self> {
        if c.pinned || c.editor.reedit.is_some() || !c.editing {
            return None;
        }
        let request = next_id();
        c.editor.delivery.request = request;
        Some(Self {
            request,
            version: Version::of(c),
        })
    }

    fn apply(self, c: &mut Canvas) -> bool {
        if self.request != c.editor.delivery.request || c.pinned || c.editor.reedit.is_some() {
            return false;
        }
        c.editor.delivery.written = Some(self.version);
        !c.editor.busy() && !c.editor.composing && Version::of(c) == self.version
    }

    pub(super) fn complete(self, hwnd: HWND) -> bool {
        CANVASES.with_borrow_mut(|all| all.get_mut(&hwnd).is_some_and(|c| self.apply(c)))
    }
}

#[derive(Default, Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct Summary {
    edits: usize,
    documents: usize,
    translations: usize,
    writing: bool,
    // Recheck the content, not only the count, after the modal quit prompt.
    // This session-local stamp is never passed to Setup.
    revision: u64,
}

pub(crate) fn read(home_pid: Option<u32>) -> Option<Summary> {
    let (roll, working) = long::pending()?;
    let mut summary = Summary {
        edits: usize::from(roll.is_some()),
        revision: roll.unwrap_or_default(),
        writing: working || export::writing()? || session::collecting()?,
        ..Summary::default()
    };
    if let Some((dirty, busy)) = home_pid.and_then(platform_win::draft::marked) {
        summary.documents += usize::from(dirty);
        summary.writing |= busy;
    }
    let readers = CANVASES.with(|items| {
        let items = items.try_borrow().ok()?;
        let mut readers = Vec::new();
        for (&hwnd, c) in items.iter() {
            if !c.pinned {
                let version = Version::of(c);
                let (dirty, busy) = version.pending(c);
                if dirty {
                    let mut stamp = DefaultHasher::new();
                    (hwnd, c.bmp, version, c.editor.delivery.request).hash(&mut stamp);
                    summary.revision ^= stamp.finish();
                    summary.edits += 1;
                }
                summary.writing |= busy;
            }
            if let Some(pid) = ocr::review::reader(c) {
                readers.push(pid);
            }
        }
        Some(readers)
    })?;
    for (list, count) in [
        (readers, &mut summary.translations),
        (split::documents()?, &mut summary.documents),
    ] {
        for pid in list {
            let (dirty, busy) = platform_win::draft::pending(pid);
            *count += usize::from(dirty);
            summary.writing |= busy;
        }
    }
    for pid in crate::todo::runtime::editors()? {
        let (dirty, busy) = platform_win::draft::pending(pid);
        summary.documents += usize::from(dirty);
        summary.writing |= busy;
        if dirty || busy {
            summary.revision ^= u64::from(pid).rotate_left(32);
        }
    }
    Some(summary)
}

impl Summary {
    pub(crate) fn clean(self) -> bool {
        self == Self::default()
    }

    // Low byte 5 is the refusal code. The installer only needs three counts.
    pub(crate) fn refusal(self) -> isize {
        5 | ((self.edits.min(255) as isize) << 8)
            | ((self.documents.min(255) as isize) << 16)
            | ((self.translations.min(127) as isize) << 24)
    }

    pub(crate) fn message(self) -> String {
        platform_win::tr_format!(
            "未保存的编辑\n截图、白板、贴图与长图 {}　文档、录屏与待办 {}　译文草稿 {}",
            "Unsaved changes\nScreenshots, boards, pins and scrolling captures {}   Documents, recordings and tasks {}   Translation drafts {}",
            "未儲存的編輯\n截圖、白板、貼圖與長圖 {}　文件、錄影與待辦 {}　譯文草稿 {}",
            self.edits,
            self.documents,
            self.translations
        )
    }

    pub(crate) fn writing(self) -> bool {
        self.writing
    }
}

#[test]
fn setup_only_receives_counts_and_saturates_each_field_independently() {
    assert!(Summary::default().clean());
    let changes = Summary {
        edits: 1,
        documents: 2,
        translations: 3,
        writing: false,
        revision: 89,
    };
    assert!(!changes.clean());
    assert_eq!(changes.refusal(), 0x03020105);
    assert_eq!(
        Summary {
            documents: 888,
            ..changes
        }
        .refusal(),
        0x03ff0105
    );
    assert!(
        !Summary {
            writing: true,
            ..Summary::default()
        }
        .clean()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(board: bool) -> Canvas {
        let screen = Area {
            x: 0,
            y: 0,
            w: 160,
            h: 128,
        };
        let mut c = Canvas::allocate_dib(screen, BitmapSource::Fill(255)).unwrap();
        c.editing = true;
        c.selection = screen;
        c.editor.skip_history = true;
        c.editor.whiteboard = board;
        c.editor.delivery = Delivery::start(&c.editor);
        c.editor.tool = Tool::Arrow;
        c
    }

    fn draw(c: &mut Canvas, x: i32) {
        c.editor.begin((x, 12));
        assert!(c.editor.extend((40, 55), true));
    }

    fn pending(c: &Canvas) -> bool {
        c.editor.delivery.pending(c, Version::of(c))
    }

    #[test]
    fn empty_canvas_and_ordinary_pin_do_not_prompt_but_a_new_mark_does() {
        for board in [false, true] {
            let mut c = sample(board);
            assert!(!pending(&c));
            c.editor.output.enabled = true;
            assert!(pending(&c));
            c.editor.output.enabled = false;
            c.editor.begin((20, 10));
            assert!(pending(&c));
            c.editor.cancel();
            assert!(!pending(&c));
            draw(&mut c, 10);
            assert!(pending(&c));
            c.editor.revise(false, &mut c.caption);
            assert!(!pending(&c));
            c.editor.revise(true, &mut c.caption);
            assert!(pending(&c));
            c.pinned = true;
            assert!(!pending(&c));
            assert!(Output::submit(&mut c).is_none());
            assert!(c.editor.skip_history);
        }
    }

    #[test]
    fn only_success_on_the_requested_version_can_clean_new_marks() {
        let mut c = sample(false);
        draw(&mut c, 10);
        let older = Output::submit(&mut c).unwrap();
        let newer = Output::submit(&mut c).unwrap();
        assert!(!older.apply(&mut c));
        // No success receipt on failure.
        assert!(pending(&c));
        draw(&mut c, 14);
        assert!(!newer.apply(&mut c));
        assert!(pending(&c));
        c.editor.revise(false, &mut c.caption);
        assert!(!pending(&c));
        c.editor.revise(true, &mut c.caption);
        assert!(pending(&c));
        let saved = Output::submit(&mut c).unwrap();
        assert!(saved.apply(&mut c));
        assert!(!pending(&c));
        assert!(!older.apply(&mut c));
        assert!(!pending(&c));
        let mut replacement = sample(false);
        draw(&mut replacement, 10);
        assert!(!saved.apply(&mut replacement));
        assert!(pending(&replacement));
    }

    #[test]
    fn exit_prompt_rechecks_same_count_edits_and_exposes_only_counts() {
        let hwnd = 101usize as HWND;
        let mut c = sample(true);
        draw(&mut c, 20);
        CANVASES.with_borrow_mut(|all| all.insert(hwnd, c));
        let a = read(None).unwrap();
        assert_eq!(a.refusal(), 0x105);
        let job = CANVASES.with_borrow_mut(|all| {
            let c = all.get_mut(&hwnd).unwrap();
            draw(c, 26);
            Output::submit(c).unwrap()
        });
        let b = read(None).unwrap();
        assert_ne!(a, b);
        assert_eq!(a.refusal(), b.refusal());
        assert!(job.complete(hwnd));
        assert_eq!(read(None).unwrap().edits, 0);
        CANVASES.with_borrow_mut(|all| all.remove(&hwnd));
    }
}
