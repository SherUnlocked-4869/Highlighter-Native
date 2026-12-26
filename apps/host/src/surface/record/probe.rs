//! No HWND access off the window thread. One region probe may be alive,
//! including a cancelled worker still winding down its encoder child.
use super::*;
use crate::settings::recording::RecordingSettings;
use std::sync::{Arc, atomic::AtomicBool};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;

const POLL: usize = 0x5247;
const CHECKING: &str = "正在检查录制环境，按 Esc 取消";
const CANCELLED: &str = "已取消区域录制准备，选区保留";
const FAILED: &str = "无法检查录制环境，请重试";
static BUSY: AtomicBool = AtomicBool::new(false);

struct Permit(&'static AtomicBool);
impl Permit {
    fn acquire(gate: &'static AtomicBool) -> Option<Self> {
        gate.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Self(gate))
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Selection {
    bitmap: usize,
    screen: Area,
    selection: Area,
    content: u64,
    marked: bool,
    dpi: u32,
}

impl Selection {
    fn read(window: HWND) -> Option<Self> {
        if !session::foreground(window) || unsafe { IsWindowVisible(window) } == 0 {
            return None;
        }
        let dpi = unsafe { GetDpiForWindow(window) };
        CANVASES.with(|all| {
            let items = all.try_borrow().ok()?;
            let c = items.get(&window)?;
            if c.pinned
                || c.editor.whiteboard
                || c.editor.reedit.is_some()
                || !c.editing
                || !c.pass.interactive()
                || c.editor.busy()
                || c.editor.composing
                || dpi == 0
            {
                return None;
            }
            Some(Self {
                bitmap: c.bmp as usize,
                screen: c.screen,
                selection: c.selection,
                content: c.editor.content_key(),
                marked: c.editor.marked(),
                dpi,
            })
        })
    }
}

struct Probe {
    window: HWND,
    token: usize,
    target: RegionTarget,
    snapshot: Selection,
    settings: RecordingSettings,
    cancel: Arc<AtomicBool>,
    handle: thread::JoinHandle<Result<recording::RegionStart, &'static str>>,
}

thread_local! {
    static CURRENT: RefCell<Option<Probe>> = const { RefCell::new(None) };
}

pub(in crate::surface) fn start(hwnd: HWND) {
    if recording::status().active() || ACTIVE.with_borrow(|slot| slot.is_some()) {
        feedback(hwnd, "已有录制正在进行");
        return;
    }
    if CURRENT.with_borrow(|p| p.is_some()) {
        return;
    }
    let Some(permit) = Permit::acquire(&BUSY) else {
        feedback(hwnd, "正在结束上次录制检查，请稍后重试");
        return;
    };
    let Some(snapshot) = Selection::read(hwnd) else {
        return;
    };
    let target = match region_target(snapshot.screen, snapshot.selection) {
        Ok(target) => target,
        Err(reason) => {
            feedback(hwnd, reason);
            return;
        }
    };
    let settings = match RecordingSettings::load_for_recording() {
        Ok(settings) => settings,
        Err(reason) => {
            feedback(hwnd, reason);
            return;
        }
    };
    if !confirm_region(hwnd, &settings, snapshot.marked) {
        return;
    }
    if Selection::read(hwnd).as_ref() != Some(&snapshot) {
        return;
    }
    if RecordingSettings::load_for_recording().as_ref() != Ok(&settings) {
        feedback(hwnd, "录制参数已变更，请重新开始区域录制");
        return;
    }
    let host = crate::STATE.with_borrow(|s| s.icon.hWnd as usize);
    if host == 0 || unsafe { SetTimer(hwnd, POLL, 60, None) } == 0 {
        feedback(hwnd, FAILED);
        return;
    }
    let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
    let cancel = Arc::new(AtomicBool::new(false));
    let stop = cancel.clone();
    let config = settings.clone();
    let area = target.clone();
    let worker = thread::Builder::new()
        .name("record-region-check".into())
        .spawn(move || {
            let _permit = permit;
            recording::prepare_region(area, host, token, config, &stop)
        });
    let Ok(handle) = worker else {
        unsafe {
            KillTimer(hwnd, POLL);
        }
        feedback(hwnd, FAILED);
        return;
    };
    CURRENT.set(Some(Probe {
        window: hwnd,
        token,
        snapshot,
        target,
        settings,
        cancel,
        handle,
    }));
    unsafe {
        KillTimer(hwnd, FEEDBACK);
        InvalidateRect(hwnd, null_mut(), 0);
    }
    update(hwnd, |c| c.editor.status = Some(CHECKING));
}

fn discard(probe: Probe) {
    probe.cancel.store(true, Ordering::Release);
    unsafe {
        KillTimer(probe.window, POLL);
    }
}

pub(crate) fn shutdown() {
    if let Some(probe) = CURRENT.take() {
        discard(probe);
    }
}

pub(in crate::surface) fn event(hwnd: HWND, msg: u32, wp: usize) -> bool {
    if !matches!(
        msg,
        WM_TIMER
            | WM_CLOSE
            | WM_DESTROY
            | WM_KILLFOCUS
            | WM_DISPLAYCHANGE
            | WM_DPICHANGED
            | WM_LBUTTONDOWN
            | WM_RBUTTONDOWN
            | WM_KEYDOWN
            | WM_SYSKEYDOWN
            | WM_HOTKEY
            | WM_MOUSEWHEEL
            | WM_MOUSEHWHEEL
    ) {
        return false;
    }
    let poll = msg == WM_TIMER;
    if poll && wp != POLL {
        return false;
    }
    let probe = CURRENT.with_borrow_mut(|slot| {
        let probe = slot.as_ref()?;
        if probe.window != hwnd || (poll && !probe.handle.is_finished()) {
            return None;
        }
        slot.take()
    });
    let Some(probe) = probe else {
        return poll;
    };
    if !poll {
        discard(probe);
        if !matches!(msg, WM_CLOSE | WM_DESTROY) {
            feedback(hwnd, CANCELLED);
        }
        return msg == WM_KEYDOWN && wp == VK_ESCAPE as usize;
    }
    unsafe {
        KillTimer(hwnd, POLL);
    }
    let result = probe.handle.join().unwrap_or(Err(FAILED));
    if probe.cancel.load(Ordering::Acquire)
        || crate::setup_exit::exiting()
        || Selection::read(hwnd).as_ref() != Some(&probe.snapshot)
        || region_target(probe.snapshot.screen, probe.snapshot.selection)
            .as_ref()
            .ok()
            != Some(&probe.target)
        || ACTIVE.with_borrow(|slot| slot.is_some())
        || recording::status().active()
    {
        feedback(hwnd, CANCELLED);
    } else if RecordingSettings::load_for_recording().as_ref() != Ok(&probe.settings) {
        feedback(hwnd, "录制参数已变更，请重新开始区域录制");
    } else {
        match result {
            Ok(prepared) => {
                update(hwnd, |c| c.editor.status = None);
                begin(hwnd, probe.token, prepared)
            }
            Err(reason) => feedback(hwnd, reason),
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unmarked_and_marked_regions_show_the_actual_folder_and_audio_choice() {
        let mut choices = std::collections::HashSet::new();
        for flags in 0..4 {
            let settings = RecordingSettings {
                save_directory: r"  M:\演示 & sample\视频  ".into(),
                audio_system: flags & 1 != 0,
                audio_microphone: flags & 2 != 0,
                ..Default::default()
            };
            let plain = recording_prompt(&settings, false);
            let marked = recording_prompt(&settings, true);
            for message in [&plain, &marked] {
                assert!(message.contains(r"M:\演示 & sample\视频"));
            }
            let warning = tr("马赛克和遮挡不会保护视频里的内容。");
            assert!(marked.contains(warning));
            assert!(!plain.contains(warning));
            assert!(choices.insert(plain));
        }
    }

    #[test]
    fn one_probe_until_cancelled_worker_actually_stops() {
        static GATE: AtomicBool = AtomicBool::new(false);
        let permit = Permit::acquire(&GATE).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let worker = thread::spawn(move || {
            let _permit = permit;
            while !stop.load(Ordering::Acquire) {
                thread::yield_now();
            }
        });
        assert!(Permit::acquire(&GATE).is_none());
        cancel.store(true, Ordering::Release);
        worker.join().unwrap();
        assert!(Permit::acquire(&GATE).is_some());
    }
    #[test]
    fn region_probe_is_bound_to_selection_display_and_bitmap() {
        let s = Selection {
            bitmap: 3,
            screen: Area::default(),
            selection: Area::default(),
            content: 7,
            marked: true,
            dpi: 96,
        };
        assert_ne!(
            Selection {
                dpi: 120,
                ..s.clone()
            },
            s
        );
        assert_ne!(
            Selection {
                bitmap: 4,
                ..s.clone()
            },
            s
        );
        assert_ne!(
            Selection {
                content: 8,
                ..s.clone()
            },
            s
        );
        assert_ne!(
            Selection {
                selection: Area {
                    x: 10,
                    ..Default::default()
                },
                ..s.clone()
            },
            s
        );
    }
}
