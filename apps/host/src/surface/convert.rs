//! Image → Markdown/HTML. Freeze the masked pixels at the user's format
//! choice. A simplified toolbar always requires a separate send confirmation.
use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, TryRecvError},
};

pub(super) const READY: u32 = WM_APP + 86;
struct Job {
    window: HWND,
    bitmap: HBITMAP,
    html: bool,
    cancel: Arc<AtomicBool>,
    reply: Receiver<Result<String, String>>,
}
thread_local! {
    static ACTIVE:RefCell<Option<Job>>=const {RefCell::new(None)};
}

fn notice(hwnd: HWND, message: Option<&'static str>) {
    update(hwnd, |c| c.editor.status = message);
    unsafe {
        KillTimer(hwnd, FEEDBACK);
        if message.is_some() {
            SetTimer(hwnd, FEEDBACK, 3000, None);
        }
        InvalidateRect(hwnd, null_mut(), 0);
    }
}

pub(super) fn start(hwnd: HWND, html: bool) {
    let busy = ACTIVE.with_borrow_mut(|job| {
        if job.as_ref().is_some_and(|j| {
            j.window.is_null() && !matches!(j.reply.try_recv(), Err(TryRecvError::Empty))
        }) {
            *job = None;
        }
        job.is_some()
    });
    if busy {
        return notice(hwnd, Some("正在转换上一张图片"));
    }
    let Some((bitmap, image, confirm)) = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        Some((c.bmp, Snapshot::recognition(c)?, c.editor.simple_toolbar))
    }) else {
        return notice(hwnd, Some("无法生成遮挡后的选区，未发送图片"));
    };
    let confirmed = if confirm {
        let target = match crate::ai::vision::destination() {
            Ok(target) => target,
            Err(error) => {
                unsafe {
                    MessageBoxW(
                        hwnd,
                        wide(tr(&error)).as_ptr(),
                        wide(tr("图片转文档")).as_ptr(),
                        MB_OK | MB_ICONWARNING,
                    )
                };
                return;
            }
        };
        let format = if html { "HTML" } else { "Markdown" };
        let (width, height, _) = image.frame();
        let text = platform_win::tr_format!(
            "将选区图片（{width} × {height}）和转换指令发送到以下服务以生成 {format}，可能产生费用。\n\n{} · {}\n{}\n\n确认发送？",
            "Send the selected image ({width} × {height}) and instructions to generate {format}? Charges may apply.\n\n{} · {}\n{}\n\nSend now?",
            "將選區圖片（{width} × {height}）與轉換指令傳送至下列服務以產生 {format}，可能產生費用。\n\n{} · {}\n{}\n\n確認傳送？",
            target.name,
            target.model,
            target.document_address()
        );
        let choice = unsafe {
            MessageBoxW(
                hwnd,
                wide(&text).as_ptr(),
                wide(tr("图片转文档")).as_ptr(),
                MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
            )
        };
        if choice != IDYES
            || !session::foreground(hwnd)
            || !CANVASES
                .with_borrow(|map| map.get(&hwnd).is_some_and(|c| c.bmp == bitmap && !c.pinned))
            || ACTIVE.with_borrow(Option::is_some)
        {
            return;
        }
        Some(target)
    } else {
        None
    };
    let dest = hwnd as usize;
    let cancel = Arc::new(AtomicBool::new(false));
    let stop = cancel.clone();
    let (send, reply) = mpsc::sync_channel(1);
    if std::thread::Builder::new()
        .name("image-document".into())
        .spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crate::ai::vision::convert(image, html, confirmed, &stop)
            }))
            .unwrap_or_else(|_| Err("图片转文档失败".into()));
            if send.send(result).is_ok() && !stop.load(Ordering::Acquire) {
                unsafe {
                    PostMessageW(dest as HWND, READY, 0, 0);
                }
            }
        })
        .is_err()
    {
        return notice(hwnd, Some("无法启动图片转文档"));
    }
    ACTIVE.set(Some(Job {
        window: hwnd,
        bitmap,
        html,
        cancel,
        reply,
    }));
    update(hwnd, |c| {
        c.editor.status = Some(if html {
            "正在转为 HTML…"
        } else {
            "正在转为 Markdown…"
        })
    });
    unsafe {
        KillTimer(hwnd, FEEDBACK);
        InvalidateRect(hwnd, null_mut(), 0);
    }
}

pub(super) fn detach(hwnd: HWND) {
    ACTIVE.with_borrow_mut(|job| {
        if let Some(j) = job.as_mut().filter(|j| j.window == hwnd) {
            j.cancel.store(true, Ordering::Release);
            j.window = null_mut();
        }
    });
}

pub(super) fn reactivate(hwnd: HWND) {
    if ACTIVE.with_borrow(|slot| slot.as_ref().is_some_and(|j| j.window == hwnd)) {
        unsafe {
            PostMessageW(hwnd, READY, 0, 0);
        }
    }
}

pub(super) fn finish(hwnd: HWND) {
    if !session::foreground(hwnd) {
        return;
    }
    let Some((job, result)) = ACTIVE.with_borrow_mut(|slot| {
        let job = slot.as_ref().filter(|j| j.window == hwnd)?;
        let result = match job.reply.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err("图片转换意外中断".into()),
        };
        Some((slot.take()?, result))
    }) else {
        return;
    };
    let current = || {
        CANVASES.with_borrow(|all| {
            all.get(&hwnd)
                .is_some_and(|c| c.bmp == job.bitmap && !c.pinned)
        })
    };
    if !current() {
        return;
    }
    notice(hwnd, None);
    let text = match result {
        Ok(text) => text,
        Err(why) => {
            unsafe {
                MessageBoxW(
                    hwnd,
                    wide(tr(&why)).as_ptr(),
                    wide(tr("图片转文档")).as_ptr(),
                    MB_OK | MB_ICONWARNING,
                );
            }
            return;
        }
    };
    let ext = if job.html { "html" } else { "md" };
    match export::file::choose_format(hwnd, ext) {
        Ok(Some(path)) if current() && session::foreground(hwnd) => {
            export::save_document(hwnd, path, text);
        }
        Err(reason) => notice(hwnd, Some(reason)),
        _ => {}
    }
}
