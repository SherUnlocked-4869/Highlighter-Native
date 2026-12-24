//! Isolated queue latency only. Use real Windows timer delivery and the same
//! worker and receipt path as export. Do not create a canvas or touch a file.
use super::*;
use std::{
    sync::OnceLock,
    time::{Duration, Instant},
};

struct Queue(HWND);

impl Queue {
    fn new() -> Self {
        unsafe {
            let hwnd = CreateWindowExW(
                0,
                w!("STATIC"),
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                null_mut(),
                std::ptr::null(),
            );
            assert!(!hwnd.is_null());
            let queue = Self(hwnd);
            assert_ne!(SetTimer(hwnd, TIMER, 100, None), 0);
            assert_ne!(SetTimer(hwnd, TIMER + 1, 5000, None), 0);
            queue
        }
    }

    fn next(&self) -> Option<usize> {
        loop {
            let mut msg = MSG::default();
            assert!(unsafe { GetMessageW(&mut msg, self.0, 0, 0) } > 0);
            match msg.message {
                WM_TIMER if msg.wParam == TIMER => return None,
                WM_TIMER if msg.wParam == TIMER + 1 => panic!("receipt timed out"),
                READY => return Some(msg.wParam),
                _ => {}
            }
        }
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}

fn sample(delay_ms: u64, notify: bool) -> (u128, u128, bool) {
    let completed = Arc::new(OnceLock::new());
    let finish = completed.clone();
    let run = move || {
        thread::sleep(Duration::from_millis(delay_ms));
        finish.set(Instant::now()).unwrap();
        Ok(Completed::File)
    };
    let queue = Queue::new();
    let start = Instant::now();
    let (seen, result, posted) = if notify {
        tests::install(
            Worker::spawn(queue.0, "receipt-ready", run).unwrap(),
            queue.0,
        );
        loop {
            let token = queue.next();
            if let Some((job, result)) = take(queue.0, token) {
                let seen = Instant::now();
                assert!(take(queue.0, None).is_none());
                job.worker.handle.join().unwrap();
                break (seen, result, token.is_some());
            }
        }
    } else {
        // Baseline: the timer polls is_finished and then joins to get the result.
        let job = thread::Builder::new()
            .name("receipt-poll".into())
            .spawn(run)
            .unwrap();
        loop {
            assert!(queue.next().is_none());
            if job.is_finished() {
                let result = job.join().unwrap();
                break (Instant::now(), result, false);
            }
        }
    };
    assert!(matches!(result, Ok(Completed::File)));
    let finished = *completed.get().unwrap();
    (
        finished.duration_since(start).as_micros(),
        seen.duration_since(finished).as_micros(),
        posted,
    )
}

#[test]
#[ignore = "explicit Release benchmark on private Windows message-only queues"]
fn paired_receipts() {
    for i in 0..35 {
        // Sweep eight phases of a 100 ms timer, including late completions.
        let delay = [7, 19, 32, 45, 61, 75, 87, 98][(i + 5) % 8];
        for notify in [i % 2 == 0, i % 2 != 0] {
            let (work, receive, posted) = sample(delay, notify);
            if i >= 3 {
                let round = i - 2;
                eprintln!("receipt,{round},{delay},{notify},{work},{receive},{posted}");
            }
        }
    }
}
