//! Resolve exactly one foreign top-level client. Keep client-relative
//! coordinates across moves. Never substitute a desktop crop for the HWND.
use super::*;
use windows_sys::Win32::{
    Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
    System::Threading::GetCurrentProcessId,
    UI::{
        Accessibility::*,
        Controls::{
            TASKDIALOG_BUTTON, TASKDIALOGCONFIG, TDCBF_CANCEL_BUTTON,
            TDF_ALLOW_DIALOG_CANCELLATION, TDF_POSITION_RELATIVE_TO_WINDOW,
        },
    },
};

#[derive(Clone, Copy)]
pub(in crate::surface) struct Source {
    pub(super) window: usize,
    pub(super) crop: Area,
    pid: u32,
    thread: u32,
}

fn client(hwnd: HWND) -> Option<Area> {
    let mut r = RECT::default();
    let mut p = POINT::default();
    unsafe {
        if GetClientRect(hwnd, &mut r) == 0 || ClientToScreen(hwnd, &mut p) == 0 {
            return None;
        }
    }
    Some(Area {
        x: p.x,
        y: p.y,
        w: r.right,
        h: r.bottom,
    })
}
fn cloaked(hwnd: HWND) -> bool {
    let mut value = 0u32;
    unsafe {
        DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, (&raw mut value).cast(), 4);
    }
    value != 0
}
impl Source {
    pub(super) fn title(self) -> String {
        let mut text = [0u16; 96];
        let len = unsafe { GetWindowTextW(self.window as HWND, text.as_mut_ptr(), 96) };
        if len == 0 {
            tr("窗口").into()
        } else {
            String::from_utf16_lossy(&text[..len as usize]).replace(['\r', '\n'], " ")
        }
    }
    pub(super) fn status(self) -> Result<Area, State> {
        let hwnd = self.window as HWND;
        unsafe {
            let mut pid = 0;
            if GetWindowThreadProcessId(hwnd, &mut pid) != self.thread
                || pid != self.pid
                || IsWindow(hwnd) == 0
            {
                return Err(State::Closed);
            }
            let mut policy = 0;
            if GetWindowDisplayAffinity(hwnd, &mut policy) != 0 && policy != WDA_NONE {
                return Err(State::Protected);
            }
            if IsIconic(hwnd) != 0 || IsWindowVisible(hwnd) == 0 || cloaked(hwnd) {
                return Err(State::Hidden);
            }
        }
        let a = client(hwnd).ok_or(State::Hidden)?;
        if self.crop.x + self.crop.w > a.w || self.crop.y + self.crop.h > a.h {
            return Err(State::Crop);
        }
        Ok(a)
    }
    pub(super) fn region(self, w: i32, h: i32) -> Result<Area, State> {
        let a = self.status()?;
        let hwnd = self.window as HWND;
        let mut outer = RECT::default();
        let mut frame = RECT::default();
        unsafe {
            GetWindowRect(hwnd, &mut outer);
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                (&raw mut frame).cast(),
                size_of::<RECT>() as u32,
            );
        }
        // WGC may include the non-client frame but not the invisible DWM
        // resize borders. Require a known exact physical extent.
        let (x, y) = if let Some(r) = [frame, outer]
            .into_iter()
            .find(|r| r.right - r.left == w && r.bottom - r.top == h)
        {
            (a.x - r.left + self.crop.x, a.y - r.top + self.crop.y)
        } else if a.w == w && a.h == h {
            (self.crop.x, self.crop.y)
        } else {
            return Err(State::Retry);
        };
        let rect = Area { x, y, ..self.crop };
        if x < 0 || y < 0 || x + rect.w > w || y + rect.h > h {
            return Err(State::Crop);
        }
        Ok(rect)
    }
}

struct Search {
    center: POINT,
    found: Option<Source>,
}
unsafe extern "system" fn visit(hwnd: HWND, context: isize) -> i32 {
    unsafe {
        let search = &mut *(context as *mut Search);
        let mut r = RECT::default();
        let mut pid = 0;
        let thread = GetWindowThreadProcessId(hwnd, &mut pid);
        if thread == 0
            || pid == GetCurrentProcessId()
            || IsWindowVisible(hwnd) == 0
            || IsIconic(hwnd) != 0
            || GetWindowRect(hwnd, &mut r) == 0
            || PtInRect(&r, search.center) == 0
            || cloaked(hwnd)
            || hwnd == GetShellWindow()
            || hwnd == GetDesktopWindow()
        {
            return 1;
        }
        search.found = Some(Source {
            window: hwnd as usize,
            pid,
            thread,
            crop: Area::default(),
        });
        0
    }
}

fn confirm(hwnd: HWND, src: Source) -> bool {
    let message = wide(&platform_win::tr_format!(
        "选区跨出「{}」的客户区。跟随其 {} × {} 像素的交集？",
        "The selection extends beyond “{}”. Follow the {} × {} px overlap?",
        "選取範圍超出「{}」的用戶端區域。跟隨其 {} × {} 像素的交集？",
        src.title(),
        src.crop.w,
        src.crop.h
    ));
    let title = wide(tr("实时贴图"));
    unsafe {
        // TaskDialogIndirect is available only with version 6 common controls.
        // Resolve it lazily so the ordinary host has no new loader requirement.
        if let Some(function) = GetProcAddress(
            GetModuleHandleW(w!("comctl32.dll")),
            c"TaskDialogIndirect".as_ptr().cast(),
        ) {
            let show: unsafe extern "system" fn(
                *const TASKDIALOGCONFIG,
                *mut i32,
                *mut i32,
                *mut i32,
            ) -> i32 = std::mem::transmute(function);
            let follow = wide(tr("跟随窗口"));
            let button = TASKDIALOG_BUTTON {
                nButtonID: 100,
                pszButtonText: follow.as_ptr(),
            };
            let config = TASKDIALOGCONFIG {
                cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
                hwndParent: hwnd,
                dwFlags: TDF_POSITION_RELATIVE_TO_WINDOW | TDF_ALLOW_DIALOG_CANCELLATION,
                dwCommonButtons: TDCBF_CANCEL_BUTTON,
                pszWindowTitle: title.as_ptr(),
                pszContent: message.as_ptr(),
                cButtons: 1,
                pButtons: &button,
                nDefaultButton: 100,
                ..Default::default()
            };
            let mut choice = 0;
            if show(&config, &mut choice, null_mut(), null_mut()) >= 0 {
                return choice == 100;
            }
        }
        MessageBoxW(
            hwnd,
            message.as_ptr(),
            title.as_ptr(),
            MB_OKCANCEL | MB_ICONQUESTION,
        ) == IDOK
    }
}

pub(in crate::surface) fn prepare(hwnd: HWND) -> Option<Source> {
    if CANVASES.with_borrow(|all| all.get(&hwnd).is_some_and(|c| c.editor.whiteboard)) {
        notice(hwnd, "全屏画布不支持实时贴图，请使用区域截图");
        return None;
    }
    let selected = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        (!c.editor.marked() && c.editor.reedit.is_none() && !c.pinned)
            .then_some((c.bmp, c.screen, c.selection))
    });
    let Some((token, screen, a)) = selected else {
        notice(hwnd, "请重新框选未加标注的窗口区域");
        return None;
    };
    if !room(hwnd) {
        notice(hwnd, "最多同时跟随两个窗口");
        return None;
    }
    let (x, y) = (screen.x + a.x, screen.y + a.y);
    let mut search = Search {
        center: POINT {
            x: x + a.w / 2,
            y: y + a.h / 2,
        },
        found: None,
    };
    unsafe {
        EnumWindows(Some(visit), (&raw mut search) as isize);
    }
    let Some(mut source) = search.found else {
        notice(hwnd, "来源不可用，请重新框选");
        return None;
    };
    let Ok(client) = source.status() else {
        notice(hwnd, "来源不可用，请重新框选");
        return None;
    };
    let left = x.max(client.x);
    let top = y.max(client.y);
    let w = (x + a.w).min(client.x + client.w) - left;
    let h = (y + a.h).min(client.y + client.h) - top;
    if w < 8 || h < 8 || i64::from(w) * i64::from(h) > 4_194_304 {
        notice(hwnd, "请重新框选窗口客户区，选区上限为 419 万像素");
        return None;
    }
    source.crop = Area {
        x: left - client.x,
        y: top - client.y,
        w,
        h,
    };
    let preview = Area {
        x: left - screen.x,
        y: top - screen.y,
        w,
        h,
    };
    if preview != a {
        update(hwnd, |c| c.selection = preview);
        unsafe {
            InvalidateRect(hwnd, null_mut(), 0);
            UpdateWindow(hwnd);
        }
        let accepted = confirm(hwnd, source);
        let current = CANVASES.with_borrow(|all| {
            all.get(&hwnd)
                .is_some_and(|c| c.bmp == token && c.selection == preview)
        });
        if !current {
            return None;
        }
        if !accepted || source.status().is_err() || !session::foreground(hwnd) {
            update(hwnd, |c| c.selection = a);
            unsafe {
                InvalidateRect(hwnd, null_mut(), 0);
            }
            return None;
        }
    }
    Some(source)
}

pub(super) struct Watch(Vec<HWINEVENTHOOK>);
impl Watch {
    pub(super) fn new(source: Source) -> Self {
        let mut hooks = Vec::new();
        for (first, last) in [
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
            (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
        ] {
            let handle = unsafe {
                SetWinEventHook(
                    first,
                    last,
                    null_mut(),
                    Some(changed),
                    source.pid,
                    source.thread,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                )
            };
            if !handle.is_null() {
                hooks.push(handle);
            }
        }
        Self(hooks)
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        for hook in self.0.drain(..) {
            unsafe {
                UnhookWinEvent(hook);
            }
        }
    }
}
unsafe extern "system" fn changed(
    hook: HWINEVENTHOOK,
    event: u32,
    source: HWND,
    object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    if object != OBJID_WINDOW {
        return;
    }
    SESSIONS.with(|sessions| {
        let Ok(entries) = sessions.try_borrow() else {
            return;
        };
        for (&hwnd, live) in entries.iter() {
            if live.source.window == source as usize && live.watch.0.contains(&hook) {
                unsafe {
                    PostMessageW(hwnd, SOURCE, live.id as usize, event as isize);
                }
            }
        }
    });
}
