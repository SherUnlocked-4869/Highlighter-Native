use super::*;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(2);

fn idle(requests: &Requests) {
    let start = Instant::now();
    while requests.queue.lock().unwrap().running {
        assert!(start.elapsed() < WAIT);
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn stopped_worker_allows_only_the_latest_retry() {
    let mut requests = Requests::default();
    let (report, received) = mpsc::channel();
    let (release, held) = mpsc::channel();
    let started = report.clone();
    let (old, _) = requests
        .start(move |_, _| {
            started.send(0).unwrap();
            held.recv_timeout(WAIT).unwrap();
        })
        .unwrap();
    assert_eq!(received.recv_timeout(WAIT).unwrap(), 0);
    for i in 1..=20 {
        let start = Instant::now();
        assert!(requests.stop());
        assert!(start.elapsed() < Duration::from_millis(100));
        let tx = report.clone();
        let (latest, _) = requests.start(move |_, _| tx.send(i).unwrap()).unwrap();
        assert!(!requests.is_current(&old));
        assert!(requests.is_current(&latest));
        assert!(received.try_recv().is_err());
    }
    release.send(()).unwrap();
    assert_eq!(received.recv_timeout(WAIT).unwrap(), 20);
    idle(&requests);
    assert!(received.try_recv().is_err());
}

#[test]
fn dropping_window_cancels_worker_and_discards_retry() {
    let mut requests = Requests::default();
    let (report, received) = mpsc::channel();
    let (release, held) = mpsc::channel();
    let started = report.clone();
    let (first, _) = requests
        .start(move |_, _| {
            started.send(0).unwrap();
            held.recv_timeout(WAIT).unwrap();
        })
        .unwrap();
    assert_eq!(received.recv_timeout(WAIT).unwrap(), 0);
    let (next, _) = requests.start(move |_, _| report.send(1).unwrap()).unwrap();
    drop(requests);
    assert!(first.load(Ordering::Acquire));
    assert!(next.load(Ordering::Acquire));
    release.send(()).unwrap();
    assert_eq!(
        received.recv_timeout(WAIT),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
}

#[test]
fn stopped_or_unseen_success_never_reaches_history() {
    for cancelled in [false, true] {
        let mut requests = Requests::default();
        let (written, writes) = mpsc::channel();
        let (_, rx) = requests
            .start(move |cancel, tx| {
                publish(tx, cancel, Ok("synthetic".into()), || {
                    written.send(()).unwrap();
                    Ack::Stored
                });
            })
            .unwrap();
        let Update::Finished(Ok((_, commit))) = rx.recv_blocking().unwrap() else {
            panic!("missing synthetic result");
        };
        if cancelled {
            requests.stop();
            idle(&requests);
            // Even a late, stale approval after stop must be ignored.
            drop(commit.accept());
        } else {
            drop(commit);
        }
        idle(&requests);
        assert_eq!(writes.try_recv(), Err(mpsc::TryRecvError::Disconnected));
    }
}

#[test]
fn failure_and_backpressure_release_worker_without_writing_history() {
    let mut requests = Requests::default();
    let (written, writes) = mpsc::channel();
    let failure = written.clone();
    let (_, rx) = requests
        .start(move |cancel, tx| {
            publish(tx, cancel, Err("synthetic failure".into()), || {
                failure.send(()).unwrap();
                Ack::Stored
            });
        })
        .unwrap();
    assert!(matches!(rx.recv_blocking(), Ok(Update::Finished(Err(_)))));
    idle(&requests);
    let (ready, started) = mpsc::channel();
    let (_, rx) = requests
        .start(move |cancel, tx| {
            for _ in 0..32 {
                tx.try_send(Update::Delta("first".into())).unwrap();
            }
            ready.send(()).unwrap();
            publish(tx, cancel, Ok("blocked".into()), || {
                written.send(()).unwrap();
                Ack::Stored
            });
        })
        .unwrap();
    started.recv_timeout(WAIT).unwrap();
    // Keep the receiver alive and deliberately do not drain any updates.
    thread::sleep(Duration::from_millis(20));
    assert!(rx.is_full());
    requests.stop();
    idle(&requests);
    assert!(rx.is_closed());
    assert_eq!(writes.try_recv(), Err(mpsc::TryRecvError::Disconnected));
}

#[test]
fn only_accepted_result_is_saved_once_and_receipted() {
    let mut requests = Requests::default();
    let (written, writes) = mpsc::channel();
    let (_, rx) = requests
        .start(move |cancel, tx| {
            publish(tx, cancel, Ok("finished".into()), || {
                written.send(()).unwrap();
                Ack::Busy
            });
        })
        .unwrap();
    let Update::Finished(Ok((text, commit))) = rx.recv_blocking().unwrap() else {
        panic!("missing synthetic result");
    };
    assert_eq!(text, "finished");
    assert!(writes.try_recv().is_err());
    let receipt = commit.accept();
    requests.finish();
    idle(&requests);
    assert!(matches!(receipt.try_recv(), Ok(Ack::Busy)));
    assert_eq!(writes.try_iter().count(), 1);
}

#[test]
fn stopped_text_stays_copyable_but_only_completed_turns_enter_context() {
    use crate::answer::{Document, Pending, Status, Turn};
    let source = Document::plain("synthetic".into());
    let mut turn = Turn::new(Some("retry".into()));
    turn.raw = "**partial**".into();
    turn.answer.update_markdown(&turn.raw, true);
    let displayed = turn.answer.text.clone();
    turn.stop("已停止生成");
    assert!(matches!(turn.status, Status::Stopped(_)));
    assert_eq!(turn.answer.text, displayed);
    assert_eq!(turn.raw, "**partial**");
    assert!(turn.context(&source).is_none());
    turn.status = Status::Failed("disconnected".into());
    assert!(turn.context(&source).is_none());
    let complete = Turn::completed(None, "ok".into());
    assert_eq!(
        complete.context(&source),
        Some(("synthetic".into(), "ok".into()))
    );
    let mut pending = Pending {
        question: "retry".into(),
        retry: true,
    };
    assert!(!pending.consumes_draft("retry"));
    pending.retry = false;
    assert!(!pending.consumes_draft("another question"));
    assert!(pending.consumes_draft(" retry "));
}
