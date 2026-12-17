//! Exactly one connection per process, no pending image queue. The tray may
//! prewarm it. A short reuse window in GPUI covers serial document/index jobs.
use super::{Line, Options, Result, allowed, image::Frame, protocol::*, resources::Package};
use crate::{home, settings, ui_process::UiChild};
use std::{
    io::{Read, Write},
    sync::{
        Condvar, Mutex, MutexGuard, TryLockError,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::PostMessageW};

const TICK: Duration = Duration::from_millis(32);
const WARM_IDLE: Duration = Duration::from_secs(300);
const BATCH_IDLE: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_secs(30);
const TIMEOUT: Duration = Duration::from_secs(120);
const FAILED: &str = "识字失败，原图已保留";
static COLD: AtomicBool = AtomicBool::new(true);
// At most one prewarm thread may wait behind a running request. Another
// settings change during initialization marks the same thread for a rerun.
const STOPPED: usize = 0;
const APPLYING: usize = 1;
const QUEUED: usize = 2;
static REFRESH: AtomicUsize = AtomicUsize::new(STOPPED);
static OWNER: AtomicUsize = AtomicUsize::new(0);
static STATUS: AtomicUsize = AtomicUsize::new(home::OCR_IDLE);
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

// Only the tray reports the state of the screenshot engine. Other callers
// have separate, short-lived sessions. A notification carries no text.
fn publish(state: usize) {
    let owner = OWNER.load(Ordering::Acquire) as HWND;
    if !owner.is_null() && STATUS.swap(state, Ordering::AcqRel) != state {
        unsafe {
            PostMessageW(owner, home::OCR_STATE_CHANGED, 0, 0);
        }
    }
}

pub(crate) fn status() -> usize {
    STATUS.load(Ordering::Acquire)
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
            publish(home::OCR_IDLE);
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

    fn request(&mut self, image: Option<&Frame<'_>>, cancel: &AtomicBool) -> Option<Reply> {
        let cached = self
            .idle
            .take()
            .filter(|(child, until)| *until > Instant::now() && !child.exited());
        let (child, package) = match cached {
            Some((child, _)) => (child, None),
            None => {
                publish(home::OCR_LOADING);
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

    fn run(&mut self, image: Option<&Frame<'_>>, cancel: &AtomicBool) -> Option<Reply> {
        if self.retry_at.is_some_and(|t| Instant::now() < t) {
            return None;
        }
        let result = self.request(image, cancel);
        if result.is_some() {
            self.retry_at = None;
            publish(if self.idle.is_some() {
                home::OCR_WARM
            } else {
                home::OCR_IDLE
            });
        } else if !cancel.load(Ordering::Acquire) {
            // A failed initialization should not relaunch for every history item.
            self.retry_at = Some(Instant::now() + RETRY);
            publish(home::OCR_FALLBACK);
        } else {
            publish(home::OCR_IDLE);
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
    image: Option<&Frame<'_>>,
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
                    input.write_all(&image.w.to_le_bytes()).ok()?;
                    input.write_all(&image.h.to_le_bytes()).ok()?;
                    input.write_all(&image.options).ok()?;
                    input.write_all(&[image.channels]).ok()?;
                    input.write_all(image.pixels).ok()?;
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
pub(super) fn recognize(image: &Frame<'_>, cancel: &AtomicBool) -> Option<Result<Vec<Line>>> {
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
pub(crate) fn refresh(host: HWND) {
    let first = OWNER.swap(host as usize, Ordering::AcqRel) == 0;
    let enabled = settings::enabled(settings::OCR);
    let cold = !enabled || !Options::load().hot_start;
    if COLD.swap(cold, Ordering::AcqRel) == cold && (first || enabled) {
        return;
    }
    if REFRESH.swap(QUEUED, Ordering::AcqRel) != STOPPED {
        return;
    }
    if thread::Builder::new()
        .name("ocr-startup".into())
        .spawn(|| {
            let mut cache = lock();
            loop {
                REFRESH.swap(APPLYING, Ordering::AcqRel);
                cache.retry_at = None;
                if COLD.load(Ordering::Acquire) {
                    cache.idle = None;
                    publish(home::OCR_IDLE);
                    CHANGED.notify_one();
                } else {
                    cache.run(None, &COLD);
                }
                if REFRESH
                    .compare_exchange(APPLYING, STOPPED, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
                    break;
                }
            }
        })
        .is_err()
    {
        REFRESH.store(STOPPED, Ordering::Release);
    }
}
