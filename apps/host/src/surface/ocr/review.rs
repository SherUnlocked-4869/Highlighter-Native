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

fn row(p: &paragraphs::Paragraph) -> Row {
    Row {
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
        unsafe {
            AllowSetForegroundWindow(child.id());
        }
        let (send, outgoing) = mpsc::sync_channel::<Update>(8);
        let (commands, inbox) = mpsc::sync_channel::<Request>(8);
        std::thread::Builder::new()
            .name("paragraph-display".into())
            .spawn(move || {
                if output.write_all(b"HLP1").is_err() || start.send(&mut output).is_err() {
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
    let Some(id) = pin::interactive_id(hwnd) else {
        return;
    };
    let Some((active, existing)) = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        let view = &c.editor.recognition;
        if !view.visible || view.translating {
            return None;
        }
        let t = view.translated.as_ref()?;
        let active = paragraph
            .or(t.active)
            .or_else(|| view.layout.borrow().overflow)
            .unwrap_or(0);
        t.paragraphs.get(active)?;
        Some((
            active,
            view.review
                .as_ref()
                .filter(|session| !session.child.exited())
                .map(|session| (session.child.id(), session.send.clone())),
        ))
    }) else {
        return;
    };
    if let Some((pid, send)) = existing {
        unsafe {
            AllowSetForegroundWindow(pid);
        }
        if send.try_send(Update::Focus(active)).is_ok() {
            focus(hwnd, active);
            return;
        }
        return notice(hwnd, "双语对照窗口暂时忙碌");
    }
    // Do not keep a GPUI process per dormant pin. Only explicitly opened
    // comparison windows hold processes, with a fixed upper bound.
    let start = CANVASES.with_borrow(|all| {
        if all
            .values()
            .filter(|c| {
                c.editor
                    .recognition
                    .review
                    .as_ref()
                    .is_some_and(|r| !r.child.exited())
            })
            .count()
            >= 3
        {
            return None;
        }
        let c = all.get(&hwnd)?;
        let a = c.screen;
        Some(Update::Open {
            owner: hwnd as usize,
            rect: [a.x, a.y, a.x + a.w, a.y + a.h],
            active,
            items: c
                .editor
                .recognition
                .translated
                .as_ref()?
                .paragraphs
                .iter()
                .map(row)
                .collect(),
        })
    });
    let Some(start) = start else {
        return notice(hwnd, "请先关闭其他双语对照窗口");
    };
    let Ok(session) = Session::spawn(unsafe { GetWindow(hwnd, GW_OWNER) }, start) else {
        return notice(hwnd, "无法打开双语对照窗口");
    };
    update(hwnd, |c| {
        if c.editor.pin.id == id {
            c.editor.recognition.review = Some(session);
        }
    });
    focus(hwnd, active);
}

fn focus(hwnd: HWND, active: usize) {
    update(hwnd, |c| {
        if let Some(t) = &mut c.editor.recognition.translated
            && active < t.paragraphs.len()
        {
            t.active = Some(active);
        }
    });
    unsafe {
        InvalidateRect(hwnd, null_mut(), 0);
    }
}

pub(super) fn close(hwnd: HWND) {
    update(hwnd, |c| {
        let view = &mut c.editor.recognition;
        view.review = None;
        if let Some(t) = &mut view.translated {
            t.active = None;
        }
    });
    unsafe {
        InvalidateRect(hwnd, null_mut(), 0);
    }
}

pub(super) fn notify(hwnd: HWND, index: Option<usize>, error: Option<&str>, saved: bool) {
    let Some(index) = index else { return };
    let disconnected = CANVASES.with_borrow(|all| {
        let view = &all.get(&hwnd)?.editor.recognition;
        let editor = view.review.as_ref()?;
        let item = row(view.translated.as_ref()?.paragraphs.get(index)?);
        Some(
            editor
                .send
                .try_send(Update::Changed {
                    index,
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
        match request {
            Request::Focus(index) => focus(hwnd, index),
            Request::Edit(index, value) => revise(hwnd, index, Some(value)),
            Request::Restore(index) => revise(hwnd, index, None),
            Request::Retry(index) => {
                let error = translate::retry(hwnd, id, index).err();
                notify(hwnd, Some(index), error, false);
            }
        }
    }
}
