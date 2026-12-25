//! A session-only receipt that outlives its editor. Only static, localizable
//! messages can be retained here, never a path, bitmap, OCR result or URL.
use super::*;
use std::sync::Mutex;
const PNG_WARNING: &str = "PNG 已保存，历史版本未写入，请刷新截图历史";
const CONFLICT: &str = "截图历史版本冲突，已保留编辑内容";

#[derive(Default)]
struct Last {
    serial: u64,
    message: Option<&'static str>,
}

impl Last {
    fn begin(&mut self) -> u64 {
        self.serial = self.serial.wrapping_add(1);
        self.message = Some("正在保存…");
        self.serial
    }
    fn finish(&mut self, serial: u64, message: &'static str) {
        if serial == self.serial {
            self.message = Some(message);
        }
    }
}
static LAST: Mutex<Last> = Mutex::new(Last {
    serial: 0,
    message: None,
});

pub(crate) fn label() -> Option<Vec<u16>> {
    let message = LAST.lock().unwrap_or_else(|e| e.into_inner()).message?;
    let title = platform_win::locale::tr("最近保存");
    let detail = tr(message).replace('&', "&&");
    Some(wide(&format!("{title} · {detail}")))
}

pub(in crate::surface) struct Ticket(Option<u64>);
impl Ticket {
    pub(in crate::surface) fn start() -> Self {
        Self(Some(LAST.lock().unwrap_or_else(|e| e.into_inner()).begin()))
    }
    pub(in crate::surface) fn finish(&mut self, message: &'static str) {
        if let Some(n) = self.0.take() {
            LAST.lock()
                .unwrap_or_else(|e| e.into_inner())
                .finish(n, message);
        }
    }
}
impl Drop for Ticket {
    fn drop(&mut self) {
        self.finish("保存线程异常结束");
    }
}

fn message(result: &WorkResult, success: &'static str, file: bool) -> &'static str {
    match result {
        Ok(Completed::History(gallery::Saved::Conflict)) if file => PNG_WARNING,
        Ok(Completed::History(gallery::Saved::Conflict)) => CONFLICT,
        Ok(_) => success,
        Err(reason) => reason,
    }
}

// Allocate the sequence before spawning. A delayed worker must not become
// the newest job by finishing after a more recent one.
pub(super) fn watch(
    success: Option<&'static str>,
    file: bool,
    run: impl FnOnce() -> WorkResult,
) -> impl FnOnce() -> WorkResult {
    let receipt = success.map(|s| (Ticket::start(), s));
    move || {
        let result = run();
        if let Some((mut ticket, success)) = receipt {
            ticket.finish(message(&result, success, file));
        }
        result
    }
}

#[test]
fn old_receipts_cannot_hide_a_newer_result_or_pending_state() {
    let mut state = Last::default();
    let old = state.begin();
    let new = state.begin();
    state.finish(old, "earlier");
    assert_eq!(state.message, Some("正在保存…"));
    state.finish(new, "disk full");
    state.finish(old, "earlier");
    assert_eq!(state.message, Some("disk full"));
}

#[test]
fn history_conflict_does_not_hide_a_written_file() {
    let conflict = Ok(Completed::History(gallery::Saved::Conflict));
    assert_eq!(message(&conflict, "ok", true), PNG_WARNING);
    assert_eq!(message(&conflict, "ok", false), CONFLICT);
    assert_eq!(message(&Err("截图写入失败"), "ok", true), "截图写入失败");
    assert_eq!(message(&Ok(Completed::File), "ok", true), "ok");
}
