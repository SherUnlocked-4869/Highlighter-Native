//! Guard the actual source of each newly exposed strip. A perfect match
//! establishes displacement only, not ownership of pixels outside the overlap.
use super::*;
use pin::compare::identity::{self, Display, Watch};
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};

fn blocked() -> &'static str {
    pick(
        "已暂停。请移开遮挡或调整选区后继续",
        "Paused. Uncover or adjust the region and resume.",
        "已暫停。請移開遮擋或調整選區後繼續",
    )
}

#[derive(PartialEq)]
struct Scene {
    layout: Vec<Display>,
    windows: Watch,
}

impl Scene {
    fn read(area: Area, controls: [usize; 2]) -> Option<Self> {
        let controls = controls.map(|handle| handle as HWND);
        if controls.iter().any(|&w| unsafe { IsWindow(w) == 0 }) {
            return None;
        }
        let layout = identity::layout()?;
        if !layout.iter().any(|d| identity::contains(d.screen, area)) {
            return None;
        }
        let windows = identity::watch_except(area, controls)?;
        Some(Self { layout, windows })
    }

    fn single(&self, area: Area) -> bool {
        matches!(self.windows.as_slice(), [w] if w.covers(area))
    }

    fn same_window(&self, other: &Self) -> bool {
        matches!((self.windows.as_slice(), other.windows.as_slice()), ([a], [b])
            if (a.handle, a.pid, a.thread) == (b.handle, b.pid, b.thread))
    }
}

struct Source {
    area: Area,
    controls: [usize; 2],
    scene: Scene,
    // Bounded by watch_except. A wait-only handle prevents following a
    // recycled PID. No window title, image, path or content is retained.
    processes: Vec<OwnedHandle>,
    manual: bool,
}

impl Source {
    fn observe(area: Area, controls: [usize; 2]) -> Option<Self> {
        let scene = Scene::read(area, controls)?;
        let mut processes = vec![];
        let mut manual = !scene.single(area);
        for (i, window) in scene.windows.iter().enumerate() {
            if scene.windows[..i].iter().any(|w| w.pid == window.pid) {
                continue;
            }
            let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, window.pid) };
            if handle.is_null() {
                manual = true;
            } else {
                processes.push(unsafe { OwnedHandle::from_raw_handle(handle) });
            }
        }
        Some(Self {
            area,
            controls,
            scene,
            processes,
            manual,
        })
    }

    fn live(&self) -> bool {
        self.processes
            .iter()
            .all(|p| unsafe { WaitForSingleObject(p.as_raw_handle(), 0) == WAIT_TIMEOUT })
    }

    fn valid(&self) -> bool {
        Scene::read(self.area, self.controls).as_ref() == Some(&self.scene) && self.live()
    }
}

// A fresh permit is issued on every explicit start/resume. An old in-flight
// read must not acquire validity when the controller starts sampling again.
pub(super) struct Permit {
    source: Arc<Source>,
    stopped: AtomicBool,
}

impl Permit {
    pub(super) fn area(&self) -> Area {
        self.source.area
    }

    pub(super) fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
    }

    pub(super) fn current(&self) -> bool {
        !self.stopped.load(Ordering::Acquire)
            && self.source.valid()
            && !self.stopped.load(Ordering::Acquire)
    }

    fn prepare(
        hwnd: HWND,
        overlay: HWND,
        prior: Option<&Self>,
        adjusted: bool,
    ) -> Result<Arc<Self>, &'static str> {
        let area = overlay::area(overlay)
            .filter(|a| placement::on_display(*a))
            .ok_or_else(blocked)?;
        let controls = [hwnd as usize, overlay as usize];
        let source = if let Some(last) = prior.filter(|_| !adjusted) {
            if last.source.controls != controls || last.area() != area {
                return Err(blocked());
            }
            last.source.clone()
        } else {
            let next = Source::observe(area, controls).ok_or_else(blocked)?;
            let changed = prior.is_some_and(|last| {
                !last.source.live() || !next.scene.same_window(&last.source.scene)
            });
            let text = if next.manual {
                Some(pick(
                    "选区跨越多个窗口或无法绑定单个进程。手动截图可能包含其他内容，请核对画面。继续吗？",
                    "A single source could not be verified. Manual capture may include other windows. Check the region. Continue?",
                    "選區跨越多個視窗或無法綁定單個處理程序。手動截圖可能包含其他內容，請核對畫面。繼續嗎？",
                ))
            } else if changed {
                Some(pick(
                    "选区的来源窗口已改变。请确认已对准原内容，继续拼接吗？",
                    "The source window changed. Check that the region shows the original content. Continue stitching?",
                    "選區的來源視窗已改變。請確認已對準原內容，繼續拼接嗎？",
                ))
            } else {
                None
            };
            if let Some(text) = text
                && unsafe {
                    MessageBoxW(
                        hwnd,
                        wide(text).as_ptr(),
                        wide(tr("长截图")).as_ptr(),
                        MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
                    )
                } != IDYES
            {
                return Err(pick(
                    "已取消，请调整选区",
                    "Cancelled. Adjust the region.",
                    "已取消，請調整選區",
                ));
            }
            Arc::new(next)
        };
        if !source.valid() || overlay::area(overlay) != Some(source.area) {
            return Err(blocked());
        }
        Ok(Arc::new(Self {
            source,
            stopped: AtomicBool::new(false),
        }))
    }
}

pub(super) fn start(hwnd: HWND) {
    // Do not hold ACTIVE across EnumWindows or a manual-source prompt.
    let token = Arc::new(());
    let Some((overlay, prior, adjusted)) = change(hwnd, |s| {
        s.preparing = Some(token.clone());
        s.adjusting = false;
        (s.overlay, s.source.clone(), s.adjusted)
    }) else {
        return;
    };
    let result = Permit::prepare(hwnd, overlay, prior.as_deref(), adjusted);
    let run = change(hwnd, |s| {
        if !s.preparing.as_ref().is_some_and(|t| Arc::ptr_eq(&token, t)) {
            return false;
        }
        s.preparing = None;
        match result {
            Ok(permit) => {
                s.source = Some(permit);
                s.adjusted = false;
                s.running = true;
                s.status = if s.count == 0 {
                    "正在记录起始画面"
                } else {
                    "继续捕获"
                }
                .into();
                true
            }
            Err(message) => {
                s.status = message.into();
                s.confidence = 0;
                false
            }
        }
    });
    refresh(hwnd);
    if run == Some(true) {
        capture(hwnd);
    }
}

pub(super) fn checked<T>(
    mut current: impl FnMut() -> bool,
    read: impl FnOnce() -> Result<T, &'static str>,
) -> Result<T, &'static str> {
    if !current() {
        return Err(blocked());
    }
    let result = read()?;
    if !current() {
        return Err(blocked());
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use identity::Window;

    #[test]
    fn only_the_same_scene_can_continue_without_adjusting() {
        let area = Area {
            x: -1200,
            y: 120,
            w: 240,
            h: 360,
        };
        let root = Window {
            handle: 1,
            pid: 44,
            thread: 8,
            frame: area,
            overlay: false,
        };
        let scene = |windows| Scene {
            layout: identity::sample_layout(),
            windows,
        };
        let bound = scene(vec![root]);
        assert!(bound.single(area));
        let overlay = Window {
            overlay: true,
            handle: 8,
            ..root
        };
        assert!(!scene(vec![overlay]).single(area));
        let mixed = scene(vec![overlay, root]);
        let replaced = scene(vec![overlay, Window { handle: 10, ..root }]);
        assert!(
            checked(
                || mixed == replaced,
                || -> Result<(), _> {
                    panic!("read through an unchanged overlay after the source changed")
                }
            )
            .is_err()
        );
        let popup = Window {
            handle: 2,
            frame: Area {
                y: 430,
                h: 30,
                ..area
            },
            ..root
        };
        assert!(!scene(vec![popup, root]).single(area));
        assert!(!scene(vec![popup]).single(area));
        let moved = Window {
            frame: Area { x: -1201, ..area },
            ..root
        };
        assert!(bound.same_window(&scene(vec![moved])));
        let mut new_display = scene(vec![root]);
        new_display.layout[0].screen.x -= 1;
        for candidate in [
            scene(vec![popup, root]),
            scene(vec![Window { handle: 9, ..root }]),
            scene(vec![Window { thread: 9, ..root }]),
            scene(vec![Window { pid: 45, ..root }]),
            scene(vec![moved]),
            scene(vec![]),
            new_display,
        ] {
            let result = checked::<()>(
                || candidate == bound,
                || panic!("read despite changed source"),
            );
            assert!(result.is_err());
        }
    }
}
