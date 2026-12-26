//! The file write owns its payload. Only a small wake-up token crosses Win32.
use super::*;
use std::sync::{
    atomic::AtomicUsize,
    mpsc::{self, Receiver, TryRecvError},
};

pub(super) struct Worker {
    token: usize,
    results: Receiver<WorkResult>,
    pub(super) handle: thread::JoinHandle<()>,
}

impl Worker {
    pub(super) fn spawn(
        window: HWND,
        name: &'static str,
        run: impl FnOnce() -> WorkResult + Send + 'static,
    ) -> std::io::Result<Self> {
        let window = window as usize;
        Self::launch(name, run, move |token| unsafe {
            // A lost message, a closed owner or an unwinding worker is safe.
            // The existing timer can collect the result or a disconnected channel.
            PostMessageW(window as HWND, READY, token, 0);
        })
    }

    fn launch(
        name: &'static str,
        run: impl FnOnce() -> WorkResult + Send + 'static,
        wake: impl FnOnce(usize) + Send + 'static,
    ) -> std::io::Result<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(1);
        let token = NEXT.fetch_add(1, Ordering::Relaxed);
        let (tx, results) = mpsc::sync_channel(1);
        let handle = thread::Builder::new().name(name.into()).spawn(move || {
            if tx.send(run()).is_ok() {
                wake(token);
            }
        })?;
        Ok(Self {
            token,
            results,
            handle,
        })
    }
}

pub(super) fn take(window: HWND, token: Option<usize>) -> Option<(Job, WorkResult)> {
    ACTIVE.with_borrow_mut(|slot| {
        let job = slot.as_ref()?;
        if window.is_null() || job.window != window || token.is_some_and(|t| t != job.worker.token)
        {
            return None;
        }
        let result = match job.worker.results.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err("保存线程异常结束"),
        };
        Some((slot.take()?, result))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    pub(super) fn install(worker: Worker, window: HWND) {
        ACTIVE.set(Some(Job {
            worker,
            window,
            success: "ok",
            delivery: None,
            table_cancel: None,
            close_on_success: true,
        }));
    }

    #[test]
    fn receipt_precedes_worker_exit_and_wrong_or_duplicate_messages_do_nothing() {
        let owner = 123usize as HWND;
        let (tx, rx) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let worker = Worker::launch(
            "receipt",
            || Ok(Completed::File),
            move |token| {
                tx.send(token).unwrap();
                wait.recv_timeout(Duration::from_secs(5)).unwrap();
            },
        )
        .unwrap();
        install(worker, owner);
        assert_eq!(writing(), Some(true));
        let token = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(take(owner, Some(token + 1)).is_none());
        assert!(take(999usize as HWND, Some(token)).is_none());
        changed(owner);
        let (job, result) = take(owner, Some(token)).unwrap();
        assert_eq!(writing(), Some(false));
        assert!(matches!(result, Ok(Completed::File)));
        assert!(!job.close_on_success);
        assert!(!job.worker.handle.is_finished());
        assert!(take(owner, None).is_none());
        assert!(take(owner, Some(token)).is_none());
        release.send(()).unwrap();
        job.worker.handle.join().unwrap();
    }

    #[test]
    fn timer_recovers_failed_wakeup_and_never_consumes_half_finished_work() {
        let owner = 125usize as HWND;
        for error in [
            "无法创建截图导出目录，请检查路径和权限",
            "截图写入失败",
            "PNG 已保存，历史版本未写入，请刷新截图历史",
        ] {
            let (tx, rx) = mpsc::channel();
            let (go, wait) = mpsc::channel();
            let worker = Worker::launch(
                "receipt",
                move || {
                    wait.recv_timeout(Duration::from_secs(5)).unwrap();
                    Err(error)
                },
                move |_| tx.send(()).unwrap(),
            )
            .unwrap();
            let token = worker.token;
            install(worker, owner);
            assert!(take(owner, None).is_none());
            assert!(take(owner, Some(token)).is_none());
            go.send(()).unwrap();
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
            let (job, outcome) = take(owner, None).unwrap();
            assert_eq!(outcome.err(), Some(error));
            assert!(take(owner, Some(token)).is_none());
            job.worker.handle.join().unwrap();
        }
    }

    #[test]
    fn detached_file_write_still_finishes_and_reused_window_ignores_it() {
        let owner = 124usize as HWND;
        let (go, wait) = mpsc::channel();
        let (tx, rx) = mpsc::channel();
        let worker = Worker::launch(
            "receipt",
            move || {
                wait.recv_timeout(Duration::from_secs(5)).unwrap();
                Ok(Completed::File)
            },
            move |t| tx.send(t).unwrap(),
        )
        .unwrap();
        install(worker, owner);
        detach(owner);
        go.send(()).unwrap();
        finish_export();
        let previous = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let new = Worker::launch("receipt", || Ok(Completed::File), |_| {}).unwrap();
        install(new, owner);
        assert!(take(owner, Some(previous)).is_none());
        finish_export();
    }

    #[test]
    fn a_closed_editor_keeps_the_session_result_but_cancelled_recognition_does_not_change_it() {
        let owner = 132usize as HWND;
        let (tx,rx) = mpsc::channel();
        let run = status::watch(Some("PNG 已保存"), true, move || {
            rx.recv_timeout(Duration::from_secs(3)).unwrap();
            Err("PNG 已保存，截图历史写入失败")
        });
        install(Worker::launch("receipt", run, |_| {}).unwrap(),owner);
        detach(owner);
        tx.send(()).unwrap();
        finish_export();
        let label = status::label().unwrap();
        let text = String::from_utf16_lossy(&label);
        assert!(text.contains(tr("PNG 已保存，截图历史写入失败")));
        let _ = status::watch(None, false, ||Err("取消"))();
        assert_eq!(status::label().unwrap(),label);
    }

    #[test]
    fn disconnected_worker_resolves_to_error_once() {
        let owner = 126usize as HWND;
        let (tx, results) = mpsc::sync_channel(1);
        drop(tx);
        install(
            Worker {
                token: 1,
                results,
                handle: thread::spawn(|| {}),
            },
            owner,
        );
        let (job, outcome) = take(owner, None).unwrap();
        assert_eq!(outcome.err(), Some("保存线程异常结束"));
        assert!(take(owner, None).is_none());
        job.worker.handle.join().unwrap();
    }
}

#[cfg(all(test, not(debug_assertions)))]
mod timings;
