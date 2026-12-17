//! Exactly one connection per process, no pending image queue. The tray may
//! prewarm it. A short reuse window in GPUI covers serial document/index jobs.
use super::{Image, Line, Options, Result, allowed, protocol::*, resources::Package};
use crate::{settings, ui_process::UiChild};
use std::{
    io::{Read, Write},
    sync::{
        Condvar, Mutex, MutexGuard, TryLockError,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

const TICK: Duration = Duration::from_millis(32);
const WARM_IDLE: Duration = Duration::from_secs(300);
const BATCH_IDLE: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_secs(30);
const TIMEOUT: Duration = Duration::from_secs(120);
const FAILED: &str = "识字失败，原图已保留";
static COLD: AtomicBool = AtomicBool::new(true);
static CHANGED: Condvar = Condvar::new();
static CACHE: Mutex<Cache> = Mutex::new(Cache {
    idle: None,
    retry_at: None,
    timer: false,
});

struct Cache {
    idle: Option<(UiChild, Instant)>,
    retry_at: Option<Instant>,
    timer: bool,
}

fn lock() -> MutexGuard<'static, Cache> {
    CACHE.lock().unwrap_or_else(|e| e.into_inner())
}

fn expire() {
    let mut cache = lock();
    while let Some((_, deadline)) = &cache.idle {
        let delay = deadline.saturating_duration_since(Instant::now());
        if delay.is_zero() {
            cache.idle = None;
            break;
        }
        (cache, _) = CHANGED
            .wait_timeout(cache, delay)
            .unwrap_or_else(|e| e.into_inner());
    }
    cache.timer = false;
}

impl Cache {
    fn keep(&mut self, child: UiChild) {
        if !self.timer {
            self.timer = thread::Builder::new()
                .name("ocr-idle".into())
                .spawn(expire)
                .is_ok();
        }
        if self.timer {
            let ttl = if COLD.load(Ordering::Acquire) {
                BATCH_IDLE
            } else {
                WARM_IDLE
            };
            self.idle = Some((child, Instant::now() + ttl));
        }
    }

    fn request(&mut self, image: Option<&Image>, cancel: &AtomicBool) -> Option<Reply> {
        let cached = self
            .idle
            .take()
            .filter(|(child, until)| *until > Instant::now() && !child.exited());
        let (child, package) = match cached {
            Some((child, _)) => (child, None),
            None => {
                let package = Package::open(cancel)?;
                allowed(cancel).ok()?;
                let child = UiChild::spawn(&package.exe, &[ARG], true).ok()?;
                (child, Some(package))
            }
        };
        let (child, response) = exchange(child, package.is_some(), image, cancel)?;
        drop(package);
        self.keep(child);
        Some(response)
    }

    fn run(&mut self, image: Option<&Image>, cancel: &AtomicBool) -> Option<Reply> {
        if self.retry_at.is_some_and(|t| Instant::now() < t) {
            return None;
        }
        let result = self.request(image, cancel);
        if result.is_some() {
            self.retry_at = None;
        } else if !cancel.load(Ordering::Acquire) {
            // A failed initialization should not relaunch for every history item.
            self.retry_at = Some(Instant::now() + RETRY);
        }
        if self.idle.is_none() {
            CHANGED.notify_one();
        }
        result
    }
}

// Keep ownership of the job handle outside blocking pipe I/O. Closing that
// job interrupts both writes and reads, including a hung model initializer.
// A cancelled exchange always discards its pipes and can never feed a later job.
fn exchange(
    mut child: UiChild,
    starting: bool,
    image: Option<&Image>,
    cancel: &AtomicBool,
) -> Option<(UiChild, Reply)> {
    if !starting && image.is_none() {
        return Some((child, Reply::Text(Vec::new())));
    }
    let mut input = child.stdin.take()?;
    let mut output = child.stdout.take()?;
    let (tx, rx) = mpsc::sync_channel(1);
    thread::scope(|scope| {
        thread::Builder::new()
            .name("ocr-pipe".into())
            .spawn_scoped(scope, move || {
                if starting {
                    let mut ready = [0u8; 4];
                    output.read_exact(&mut ready).ok()?;
                    if &ready != READY {
                        return None;
                    }
                }
                let reply = if let Some(image) = image {
                    allowed(cancel).ok()?;
                    let options = Options::load();
                    input.write_all(&image.w.to_le_bytes()).ok()?;
                    input.write_all(&image.h.to_le_bytes()).ok()?;
                    input
                        .write_all(&[options.detect_angle as u8, options.percent()])
                        .ok()?;
                    input.write_all(&image.pixels).ok()?;
                    input.flush().ok()?;
                    let mut length = [0; 4];
                    output.read_exact(&mut length).ok()?;
                    let len = u32::from_le_bytes(length) as usize;
                    if !(1..=MAX_REPLY).contains(&len) {
                        return None;
                    }
                    let mut data = vec![0; len];
                    output.read_exact(&mut data).ok()?;
                    serde_json::from_slice(&data).ok()?
                } else {
                    Reply::Text(Vec::new())
                };
                tx.send((input, output, reply)).ok()
            })
            .ok()?;
        let deadline = Instant::now() + TIMEOUT;
        loop {
            match rx.recv_timeout(TICK) {
                Ok((writer, reader, reply)) => {
                    child.stdin = Some(writer);
                    child.stdout = Some(reader);
                    return Some((child, reply));
                }
                Err(RecvTimeoutError::Timeout)
                    if Instant::now() < deadline && !cancel.load(Ordering::Acquire) => {}
                _ => {
                    child.terminate();
                    return None;
                }
            }
        }
    })
}

// None means initialization or transport failed. A successful empty result
// (including filtering by confidence) must NOT be retried by Windows OCR.
pub(super) fn recognize(image: &Image, cancel: &AtomicBool) -> Option<Result<Vec<Line>>> {
    if image.w.min(image.h) < 3 || image.w.max(image.h) > MAX_SIDE {
        return None;
    }
    let deadline = Instant::now() + TIMEOUT;
    let mut cache = loop {
        if cancel.load(Ordering::Acquire) {
            return Some(Err(super::image::CANCELLED));
        }
        match CACHE.try_lock() {
            Ok(guard) => break guard,
            Err(TryLockError::Poisoned(e)) => break e.into_inner(),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => thread::sleep(TICK),
            Err(_) => return Some(Err(FAILED)),
        }
    };
    let response = cache.run(Some(image), cancel)?;
    drop(cache);
    let Reply::Text(rows) = response else {
        return Some(Err("文字过多，请缩小识字范围"));
    };
    if rows.len() > MAX_LINES {
        return Some(Err(FAILED));
    }
    let mut lines = Vec::with_capacity(rows.len());
    let mut bytes = 0;
    for row in rows {
        bytes += row.text.len() + if lines.is_empty() { 0 } else { 2 };
        if bytes > MAX_BYTES || row.text.trim().is_empty() || row.text.contains('\0') {
            return Some(Err(FAILED));
        }
        lines.push(Line {
            text: row.text,
            bounds: row.bounds.and_then(|area| image.map(area)),
        });
    }
    Some(Ok(lines))
}

// Called only by the production host at startup and on settings changes.
// Never wait for another user's OCR action on the message thread.
pub(crate) fn refresh() {
    let cold = !settings::enabled(settings::OCR) || !Options::load().hot_start;
    if COLD.swap(cold, Ordering::AcqRel) == cold {
        return;
    }
    let _ = thread::Builder::new().name("ocr-startup".into()).spawn(|| {
        let mut cache = lock();
        cache.retry_at = None;
        if COLD.load(Ordering::Acquire) {
            cache.idle = None;
            CHANGED.notify_one();
        } else {
            cache.run(None, &COLD);
        }
    });
}
