//! One exit decision for the host and its owned editing processes.
//! Never retain a snapshot, clipboard text, provider or file name here.
use super::*;

#[derive(Default, Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct Summary {
    edits: usize,
    documents: usize,
    translations: usize,
    writing: bool,
}

pub(crate) fn read(home_pid: Option<u32>) -> Option<Summary> {
    let mut summary = Summary {
        writing: long::saving(),
        ..Summary::default()
    };
    if let Some((dirty, busy)) = home_pid.and_then(platform_win::draft::marked) {
        summary.documents += usize::from(dirty);
        summary.writing |= busy;
    }
    let readers = CANVASES.with(|items| {
        let items = items.try_borrow().ok()?;
        let mut readers = Vec::new();
        for c in items.values() {
            let (dirty, busy) = reannotate::pending(c);
            summary.edits += usize::from(dirty);
            summary.writing |= busy;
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
            "未保存的编辑\n截图修订与贴图 {}　文档与录屏编辑 {}　译文草稿 {}",
            "Unsaved changes\nScreenshot or pin edits {}   Documents and recording edits {}   Translation drafts {}",
            "未儲存的編輯\n截圖修訂與貼圖 {}　文件與錄影編輯 {}　譯文草稿 {}",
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
