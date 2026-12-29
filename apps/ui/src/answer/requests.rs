//! One worker per result window, created on demand. A stopped request can
//! still own a network handle, so its successor waits until it returns.
use super::{Ack, Arc, AtomicBool, Mutex, Ordering, Update};
use std::{io, sync::mpsc, thread, time::Duration};

#[cfg(test)]
mod tests;

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Queue {
    running: bool,
    next: Option<Job>,
}

struct Current {
    cancel: Arc<AtomicBool>,
    stream: async_channel::WeakSender<Update>,
}

#[derive(Default)]
pub(super) struct Requests {
    queue: Arc<Mutex<Queue>>,
    current: Option<Current>,
}

impl Requests {
    #[cfg(all(test, todo_view_tests))]
    pub(super) fn synthetic_busy(&mut self) {
        let (stream, _) = async_channel::bounded(1);
        self.current = Some(Current {
            cancel: Arc::new(AtomicBool::new(false)),
            stream: stream.downgrade(),
        });
    }

    pub(super) fn start(
        &mut self,
        run: impl FnOnce(&AtomicBool, async_channel::Sender<Update>) + Send + 'static,
    ) -> io::Result<(Arc<AtomicBool>, async_channel::Receiver<Update>)> {
        self.stop();
        let (sender, receiver) = async_channel::bounded(32);
        let stream = sender.downgrade();
        let flag = Arc::new(AtomicBool::new(false));
        let worker_flag = flag.clone();
        let mut queue = self.queue.lock().unwrap();
        if !queue.running {
            let shared = self.queue.clone();
            thread::Builder::new()
                .name("selection-answer".into())
                .spawn(move || {
                    loop {
                        let job = {
                            let mut queue = shared.lock().unwrap();
                            let Some(job) = queue.next.take() else {
                                queue.running = false;
                                return;
                            };
                            job
                        };
                        // A failed job drops its stream. Allow the next round to
                        // proceed instead of leaving the slot occupied forever.
                        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                    }
                })?;
            queue.running = true;
        }
        queue.next = Some(Box::new(move || {
            if !worker_flag.load(Ordering::Acquire) {
                run(&worker_flag, sender);
            }
        }));
        self.current = Some(Current {
            cancel: flag.clone(),
            stream,
        });
        Ok((flag, receiver))
    }

    pub(super) fn current(&self) -> Option<&Arc<AtomicBool>> {
        self.current.as_ref().map(|request| &request.cancel)
    }

    pub(super) fn is_current(&self, flag: &Arc<AtomicBool>) -> bool {
        self.current()
            .is_some_and(|active| Arc::ptr_eq(active, flag))
            && !flag.load(Ordering::Acquire)
    }

    pub(super) fn finish(&mut self) {
        self.current = None;
    }

    pub(super) fn stop(&mut self) -> bool {
        let Some(request) = self.current.take() else {
            return false;
        };
        request.cancel.store(true, Ordering::Release);
        // Wake a producer blocked on a full channel even if GPUI no longer
        // polls the stream or has not dropped its receiver yet.
        if let Some(stream) = request.stream.upgrade() {
            stream.close();
        }
        self.queue.lock().unwrap().next = None;
        true
    }
}

impl Drop for Requests {
    fn drop(&mut self) {
        self.stop();
    }
}

// The UI must accept a complete, current result before the worker may send
// the transcript. Dropping an unprocessed result declines the write.
pub(super) struct Commit {
    approve: mpsc::Sender<()>,
    receipt: async_channel::Receiver<Ack>,
}

impl Commit {
    pub(super) fn accept(self) -> async_channel::Receiver<Ack> {
        let _ = self.approve.send(());
        self.receipt
    }
}

pub(super) fn publish(
    sender: async_channel::Sender<Update>,
    cancel: &AtomicBool,
    result: Result<String, String>,
    write: impl FnOnce() -> Ack,
) {
    if cancel.load(Ordering::Acquire) {
        return;
    }
    let (approve, approved) = mpsc::channel();
    let (reply, receipt) = async_channel::bounded(1);
    let result = result.map(|text| (text, Commit { approve, receipt }));
    if sender.send_blocking(Update::Finished(result)).is_err() {
        return;
    }
    // The receiver might be dropped while Finished is still in the queue.
    // Release our sender too so the queued approval cannot keep itself alive.
    drop(sender);
    while !cancel.load(Ordering::Acquire) {
        match approved.recv_timeout(Duration::from_millis(40)) {
            Ok(()) if !cancel.load(Ordering::Acquire) => {
                let _ = reply.try_send(write());
                return;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            _ => return,
        }
    }
}
