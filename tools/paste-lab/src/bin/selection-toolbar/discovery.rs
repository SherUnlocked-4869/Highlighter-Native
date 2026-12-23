//! Bounded discovery for web controls, before any text is requested.
use super::{Duration, GetClassNameW, HWND};

fn class_name(hwnd: usize) -> String {
    let mut class = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd as HWND, class.as_mut_ptr(), class.len() as i32) };
    String::from_utf16_lossy(&class[..n.max(0) as usize])
}

pub(super) use platform_win::selection::chromium_renderer as renderer;

pub(super) fn chromium_window(hwnd: usize) -> bool {
    let name = class_name(hwnd);
    name.starts_with("Chrome_WidgetWin_") || name == "Chrome_RenderWidgetHostHWND"
}

pub(super) enum Probe<T> {
    Ready(T),
    Missing,
    Stop,
}

// The first UIA request can itself start Chromium's web accessibility tree.
// Keep the same client alive. Never retry GetText, a click, or a clipboard
// operation. Slow providers consume the retry budget instead of adding to it.
pub(super) fn discover<T>(
    retry: bool,
    mut probe: impl FnMut() -> Probe<T>,
    pending: impl Fn() -> bool,
    elapsed: impl Fn() -> Duration,
    wait: impl Fn(Duration),
) -> Option<T> {
    const LIMIT: Duration = Duration::from_millis(1050);
    // Web gestures arrive earlier than other selections. Keep the last
    // two probes available for ranges published near 650 ms and one second.
    for at in [0, 45, 130, 310, 635, 985] {
        if at != 0 {
            if !retry || elapsed() >= LIMIT {
                break;
            }
            let at = Duration::from_millis(at);
            let mut delay = at.saturating_sub(elapsed());
            if delay.is_zero() {
                continue;
            }
            // The host serializes readers. During the longer gaps release
            // this slot promptly for a new gesture without repeating UIA.
            while !delay.is_zero() {
                let step = delay.min(Duration::from_millis(90));
                wait(step);
                if !pending() || elapsed() >= LIMIT {
                    return None;
                }
                delay = (delay - step).min(at.saturating_sub(elapsed()));
            }
        }
        match probe() {
            Probe::Ready(result) => {
                // Even the first hit can dispatch a queued focus change.
                // Verify the web gesture again before asking for its text.
                return (!retry || (pending() && (at == 0 || elapsed() < LIMIT))).then_some(result);
            }
            Probe::Missing => {}
            Probe::Stop => break,
        }
    }
    None
}

#[test]
fn cancellation_during_last_gap_releases_the_reader_before_the_next_probe() {
    use std::cell::Cell;
    let ms = Cell::new(0);
    let mut probes = vec![];
    assert!(
        discover::<()>(
            true,
            || {
                probes.push(ms.get());
                Probe::Missing
            },
            || ms.get() < 640,
            || Duration::from_millis(ms.get()),
            |d| ms.set(ms.get() + d.as_millis() as u64),
        )
        .is_none()
    );
    assert_eq!(probes, [0, 45, 130, 310, 635]);
    assert!((640..=730).contains(&ms.get()));
}

#[test]
fn web_discovery_is_immediate_when_ready_and_only_waits_for_missing_ranges() {
    use std::cell::Cell;
    for (retry, ready_at, expected) in [
        (true, 0, Some(0)),
        (true, 100, Some(130)),
        (true, 600, Some(635)),
        (true, 980, Some(985)),
        (true, 1200, None),
        (false, 1, None),
    ] {
        let ms = Cell::new(0);
        let mut probes = Vec::new();
        let found = discover(
            retry,
            || {
                probes.push(ms.get());
                if ms.get() >= ready_at {
                    Probe::Ready(ms.get())
                } else {
                    Probe::Missing
                }
            },
            || true,
            || Duration::from_millis(ms.get()),
            |d| ms.set(ms.get() + d.as_millis() as u64),
        );
        assert_eq!(found, expected);
        assert_eq!(probes[0], 0);
        assert!(probes.len() <= 6 && ms.get() <= 985);
        if !retry || ready_at == 0 {
            assert_eq!(probes, [0]);
        }
    }
}

#[test]
fn web_discovery_rejects_superseded_denied_and_expired_probes() {
    use std::cell::Cell;
    assert_eq!(
        discover(
            true,
            || Probe::Ready(1),
            || false,
            || Duration::ZERO,
            |_| panic!("an invalidated result cannot be retried"),
        ),
        None,
    );
    for cancel_after in [0, 1] {
        let calls = Cell::new(0);
        let result = discover(
            true,
            || {
                calls.set(calls.get() + 1);
                if calls.get() == 1 {
                    Probe::Missing
                } else {
                    Probe::Ready(1)
                }
            },
            || calls.get() <= cancel_after,
            || Duration::ZERO,
            |_| {},
        );
        assert_eq!(result, None);
        assert_eq!(calls.get(), cancel_after + 1);
    }
    for abort in [true, false] {
        let expired = Cell::new(false);
        assert!(
            discover::<()>(
                true,
                || {
                    expired.set(!abort);
                    if abort { Probe::Stop } else { Probe::Missing }
                },
                || true,
                || Duration::from_millis(if expired.get() { 1080 } else { 0 }),
                |_| panic!("must not repeat a rejected or slow read"),
            )
            .is_none()
        );
    }
}
