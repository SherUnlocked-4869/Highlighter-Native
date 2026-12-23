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
// A Winc gesture has no queue and a much shorter useful lifetime. The
// ordinary capture and document jobs retain their original timeouts.
type Gesture<'a> = Option<&'a (dyn Fn() -> bool + Sync)>;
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

    fn request(
        &mut self,
        image: Option<&Frame<'_>>,
        cancel: &AtomicBool,
        gesture: Gesture<'_>,
    ) -> Option<Reply> {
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
                if gesture.is_some_and(|current| !current()) {
                    return None;
                }
                let child = UiChild::spawn(&package.exe, &[ARG], true).ok()?;
                (child, Some(package))
            }
        };
        let (child, response) = exchange(child, package.is_some(), image, cancel, gesture)?;
        drop(package);
        self.keep(child);
        Some(response)
    }

    fn run(
        &mut self,
        image: Option<&Frame<'_>>,
        cancel: &AtomicBool,
        gesture: Gesture<'_>,
    ) -> Option<Reply> {
        if self.retry_at.is_some_and(|t| Instant::now() < t) {
            return None;
        }
        let result = self.request(image, cancel, gesture);
        if result.is_some() {
            self.retry_at = None;
            publish(if self.idle.is_some() {
                home::OCR_WARM
            } else {
                home::OCR_IDLE
            });
        } else if !cancel.load(Ordering::Acquire) && gesture.is_none_or(|current| current()) {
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
    gesture: Gesture<'_>,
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
                    if gesture.is_some_and(|current| !current()) {
                        return None;
                    }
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
        let mut check_at = Instant::now() + TICK * 3;
        loop {
            match rx.recv_timeout(TICK) {
                Ok((writer, reader, reply)) => {
                    child.stdin = Some(writer);
                    child.stdout = Some(reader);
                    return Some((child, reply));
                }
                Err(RecvTimeoutError::Timeout)
                    if Instant::now() < deadline && !cancel.load(Ordering::Acquire) =>
                {
                    if let Some(current) = gesture
                        && Instant::now() >= check_at
                    {
                        if !current() {
                            child.terminate();
                            return None;
                        }
                        check_at = Instant::now() + TICK * 3;
                    }
                }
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
    let response = cache.run(Some(image), cancel, None)?;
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

// Polling during worker startup and the final reply can run on different
// threads. A temporary focus change must invalidate this gesture forever.
fn still_selected(cancel: &AtomicBool, current: &impl Fn() -> bool) -> bool {
    if !cancel.load(Ordering::Acquire) && !current() {
        cancel.store(true, Ordering::Release);
    }
    !cancel.load(Ordering::Acquire)
}

// A gesture never waits behind another OCR job or loads a parallel model.
// Only a busy or unavailable engine permits local Windows fallback. A
// confidence-filtered empty result or a cancelled gesture ends the request.
pub(crate) fn winc(
    mask: platform_win::session::WincMask,
    current: impl Fn() -> bool + Sync,
) -> std::io::Result<Option<String>> {
    use std::io::ErrorKind;
    let cancel = AtomicBool::new(false);
    if !still_selected(&cancel, &current) {
        return Err(ErrorKind::Interrupted.into());
    }
    let Ok(mut cache) = CACHE.try_lock() else {
        return Ok(None);
    };
    let image = super::Image::gray(mask.width, mask.height, mask.gray)
        .map_err(|_| ErrorKind::InvalidData)?;
    let options = Options::load();
    let frames = image.frames([0, options.percent()]);
    let [frame] = frames.as_slice() else {
        return Err(ErrorKind::InvalidData.into());
    };
    let deadline = Instant::now() + Duration::from_millis(1200);
    let response = cache.run(
        Some(frame),
        &cancel,
        Some(&|| Instant::now() < deadline && still_selected(&cancel, &current)),
    );
    drop(cache);
    if !still_selected(&cancel, &current) {
        return Err(ErrorKind::Interrupted.into());
    }
    match response {
        None => Ok(None),
        Some(Reply::Text(rows)) if (1..=6).contains(&rows.len()) => {
            let mut text = String::new();
            for row in rows {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(&row.text);
            }
            Ok(Some(text))
        }
        _ => Err(ErrorKind::InvalidData.into()),
    }
}

#[test]
fn winc_does_not_launch_a_second_worker_or_resume_a_cancelled_gesture() {
    use platform_win::session::WincMask;
    let mask = || WincMask {
        width: 20,
        height: 26,
        gray: vec![255; 520],
    };
    let _busy = lock();
    assert!(winc(mask(), || true).unwrap().is_none());
    assert_eq!(
        winc(mask(), || false).unwrap_err().kind(),
        std::io::ErrorKind::Interrupted
    );
    let cancel = AtomicBool::new(false);
    assert!(still_selected(&cancel, &|| true));
    assert!(!still_selected(&cancel, &|| false));
    assert!(!still_selected(&cancel, &|| panic!("cancelled")));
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
                    cache.run(None, &COLD, None);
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
