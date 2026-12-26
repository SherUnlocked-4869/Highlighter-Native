//! Quick conversion uses the exact masked pixels shown in the native viewer.
//! A conversion cannot be started without the previously reviewed destination.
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

pub(super) struct Review {
    pub(super) source: HWND,
    bitmap: HBITMAP,
    epoch: u64,
    crop: Area,
    revision: u64,
    pub(super) html: bool,
    pub(super) target: crate::ai::vision::Destination,
}

impl Review {
    pub(super) fn same_owner(&self) -> bool {
        CANVASES.with_borrow(|all| all.get(&self.source).is_some_and(|c| c.bmp == self.bitmap))
    }

    fn matches(&self, c: &Canvas) -> bool {
        c.bmp == self.bitmap
            && reannotate::epoch(c) == self.epoch
            && !reannotate::reflow::blocked(c)
            && !c.pinned
            && c.editing
            && c.pass.interactive()
            && !c.editor.composing
            && !c.editor.busy()
            && !reannotate::saving(c)
            && self.crop == c.selection
            && self.revision == c.editor.content_key()
    }

    pub(super) fn current(&self) -> bool {
        CANVASES.with_borrow(|all| all.get(&self.source).is_some_and(|c| self.matches(c)))
    }

    pub(super) fn format(&self) -> &'static str {
        if self.html { "HTML" } else { "Markdown" }
    }

    pub(super) fn send(&self, image: Snapshot) {
        if !session::foreground(self.source) || !self.current() || busy() {
            if self.same_owner() {
                notice(self.source, Some("选区已变化，请重新确认"));
            }
            return;
        }
        submit(
            self.source,
            self.bitmap,
            image,
            self.html,
            self.target.clone(),
        );
    }
}

fn busy() -> bool {
    ACTIVE.with_borrow_mut(|job| {
        if job.as_ref().is_some_and(|j| {
            j.window.is_null() && !matches!(j.reply.try_recv(), Err(TryRecvError::Empty))
        }) {
            *job = None;
        }
        job.is_some()
    })
}

pub(super) fn start(hwnd: HWND, html: bool) {
    if busy() || viewer::active() {
        return notice(hwnd, Some("请先关闭其他预览或等待转换完成"));
    }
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
    let Some((screen, review, image)) = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        let review = Review {
            source: hwnd,
            bitmap: c.bmp,
            epoch: reannotate::epoch(c),
            crop: c.selection,
            revision: c.editor.content_key(),
            html,
            target,
        };
        Some((c.screen, review, Snapshot::recognition(c)?))
    }) else {
        return notice(hwnd, Some("无法生成遮挡后的选区，未发送图片"));
    };
    if !viewer::document(screen, review, image) {
        notice(hwnd, Some("无法打开图片预览，未发送图片"));
    }
}

fn submit(
    hwnd: HWND,
    bitmap: HBITMAP,
    image: Snapshot,
    html: bool,
    confirmed: crate::ai::vision::Destination,
) {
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
    let epoch = CANVASES.with_borrow(|all| all.get(&hwnd).map(reannotate::epoch));
    let current = || {
        CANVASES.with_borrow(|all| {
            all.get(&hwnd).is_some_and(|c| {
                c.bmp == job.bitmap
                    && !c.pinned
                    && Some(reannotate::epoch(c)) == epoch
                    && !reannotate::reflow::blocked(c)
            })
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn displayed_document_is_bound_to_the_crop_and_revision_in_both_layouts() {
        let area = Area {
            x: 0,
            y: 0,
            w: 96,
            h: 64,
        };
        for simple in [false, true] {
            let mut c = Canvas::allocate_dib(area, BitmapSource::Fill(220)).unwrap();
            c.editing = true;
            c.editor.simple_toolbar = simple;
            c.selection = area;
            let review = Review {
                source: null_mut(),
                bitmap: c.bmp,
                epoch: reannotate::epoch(&c),
                crop: c.selection,
                revision: c.editor.content_key(),
                html: false,
                target: serde_json::from_value(serde_json::json!({
                    "name":"synthetic","model":"model","address":"https://service.invalid",
                    "protocol":"openai-chat","provider":"only","request_path":"/document"
                }))
                .unwrap(),
            };
            assert!(review.matches(&c));
            assert_eq!(
                review.target.document_address(),
                "https://service.invalid/document"
            );
            c.selection.w -= 1;
            assert!(!review.matches(&c));
            c.selection = area;
            let original = Snapshot::recognition(&c).unwrap();
            c.editor.redact(&[area]).unwrap();
            assert!(!review.matches(&c));
            let masked = Snapshot::recognition(&c).unwrap();
            assert!(original.frame().2 != masked.frame().2);
        }
    }
}
