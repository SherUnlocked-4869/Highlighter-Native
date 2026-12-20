//! A reviewer belongs to the OCR view that spawned it. Replacing that
//! view tears down both pipe endpoints and the child job in one step.
use super::*;
use crate::{
    comparison::{Request, Row, Update},
    ui_process::UiChild,
};
use std::io::Write;
use std::sync::mpsc::SyncSender;

pub(super) struct Session {
    child: UiChild,
    send: SyncSender<Update>,
    inbox: Receiver<Request>,
}

fn row(c: &Canvas, p: &paragraphs::Paragraph) -> Row {
    // Bound colour reads on long, mostly off-screen documents. Unclassified
    // entries still retain all source text and their original structural role.
    let link = p.lines[0] < paragraphs::MAX_PARAGRAPHS
        && matches!(p.role(), "list" | "body")
        && c.editor.recognition.layout.borrow_mut().is_link(c.dc, p);
    Row {
        id: p.lines[0],
        kind: match (link, p.role()) {
            (true, "list") => "list-link",
            (true, _) => "link",
            (_, role) => role,
        }
        .into(),
        source: p.source.clone(),
        translation: String::from_utf16_lossy(&p.translated),
        edited: p.edited,
        busy: p.busy,
        restorable: p.manual.is_some() && !p.edited,
    }
}

impl Session {
    fn spawn(host: HWND, start: Update) -> std::io::Result<Self> {
        let program = std::env::current_exe()?.with_file_name("highlighter-native.exe");
        let mut child = UiChild::spawn(&program, &["--paragraph-review"], true)?;
        let mut output = child.stdin.take().ok_or(std::io::ErrorKind::BrokenPipe)?;
        let mut input = child.stdout.take().ok_or(std::io::ErrorKind::BrokenPipe)?;
        let dest = host as usize;
        if matches!(&start, Update::Open { activate: true, .. }) {
            unsafe {
                AllowSetForegroundWindow(child.id());
            }
        }
        let (send, outgoing) = mpsc::sync_channel::<Update>(8);
        let (commands, inbox) = mpsc::sync_channel::<Request>(8);
        std::thread::Builder::new()
            .name("paragraph-display".into())
            .spawn(move || {
                if output
                    .write_all(platform_win::session::PARAGRAPH_PROTOCOL)
                    .is_err()
                    || start.send(&mut output).is_err()
                {
                    return;
                }
                for event in outgoing {
                    if event.send(&mut output).is_err() {
                        break;
                    }
                }
            })?;
        std::thread::Builder::new()
            .name("paragraph-edits".into())
            .spawn(move || {
                while let Ok(action) = Request::receive(&mut input) {
                    if commands.send(action).is_err() {
                        break;
                    }
                    unsafe {
                        PostMessageW(dest as HWND, READY, 0, 0);
                    }
                }
                drop(commands);
                unsafe {
                    PostMessageW(dest as HWND, READY, 0, 0);
                }
            })?;
        Ok(Self { child, send, inbox })
    }
}

pub(super) fn open(hwnd: HWND, paragraph: Option<usize>) {
    // An ordinary click on the image must not keep resizing or activating
    // the reader while the user is comparing several passages.
    if let Some(i) = paragraph
        && CANVASES.with_borrow(|all| {
            all.get(&hwnd).is_some_and(|c| {
                let v = &c.editor.recognition;
                v.mode == DisplayMode::Compare
                    && v.review.as_ref().is_some_and(|s| !s.child.exited())
            })
        })
    {
        scroll(hwnd, i);
        return;
    }
    show(hwnd, paragraph, true);
}
pub(super) fn automatic(hwnd: HWND) {
    show(hwnd, Some(0), false);
}

fn show(hwnd: HWND, paragraph: Option<usize>, activate: bool) {
    let Some(id) = pin::interactive_id(hwnd) else {
        return;
    };
    let Some((active, key, existing, limit, previous)) = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        let v = &c.editor.recognition;
        if !v.visible || v.translating || !v.plain.is_null() || v.marks.active() {
            return None;
        }
        let t = v.translated.as_ref()?;
        let i = paragraph
            .or(t.active)
            .or(v.layout.borrow().overflow)
            .or_else(|| t.paragraphs.iter().position(|p| p.translated.is_empty()))
            .unwrap_or(0);
        let existing = v
            .review
            .as_ref()
            .filter(|s| !s.child.exited())
            .map(|s| (s.child.id(), s.send.clone()));
        let limit = existing.is_none()
            && all
                .values()
                .filter(|c| {
                    c.editor
                        .recognition
                        .review
                        .as_ref()
                        .is_some_and(|s| !s.child.exited())
                })
                .count()
                >= 3;
        Some((
            i,
            t.paragraphs.get(i)?.lines[0],
            existing,
            limit,
            v.reader.is_some(),
        ))
    }) else {
        return;
    };
    if limit {
        return notice(hwnd, "请先关闭其他双语对照窗口");
    }
    let Some(rect) = reading::arrange(hwnd, None, None) else {
        return notice(hwnd, "无法打开双语对照窗口");
    };
    if let Some((pid, send)) = existing {
        if activate {
            unsafe {
                AllowSetForegroundWindow(pid);
            }
        }
        if send.try_send(Update::Place(rect)).is_err() || send.try_send(Update::Focus(key)).is_err()
        {
            return notice(hwnd, "双语对照窗口暂时忙碌");
        }
    } else {
        let Some(start) = CANVASES.with_borrow(|all| {
            let c = all.get(&hwnd)?;
            let t = c.editor.recognition.translated.as_ref()?;
            Some(Update::Open {
                owner: hwnd as usize,
                activate,
                resume: c.editor.recognition.position,
                rect,
                active: key,
                items: t.paragraphs.iter().map(|p| row(c, p)).collect(),
            })
        }) else {
            return;
        };
        let Ok(session) = Session::spawn(unsafe { GetWindow(hwnd, GW_OWNER) }, start) else {
            if !previous {
                reading::restore(hwnd)
            }
            return notice(hwnd, "无法打开双语对照窗口");
        };
        update(hwnd, |c| {
            if c.editor.pin.id == id {
                c.editor.recognition.review = Some(session)
            }
        });
    }
    update(hwnd, |c| {
        let v = &mut c.editor.recognition;
        v.show_translation = true;
        v.manual_mode |= activate;
        v.mode = DisplayMode::Compare;
    });
    focus(hwnd, active, paragraph.is_some() || !previous);
}

fn focus(hwnd: HWND, active: usize, reveal: bool) {
    update(hwnd, |c| {
        let v = &mut c.editor.recognition;
        if v.mode != DisplayMode::Compare {
            return;
        }
        if let Some(t) = &mut v.translated
            && let Some(p) = t.paragraphs.get(active)
        {
            t.active = Some(active);
            if reveal
                && p.bounds.w > 0
                && p.bounds.h > 0
                && let Some(view) = &mut c.editor.pin.long
            {
                view.reveal(c.screen, c.selection, p.bounds);
            }
        }
    });
    unsafe {
        InvalidateRect(hwnd, null_mut(), 0);
    }
}

pub(super) fn scroll(hwnd: HWND, index: usize) {
    let sent = CANVASES.with_borrow(|all| {
        let v = &all.get(&hwnd)?.editor.recognition;
        let key = v.translated.as_ref()?.paragraphs.get(index)?.lines[0];
        v.review.as_ref()?.send.try_send(Update::Scroll(key)).ok()
    });
    if sent.is_some() {
        focus(hwnd, index, false)
    }
}

pub(super) fn moved(hwnd: HWND, rect: [i32; 4]) {
    CANVASES.with_borrow(|all| {
        if let Some(v) = all.get(&hwnd).map(|c| &c.editor.recognition)
            && v.mode == DisplayMode::Compare
            && let Some(s) = &v.review
        {
            let _ = s.send.try_send(Update::Place(rect));
        }
    });
}

pub(super) fn hide(hwnd: HWND) {
    let mut failed = false;
    update(hwnd, |c| {
        let v = &mut c.editor.recognition;
        if v.mode == DisplayMode::Compare {
            v.mode = DisplayMode::Overlay;
            failed = v
                .review
                .as_ref()
                .is_some_and(|s| s.send.try_send(Update::Hide).is_err());
        }
    });
    if failed {
        close(hwnd)
    }
}

pub(super) fn close(hwnd: HWND) {
    let mut child = None;
    update(hwnd, |c| {
        let view = &mut c.editor.recognition;
        child = view.review.take();
        if view.mode == DisplayMode::Compare {
            view.mode = DisplayMode::Overlay
        }
    });
    drop(child);
    unsafe {
        InvalidateRect(hwnd, null_mut(), 0);
    }
}

pub(super) fn refresh(hwnd: HWND, error: Option<&str>) {
    let disconnected = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        let v = &c.editor.recognition;
        let s = v.review.as_ref()?;
        let items = v
            .translated
            .as_ref()?
            .paragraphs
            .iter()
            .map(|p| row(c, p))
            .collect();
        Some(
            s.send
                .try_send(Update::Rows {
                    items,
                    error: error.map(str::to_owned),
                })
                .is_err(),
        )
    });
    if disconnected == Some(true) {
        close(hwnd);
        notice(hwnd, "双语对照窗口连接已断开");
    }
}

pub(super) fn notify(hwnd: HWND, index: Option<usize>, error: Option<&str>, saved: bool) {
    let Some(index) = index else { return };
    let disconnected = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        let view = &c.editor.recognition;
        let editor = view.review.as_ref()?;
        let item = row(c, view.translated.as_ref()?.paragraphs.get(index)?);
        Some(
            editor
                .send
                .try_send(Update::Changed {
                    index: item.id,
                    item,
                    error: error.map(str::to_owned),
                    saved,
                })
                .is_err(),
        )
    });
    if disconnected == Some(true) {
        close(hwnd);
        notice(hwnd, "双语对照窗口连接已断开");
    }
}

fn revise(hwnd: HWND, index: usize, text: Option<String>) {
    let mut saved = false;
    update(hwnd, |c| {
        let Some(t) = &mut c.editor.recognition.translated else {
            return;
        };
        let Some(p) = t.paragraphs.get(index).filter(|p| !p.busy) else {
            return;
        };
        let Some(value) = text.or_else(|| p.manual.clone()) else {
            return;
        };
        if value.encode_utf16().count() <= 24_000 {
            saved = t.revise(index, value.trim(), true);
        }
    });
    if saved {
        refresh_text(hwnd);
    }
    notify(
        hwnd,
        Some(index),
        (!saved).then_some("无法保存，请检查译文长度或稍后重试"),
        saved,
    );
}

pub(super) fn poll() {
    // Pipe close and a final command can arrive together. Drain in order
    // so closing immediately after saving cannot discard the last edit.
    while let Some((hwnd, id, request)) = CANVASES.with_borrow(|all| {
        all.iter().find_map(|(&hwnd, c)| {
            let session = c.editor.recognition.review.as_ref()?;
            let action = match session.inbox.try_recv() {
                Ok(action) => Some(action),
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => None,
            };
            Some((hwnd, c.editor.pin.id, action))
        })
    }) {
        let Some(request) = request else {
            close(hwnd);
            continue;
        };
        if pin::interactive_id(hwnd) != Some(id) {
            close(hwnd);
            continue;
        }
        let key = match &request {
            Request::Hidden(position) => {
                let mut hidden = false;
                update(hwnd, |c| {
                    let v = &mut c.editor.recognition;
                    hidden = v.mode != DisplayMode::Compare;
                    if hidden {
                        v.position = Some(*position);
                    }
                });
                if hidden {
                    close(hwnd)
                }
                continue;
            }
            Request::RetryMissing => {
                if let Err(reason) = translate::retry_missing(hwnd, id) {
                    refresh(hwnd, Some(reason));
                }
                continue;
            }
            Request::Focus(i)
            | Request::Scroll(i)
            | Request::Restore(i)
            | Request::Edit(i, _)
            | Request::Retry(i) => *i,
        };
        // Requests may be queued across a supplemental scan. Resolve by the
        // immutable first OCR line, never by a stale visual row number.
        let Some(index) = CANVASES.with_borrow(|all| {
            all.get(&hwnd)?
                .editor
                .recognition
                .translated
                .as_ref()?
                .paragraphs
                .iter()
                .position(|p| p.lines.first() == Some(&key))
        }) else {
            continue;
        };
        match request {
            Request::Hidden(_) | Request::RetryMissing => unreachable!(),
            Request::Focus(_) | Request::Scroll(_) => focus(hwnd, index, true),
            Request::Edit(_, value) => revise(hwnd, index, Some(value)),
            Request::Restore(_) => revise(hwnd, index, None),
            Request::Retry(_) => {
                let error = translate::retry(hwnd, id, index).err();
                notify(hwnd, Some(index), error, false);
            }
        }
    }
}
