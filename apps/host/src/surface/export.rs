//! Closing a pin cancels pending table OCR, never a file write already requested.
use super::*;
pub(crate) mod file;
use crate::table::Workbook;
pub(super) mod pdf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::{fs, os::windows::fs::MetadataExt, thread};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

pub(super) const TIMER: usize = 102;
pub(super) const READY: u32 = WM_APP + 145;
type WorkResult = Result<Completed, &'static str>;
mod receipt;
pub(crate) mod status;
use receipt::Worker;
type Outcome = Result<(), &'static str>;
enum Completed {
    File,
    Table(Workbook, bool),
    History(gallery::Saved),
}
struct Job {
    window: HWND,
    success: &'static str,
    close_on_success: bool,
    delivery: Option<drafts::Output>,
    table_cancel: Option<Arc<AtomicBool>>,
    worker: Worker,
}
thread_local! {
    static ACTIVE: RefCell<Option<Job>> = const { RefCell::new(None) };
}
fn file_plan(
    history: bool,
    pinned: bool,
    pdf: bool,
    board: bool,
    save_as: bool,
    record: bool,
) -> (Option<gallery::Source>, bool) {
    if history || pinned || pdf {
        return (None, false);
    }
    let source = if board {
        gallery::Source::Canvas
    } else if save_as {
        gallery::Source::SaveAs
    } else {
        gallery::Source::Quick
    };
    (record.then_some(source), true)
}

#[test]
fn exporting_history_never_closes_the_editor_or_advances_a_revision() {
    for record in [true, false] {
        for save_as in [true, false] {
            assert_eq!(
                file_plan(true, false, false, false, save_as, record),
                (None, false)
            );
            assert_eq!(
                file_plan(false, false, false, false, save_as, record),
                (
                    record.then_some(if save_as {
                        gallery::Source::SaveAs
                    } else {
                        gallery::Source::Quick
                    }),
                    true
                )
            );
        }
    }
}

fn reuse_png(archive: Option<gallery::Source>, history: bool, pdf: bool) -> bool {
    !history && !pdf && archive == Some(gallery::Source::Quick)
}

#[test]
fn only_ordinary_quick_png_can_share_the_export() {
    use gallery::Source;
    for source in Source::ALL {
        assert_eq!(
            reuse_png(Some(source), false, false),
            source == Source::Quick
        );
        assert!(!reuse_png(Some(source), true, false));
        assert!(!reuse_png(Some(source), false, true));
    }
    assert!(!reuse_png(None, false, false));
}

pub(crate) fn directory() -> Result<std::path::PathBuf, &'static str> {
    #[cfg(not(test))]
    let directory = match crate::settings::output::preferred()? {
        Some(path) => path,
        None => std::env::current_exe()
            .map_err(|_| "无法确定截图目录")?
            .with_file_name("Screenshots"),
    };
    #[cfg(test)]
    let directory = super::capture_probe::staging().join("Screenshots");
    prepare_directory(directory)
}

pub(super) fn prepare_directory(
    directory: std::path::PathBuf,
) -> Result<std::path::PathBuf, &'static str> {
    // A typed folder can have missing parents. Never silently save to a
    // different location when the configured destination is unavailable.
    fs::create_dir_all(&directory).map_err(|_| "无法创建截图导出目录，请检查路径和权限")?;
    let meta = fs::symlink_metadata(&directory).map_err(|_| "无法读取截图导出目录")?;
    if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err("截图导出目录必须是普通文件夹");
    }
    Ok(directory)
}

pub(super) fn needs_feedback(hwnd: HWND) -> bool {
    ACTIVE.with_borrow(|job| job.as_ref().is_some_and(|j| j.window == hwnd))
        || CANVASES.with_borrow(|all| {
            all.get(&hwnd)
                .is_some_and(|c| c.notices.save_error.is_some())
        })
}

pub(super) fn writing() -> Option<bool> {
    ACTIVE.with(|slot| {
        Some(slot.try_borrow().ok()?.as_ref().is_some_and(|job| {
            job.table_cancel.is_none()
                && (!job.window.is_null() || !job.worker.handle.is_finished())
        }))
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

fn begin(hwnd: HWND, path: Option<std::path::PathBuf>, pdf: bool) -> Outcome {
    if ACTIVE.with_borrow(|job| {
        job.as_ref()
            .is_some_and(|j| !j.window.is_null() || !j.worker.handle.is_finished())
    }) {
        return Err("正在保存上一张截图");
    }
    let (image, delivery) = CANVASES
        .with_borrow_mut(|all| {
            let c = all.get_mut(&hwnd)?;
            Some((Snapshot::finished(c)?, drafts::Output::submit(c)))
        })
        .ok_or("未保存，无法生成图片")?;
    if unsafe { SetTimer(hwnd, TIMER, 100, None) } == 0 {
        return Err("无法跟踪保存结果，未保存");
    }
    // A history editor's PNG is always an independent file. Only the explicit
    // revision and copy commands may clear dirty state or advance the head.
    let history = reannotate::history(hwnd)
        || reannotate::missing_target(hwnd)
        || CANVASES.with_borrow(|all| all.get(&hwnd).is_some_and(reannotate::reflow::blocked));
    let (archive, close) = CANVASES.with_borrow(|all| {
        let Some(c) = all.get(&hwnd) else {
            return (None, false);
        };
        file_plan(
            history,
            c.pinned,
            pdf,
            c.editor.whiteboard,
            path.is_some(),
            !c.editor.skip_history && gallery::enabled(),
        )
    });
    let success = if pdf {
        "已导出 PDF"
    } else {
        "PNG 已保存"
    };
    let run = status::watch(Some(success), true, move || {
        let image = if pdf { image.opaque() } else { image };
        let saved = match path {
            Some(path) => {
                if gallery::managed_name(&path) {
                    return Err("该名称由截图历史管理，请换一个文件名");
                }
                file::write(&image, path, pdf)?;
                None
            }
            None => {
                let reuse = reuse_png(archive, history, pdf);
                let (_, file) = save::write_new_png(&directory()?, false, reuse, |output| {
                    save::encode_png(&image, output)
                })?;
                file
            }
        };
        if let Some(source) = archive {
            gallery::saved(&image, source, saved)?;
        }
        Ok(Completed::File)
    });
    match Worker::spawn(hwnd, "save-capture", run) {
        Ok(worker) => {
            ACTIVE.set(Some(Job {
                window: hwnd,
                delivery,
                table_cancel: None,
                success,
                close_on_success: close && session::foreground(hwnd),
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

pub(super) fn save_marked(hwnd: HWND, image: Snapshot) {
    let Some(id) = pin::interactive_id(hwnd) else {
        return;
    };
    match file::choose(hwnd, false) {
        Ok(Some(path)) if session::foreground(hwnd) && pin::interactive_id(hwnd) == Some(id) => {
            let result = document_job(hwnd, "标注图已保存", move || {
                file::write(&image, path, false).map(|_| None)
            });
            feedback(hwnd, result, "正在保存标注图…");
        }
        Err(message) => feedback(hwnd, Err(message), ""),
        _ => {}
    }
}

pub(super) fn save_document(hwnd: HWND, path: std::path::PathBuf, text: String) {
    use std::io::Write;
    let result = document_job(hwnd, "文档已保存", move || {
        file::write_to(path, |mut output| {
            output.write_all(text.as_bytes())?;
            output.flush()
        })?;
        Ok(None)
    });
    feedback(hwnd, result, "正在保存文档…");
}

pub(super) fn start(hwnd: HWND) {
    if reannotate::missing_target(hwnd) {
        save_png_as(hwnd);
        return;
    }
    let fast = CANVASES
        .with_borrow(|all| all.get(&hwnd)?.editor.fast_save)
        .unwrap_or_else(|| crate::STATE.with_borrow(|s| s.fast_save));
    if (fast && !matches!(crate::settings::output::preferred(), Ok(None)))
        || !session::foreground(hwnd)
    {
        feedback(hwnd, begin(hwnd, None, false), "正在保存 PNG…");
    } else {
        dialog(hwnd, false);
    }
}

pub(super) fn document_job(
    hwnd: HWND,
    success: &'static str,
    run: impl FnOnce() -> Result<Option<Workbook>, &'static str> + Send + 'static,
) -> Outcome {
    schedule(hwnd, success, None, move || {
        run().map(|book| book.map_or(Completed::File, |book| Completed::Table(book, false)))
    })
}

pub(super) fn history_job(
    hwnd: HWND,
    success: &'static str,
    run: impl FnOnce() -> Result<gallery::Saved, &'static str> + Send + 'static,
) -> Outcome {
    schedule(hwnd, success, None, move || run().map(Completed::History))
}

fn schedule(
    hwnd: HWND,
    success: &'static str,
    table_cancel: Option<Arc<AtomicBool>>,
    run: impl FnOnce() -> Result<Completed, &'static str> + Send + 'static,
) -> Outcome {
    if ACTIVE.with_borrow(|job| {
        job.as_ref()
            .is_some_and(|j| !j.window.is_null() || !j.worker.handle.is_finished())
    }) {
        return Err("正在处理上一张图片");
    }
    if unsafe { SetTimer(hwnd, TIMER, 100, None) } == 0 {
        return Err("无法跟踪导出结果");
    }
    // Recognition can be cancelled without choosing a file. Only the
    // following explicit workbook save should replace the last receipt.
    let run = status::watch(table_cancel.is_none().then_some(success), false, run);
    match Worker::spawn(hwnd, "image-export", run) {
        Ok(worker) => {
            ACTIVE.set(Some(Job {
                window: hwnd,
                delivery: None,
                table_cancel,
                success,
                close_on_success: false,
                worker,
            }));
            Ok(())
        }
        Err(_) => {
            unsafe {
                KillTimer(hwnd, TIMER);
            }
            Err("无法启动文档处理")
        }
    }
}
pub(super) fn table(hwnd: HWND) {
    let Some((image, private)) = CANVASES.with_borrow(|all| {
        let canvas = all.get(&hwnd)?;
        Some((Snapshot::recognition(canvas)?, canvas.editor.skip_history))
    }) else {
        feedback(hwnd, Err("无法读取图片"), "");
        return;
    };
    let cancel = Arc::new(AtomicBool::new(false));
    feedback(
        hwnd,
        schedule(hwnd, "表格已保存", Some(cancel.clone()), move || {
            let (w, h, pixels) = image.frame();
            Workbook::recognize(w, h, pixels, true, &cancel)
                .map(|book| Completed::Table(book, private))
        }),
        "正在识别表格…",
    );
}

pub(super) fn save_png_as(hwnd: HWND) {
    dialog(hwnd, false);
}

pub(super) fn pdf(hwnd: HWND) {
    dialog(hwnd, true);
}

fn dialog(hwnd: HWND, pdf: bool) {
    choose_output(hwnd, pdf, false);
}

pub(super) fn rescue(hwnd: HWND) {
    choose_output(hwnd, false, true);
}

fn choose_output(hwnd: HWND, pdf: bool, rescue: bool) {
    if ACTIVE.with_borrow(|job| {
        job.as_ref()
            .is_some_and(|j| !j.window.is_null() || !j.worker.handle.is_finished())
    }) {
        feedback(hwnd, Err("正在保存上一张截图"), "");
        return;
    }
    let token = CANVASES.with_borrow(|all| all.get(&hwnd).map(|c| (c.bmp, reannotate::epoch(c))));
    // A recovery dialog must not be centered on the disconnected monitor.
    match file::choose(if rescue { null_mut() } else { hwnd }, pdf) {
        Ok(Some(path))
            if (rescue || session::foreground(hwnd))
                && CANVASES.with_borrow(|all| {
                    all.get(&hwnd).is_some_and(|c| {
                        reannotate::reflow::blocked(c) == rescue
                            && Some((c.bmp, reannotate::epoch(c))) == token
                    })
                }) =>
        {
            feedback(
                hwnd,
                begin(hwnd, Some(path), pdf),
                if pdf {
                    "正在导出 PDF…"
                } else {
                    "正在保存 PNG…"
                },
            );
        }
        Err(message) => feedback(hwnd, Err(message), ""),
        _ => {}
    }
}

// Never close on a late receipt after the user has started another operation.
pub(super) fn changed(hwnd: HWND) {
    ACTIVE.with_borrow_mut(|active| {
        if let Some(job) = active
            && job.window == hwnd
        {
            job.close_on_success = false;
        }
    });
}

pub(super) fn progress(hwnd: HWND, token: Option<usize>) {
    if let Some((job, result)) = receipt::take(hwnd, token) {
        unsafe {
            KillTimer(hwnd, TIMER);
        }
        let mut target = None;
        let mut success = job.success;
        let result = match result {
            Ok(Completed::Table(workbook, private)) => {
                if !session::foreground(hwnd) {
                    feedback(hwnd, Err("请返回原窗口重新识别表格"), "");
                    return;
                }
                let identity = CANVASES
                    .with_borrow(|all| all.get(&hwnd).map(|v| (v.bmp, reannotate::epoch(v))));
                match workbook.preview(hwnd, private) {
                    Ok(Some(path))
                        if session::foreground(hwnd)
                            && CANVASES.with_borrow(|all| {
                                all.get(&hwnd).is_some_and(|v| {
                                    Some((v.bmp, reannotate::epoch(v))) == identity
                                })
                            }) =>
                    {
                        feedback(
                            hwnd,
                            document_job(hwnd, "表格已保存", move || {
                                workbook.save(path).map(|_| None)
                            }),
                            "正在保存表格…",
                        );
                    }
                    Err(message) => feedback(hwnd, Err(message), ""),
                    _ => update(hwnd, |c| c.editor.status = None),
                }
                return;
            }
            Ok(Completed::History(gallery::Saved::Copy(edit))) => {
                if edit.flat_only {
                    success = pick(
                        "已切换到合成图副本，标注不再分层保存",
                        "Editing the flattened copy. Layers will not be saved.",
                        "已切換至合成圖副本，標註不再分層儲存",
                    );
                }
                target = Some(edit);
                Ok(())
            }
            Ok(Completed::History(gallery::Saved::Conflict)) => {
                if reannotate::conflict(hwnd) {
                    return;
                }
                Err(pick(
                    "截图历史版本冲突，已保留编辑内容",
                    "History changed. Your edits are still open.",
                    "截圖歷史版本衝突，已保留編輯內容",
                ))
            }
            Ok(Completed::File | Completed::History(gallery::Saved::Updated)) => Ok(()),
            Err(message) => Err(message),
        };
        let close_editor = reannotate::saved(hwnd, result.is_ok(), target);
        if result.is_ok()
            && job.delivery.is_none_or(|ticket| ticket.complete(hwnd))
            && (job.close_on_success || close_editor)
            && session::foreground(hwnd)
            && placement::current(hwnd).is_some_and(|(_, pin)| !pin)
        {
            unsafe {
                DestroyWindow(hwnd);
            }
            return;
        }
        feedback(hwnd, result, success);
    }
}

pub(super) fn detach(hwnd: HWND) {
    ACTIVE.with_borrow_mut(|job| {
        if let Some(job) = job
            && job.window == hwnd
        {
            job.window = null_mut();
            if let Some(cancel) = &job.table_cancel {
                cancel.store(true, Ordering::Release);
            }
        }
    });
}

pub(crate) fn finish_export() {
    if let Some(job) = ACTIVE.take() {
        if let Some(cancel) = &job.table_cancel {
            cancel.store(true, Ordering::Release);
        }
        let _ = job.worker.handle.join();
    }
}
