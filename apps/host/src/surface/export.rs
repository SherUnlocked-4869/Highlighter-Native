//! A single image export in flight for the host. Closing a pin detaches only feedback.
use super::*;
mod pdf;
use std::{fs, os::windows::fs::MetadataExt, thread};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

pub(super) const TIMER: usize = 102;
type Outcome = Result<(), &'static str>;
struct Job {
    window: HWND,
    pdf: bool,
    worker: thread::JoinHandle<Outcome>,
}
thread_local! {
    static ACTIVE: RefCell<Option<Job>> = const { RefCell::new(None) };
}
fn write(image: Snapshot) -> Outcome {
    #[cfg(not(test))]
    let directory = std::env::current_exe()
        .map_err(|_| "无法确定截图目录")?
        .with_file_name("Screenshots");
    #[cfg(test)]
    let directory = super::capture_probe::staging().join("Screenshots");
    if let Err(error) = fs::create_dir(&directory)
        && error.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err("无法创建 Screenshots，请检查目录权限");
    }
    let meta = fs::symlink_metadata(&directory).map_err(|_| "无法读取截图目录")?;
    if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err("Screenshots 必须是普通文件夹");
    }
    save::png(image, &directory).map(|_| ())
}

pub(super) fn needs_feedback(hwnd: HWND) -> bool {
    ACTIVE.with_borrow(|job| job.as_ref().is_some_and(|j| j.window == hwnd))
        || CANVASES.with_borrow(|all| {
            all.get(&hwnd)
                .is_some_and(|c| c.notices.save_error.is_some())
        })
}

fn feedback(hwnd: HWND, result: Outcome, message: &'static str) {
    update(hwnd, |c| {
        c.notices.save_error = result.err();
        c.editor.status = result.ok().map(|_| message);
    });
    unsafe {
        InvalidateRect(hwnd, null_mut(), 0);
        SetTimer(hwnd, FEEDBACK, 2800, None);
    }
}

fn begin(hwnd: HWND, path: Option<std::path::PathBuf>) -> Outcome {
    let pdf = path.is_some();
    if ACTIVE.with_borrow(|job| {
        job.as_ref()
            .is_some_and(|j| !j.window.is_null() || !j.worker.is_finished())
    }) {
        return Err("正在保存上一张截图");
    }
    let image = CANVASES
        .with_borrow(|all| all.get(&hwnd).and_then(Snapshot::render))
        .ok_or("未保存，无法生成图片")?;
    if unsafe { SetTimer(hwnd, TIMER, 100, None) } == 0 {
        return Err("无法跟踪保存结果，未保存");
    }
    match thread::Builder::new()
        .name("save-capture".into())
        .spawn(move || match path {
            Some(path) => pdf::write(image, path),
            None => write(image),
        }) {
        Ok(worker) => {
            ACTIVE.set(Some(Job {
                window: hwnd,
                pdf,
                worker,
            }));
            Ok(())
        }
        Err(_) => {
            unsafe {
                KillTimer(hwnd, TIMER);
            }
            Err("无法启动截图保存")
        }
    }
}

pub(super) fn start(hwnd: HWND) {
    feedback(hwnd, begin(hwnd, None), "正在保存 PNG…");
}

pub(super) fn pdf(hwnd: HWND) {
    let token = CANVASES.with_borrow(|all| all.get(&hwnd).map(|c| c.bmp));
    match pdf::choose(hwnd) {
        Ok(Some(path))
            if session::foreground(hwnd)
                && CANVASES.with_borrow(|all| {
                    all.get(&hwnd)
                        .is_some_and(|c| !c.pinned && Some(c.bmp) == token)
                }) =>
        {
            feedback(hwnd, begin(hwnd, Some(path)), "正在导出 PDF…");
        }
        Err(message) => feedback(hwnd, Err(message), ""),
        _ => {}
    }
}

pub(super) fn progress(hwnd: HWND) {
    let finished =
        ACTIVE.with_borrow_mut(|job| job.take_if(|j| j.window == hwnd && j.worker.is_finished()));
    if let Some(job) = finished {
        unsafe {
            KillTimer(hwnd, TIMER);
        }
        let result = job.worker.join().unwrap_or(Err("保存线程异常结束"));
        feedback(
            hwnd,
            result,
            if job.pdf {
                "已导出 PDF"
            } else {
                "PNG 已保存到程序旁的 Screenshots 文件夹"
            },
        );
    }
}

pub(super) fn detach(hwnd: HWND) {
    ACTIVE.with_borrow_mut(|job| {
        if let Some(job) = job
            && job.window == hwnd
        {
            job.window = null_mut();
        }
    });
}

pub(crate) fn finish_export() {
    if let Some(job) = ACTIVE.take() {
        let _ = job.worker.join();
    }
}
