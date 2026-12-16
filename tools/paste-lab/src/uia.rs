//! A bounded cross-process test. Only the freshly spawned process can be a target.
//! No clipboard payload access, hooks, activation or system input injection.
use super::*;
use std::{
    os::windows::process::CommandExt,
    process::{Child, Command},
    sync::atomic::AtomicBool,
    thread::sleep,
};
use windows::Win32::{
    Foundation::HWND as WindowHandle, Graphics::Dwm::DwmFlush, System::Com::*, UI::Accessibility::*,
};

type Check<T> = Result<T, Box<dyn std::error::Error>>;
pub const CONTROL: u32 = WM_APP + 41;
static TARGET: AtomicBool = AtomicBool::new(false);
pub fn target_mode() -> bool {
    let enabled = std::env::args_os()
        .nth(1)
        .is_some_and(|v| v == "--uia-target");
    TARGET.store(enabled, Ordering::Relaxed);
    enabled
}
pub fn is_target() -> bool {
    TARGET.load(Ordering::Relaxed)
}
const PREPARE: usize = 1;
const OFFER: usize = 2;
const ACCEPT: usize = 3;
const MOVE: usize = 4;
const PASSWORD: usize = 5;
const READBACK: usize = 6;
const CLOSE_EDIT: usize = 7;
const CLEAR: usize = 8;
pub fn control(parent: HWND, op: usize, id: isize) -> isize {
    if !matches!(id, 1 | 2) {
        return 0;
    }
    unsafe {
        let edit = GetDlgItem(parent, id as i32);
        let bar = GetWindowLongPtrW(parent, GWLP_USERDATA) as HWND;
        if edit.is_null() || bar.is_null() || GetWindow(bar, GW_OWNER) != parent {
            return 0;
        }
        match op {
            PREPARE | PASSWORD => {
                selection::dismiss(parent);
                ACTIVE.store(id as _, Ordering::Relaxed);
                SendMessageW(
                    edit,
                    EM_SETPASSWORDCHAR,
                    if op == PASSWORD { 42 } else { 0 },
                    0,
                );
                SetWindowTextW(edit, w!("左中😀文右"));
                SendMessageW(edit, EM_SETSEL, 1, 5);
                1
            }
            OFFER => {
                selection::dismiss(parent);
                if ACTIVE.load(Ordering::Relaxed) != id as usize
                    || SendMessageW(edit, EM_GETPASSWORDCHAR, 0, 0) != 0
                    || SendMessageW(edit, EM_GETSEL, 0, 0) != (5 << 16) | 1
                {
                    return 0;
                }
                selection::offer(parent, bar) as isize
            }
            ACCEPT => {
                let ok = ACTIVE.load(Ordering::Relaxed) == id as usize
                    && selection::accept(parent, false);
                selection::dismiss(parent);
                ok as isize
            }
            MOVE => {
                SendMessageW(edit, EM_SETSEL, 0, 1);
                1
            }
            CLEAR => {
                SendMessageW(edit, EM_SETSEL, 0, 0);
                1
            }
            READBACK => {
                let mut text = [0u16; 64];
                let n = GetWindowTextW(edit, text.as_mut_ptr(), 64);
                (String::from_utf16_lossy(&text[..n as usize]) == format!("左{}右", ITEMS[1]))
                    as isize
            }
            CLOSE_EDIT => DestroyWindow(edit) as isize,
            _ => 0,
        }
    }
}

struct Target {
    child: Child,
    hwnd: HWND,
}
impl Drop for Target {
    fn drop(&mut self) {
        if self.owns(self.hwnd) {
            unsafe {
                PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
            }
        }
        let start = Instant::now();
        while matches!(self.child.try_wait(), Ok(None)) && start.elapsed() < Duration::from_secs(2)
        {
            sleep(Duration::from_millis(10));
        }
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
impl Target {
    fn launch() -> Check<Self> {
        let child = Command::new(std::env::current_exe()?)
            .arg("--uia-target")
            .creation_flags(0x08000000)
            .spawn()?;
        let mut target = Self {
            child,
            hwnd: null_mut(),
        };
        let start = Instant::now();
        unsafe {
            while start.elapsed() < Duration::from_secs(4) && target.child.try_wait()?.is_none() {
                target.hwnd = FindWindowExW(null_mut(), target.hwnd, CLASS, null_mut());
                if target.owns(target.hwnd) && IsWindowVisible(target.hwnd) != 0 {
                    target.bounds(target.hwnd)?;
                    return Ok(target);
                }
                sleep(Duration::from_millis(5));
            }
        }
        Err("target timeout".into())
    }
    fn owns(&self, h: HWND) -> bool {
        let mut pid = 0;
        unsafe {
            !h.is_null() && GetWindowThreadProcessId(h, &mut pid) != 0 && pid == self.child.id()
        }
    }
    fn bounds(&self, h: HWND) -> Check<RECT> {
        let s = secondary().ok_or("secondary missing")?;
        let mut r = RECT::default();
        if !self.owns(h)
            || unsafe { GetWindowRect(h, &mut r) } == 0
            || r.left < s.left
            || r.right > s.right
            || r.top < s.top
            || r.bottom > s.bottom
        {
            return Err("invalid target or geometry".into());
        }
        Ok(r)
    }
    fn command(&self, op: usize, id: isize, expected: bool) -> Check<()> {
        let mut result = 0;
        if !self.owns(self.hwnd)
            || unsafe {
                SendMessageTimeoutW(
                    self.hwnd,
                    CONTROL,
                    op,
                    id,
                    SMTO_ABORTIFHUNG | SMTO_BLOCK,
                    500,
                    &mut result,
                )
            } == 0
        {
            return Err("probe timeout".into());
        }
        if result != expected as usize {
            return Err(format!("operation {op} refused or unexpectedly accepted").into());
        }
        Ok(())
    }
    fn selected(&self, client: &IUIAutomation2, id: isize) -> Check<Option<String>> {
        unsafe {
            if !self.owns(self.hwnd) {
                return Err("owner changed".into());
            }
            let edit = GetDlgItem(self.hwnd, id as i32);
            self.bounds(edit)?;
            let element = client.ElementFromHandle(WindowHandle(edit))?;
            if element.CurrentProcessId()? as u32 != self.child.id()
                || element.CurrentIsPassword()?.as_bool()
                || GetWindowLongW(edit, GWL_STYLE) & ES_PASSWORD != 0
            {
                return Ok(None);
            }
            let pattern: IUIAutomationTextPattern =
                element.GetCurrentPatternAs(UIA_TextPatternId)?;
            let selection = pattern.GetSelection()?;
            if selection.Length()? != 1 {
                return Ok(None);
            }
            let text = selection.GetElement(0)?.GetText(4097)?;
            if text.is_empty() || text.len() > 4096 {
                return Ok(None);
            }
            Ok(Some(String::from_utf16(&text)?))
        }
    }
    fn show(&self, id: isize) -> Check<()> {
        self.command(OFFER, id, true)?;
        unsafe {
            DwmFlush()?;
            let bar = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) as HWND;
            let _ = self.bounds(bar)?;
            if GetWindow(bar, GW_OWNER) != self.hwnd
                || IsWindowVisible(bar) == 0
                || self.owns(GetForegroundWindow())
            {
                return Err("bar changed foreground or is not visible".into());
            }
        }
        Ok(())
    }
}
struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
pub fn probe() -> Check<()> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
    }
    let _com = Apartment;
    let client: IUIAutomation2 = unsafe {
        let client: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
        client.SetConnectionTimeout(500)?;
        client.SetTransactionTimeout(500)?;
        client
    };
    println!("round,step,uia_us,bar_to_flush_us,receipt_us");
    for round in 1..=3 {
        let target = Target::launch()?;
        let result = (|| -> Check<()> {
            target.command(PASSWORD, 2, true)?;
            if target.selected(&client, 2)?.is_some() {
                return Err("password was selected".into());
            }
            target.command(OFFER, 2, false)?;
            for step in 0..if round == 3 { 34 } else { 33 } {
                let id = 1 + step % 2;
                target.command(PREPARE, id, true)?;
                let start = Instant::now();
                if target.selected(&client, id)?.as_deref() != Some("中😀文") {
                    return Err("unexpected UIA selection".into());
                }
                let selected = Instant::now();
                target.show(id)?;
                let shown = Instant::now();
                target.command(ACCEPT, id, true)?;
                target.command(READBACK, id, true)?;
                let receipt = shown.elapsed().as_micros();
                target.command(ACCEPT, id, false)?;
                target.command(PREPARE, id, true)?;
                target.command(OFFER, id, true)?;
                target.command(MOVE, id, true)?;
                target.command(ACCEPT, id, false)?;
                target.command(OFFER, id, false)?;
                target.command(PREPARE, id, true)?;
                target.command(OFFER, id, true)?;
                target.command(ACCEPT, 3 - id, false)?;
                target.command(ACCEPT, id, false)?;
                target.command(CLEAR, id, true)?;
                if target.selected(&client, id)?.is_some() {
                    return Err("non-empty collapsed selection".into());
                }
                println!(
                    "{round},{step},{},{},{receipt}",
                    (selected - start).as_micros(),
                    (shown - selected).as_micros()
                );
            }
            target.command(PREPARE, 1, true)?;
            target.command(OFFER, 1, true)?;
            target.command(CLOSE_EDIT, 1, true)?;
            target.command(ACCEPT, 1, false)?;
            Ok(())
        })();
        if let Err(e) = result {
            eprintln!("failed round={round} {e}");
            return Err(e);
        }
    }
    Ok(())
}
