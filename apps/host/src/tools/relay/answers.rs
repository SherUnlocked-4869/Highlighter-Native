//! Result windows have their own jobs. A pinned or streaming conversation
//! survives a new selection, independently of the clipboard panel.
use super::*;
use crate::ai::transcript;

const TIMER: usize = 52;
const MAX_WINDOWS: usize = 3;
const PROPERTY: *const u16 = w!("Highlighter.SelectionAnswer");

enum Start {
    New(Selection, Tool, [i32; 4]),
    Clipboard(u32, [i32; 4]),
    Restore,
}

struct Opening {
    child: UiChild,
    until: Instant,
    result: Receiver<Ack>,
    reply: Option<SyncSender<Ack>>,
    restoring: bool,
}

#[derive(Default)]
pub(in crate::tools) struct Answers {
    opening: Option<Opening>,
    windows: Vec<UiChild>,
    pub(in crate::tools) restore_failed: bool,
    pub(in crate::tools) explain_failed: bool,
}

// Accept only the marked top-level result of one of our live jobs. A GPUI
// process can also own helper windows, including invisible ones.
fn window(child: &UiChild) -> Option<HWND> {
    if child.exited() {
        return None;
    }
    let mut hwnd = null_mut();
    unsafe {
        loop {
            hwnd = FindWindowExW(null_mut(), hwnd, null_mut(), null_mut());
            if hwnd.is_null() {
                return None;
            }
            let mut pid = 0;
            if GetWindowThreadProcessId(hwnd, &mut pid) != 0
                && pid == child.id()
                && !GetPropW(hwnd, PROPERTY).is_null()
            {
                return Some(hwnd);
            }
        }
    }
}

fn reclaimable(child: &UiChild) -> bool {
    window(child).is_some_and(|hwnd| unsafe {
        // 1 = idle, 2 = pinned or streaming. Never evict a visible result.
        GetPropW(hwnd, PROPERTY) as usize == 1 && IsWindowVisible(hwnd) == 0
    })
}

impl Answers {
    pub(in crate::tools) fn owns(&self, pid: u32) -> bool {
        self.windows.iter().any(|c| c.id() == pid && !c.exited())
    }

    pub(super) fn open(
        &mut self,
        host: HWND,
        item: Selection,
        tool: Tool,
        bounds: [i32; 4],
    ) -> Result<(), Ack> {
        self.begin(host, Start::New(item, tool, bounds))
    }

    fn begin(&mut self, host: HWND, start: Start) -> Result<(), Ack> {
        self.cancel(host);
        self.windows.retain(|child| !child.exited());
        if self.windows.len() >= MAX_WINDOWS {
            let Some(index) = self.windows.iter().position(reclaimable) else {
                return Err(Ack::Busy);
            };
            self.windows.remove(index);
        }
        let limit = Instant::now() + LIMIT;
        let restoring = matches!(&start, Start::Restore);
        let (arg, until, reply) = match &start {
            Start::New(item, ..) => (
                "--selection-answer",
                item.until.min(limit),
                Some(item.reply.clone()),
            ),
            Start::Clipboard(..) => ("--selection-answer", limit, None),
            Start::Restore => ("--restore-answer", limit, None),
        };
        let mut child = child_path("highlighter-native.exe")
            .and_then(|exe| UiChild::spawn(&exe, &[arg], true))
            .map_err(|_| Ack::Rejected)?;
        let handles = Handles::take(&mut child).map_err(|_| Ack::Rejected)?;
        let pid = child.id();
        let (send, result) = sync_channel(1);
        let owner = host as usize;
        // This fallback runs only during startup. Dropping the job on expiry
        // closes both ends in the child and releases any blocked worker.
        if unsafe { SetTimer(host, TIMER, 500, Some(tick)) } == 0 {
            return Err(Ack::Rejected);
        }
        let worker = thread::Builder::new()
            .name("selection-answer".into())
            .spawn(move || {
                let mut previous = None;
                let mut link = handles.connect(Kind::Answer).ok();
                let response = link
                    .as_mut()
                    .and_then(|pipe| match start {
                        Start::New(item, tool, bounds) => {
                            // The toolbar may have been dismissed or focus changed
                            // while the child was starting.
                            item.deliver(Target::current(), Instant::now(), |text| {
                                if Instant::now() >= until {
                                    return Ok(Ack::Rejected);
                                }
                                unsafe { AllowSetForegroundWindow(pid) };
                                pipe.answer(tool, text, bounds)
                            })
                            .ok()
                        }
                        Start::Clipboard(sequence, bounds) => {
                            if Instant::now() >= until {
                                return None;
                            }
                            let text = compatibility::explanation(sequence)?;
                            if Instant::now() >= until {
                                return None;
                            }
                            unsafe { AllowSetForegroundWindow(pid) };
                            pipe.clipboard_explanation(sequence, &text, bounds).ok()
                        }
                        Start::Restore => {
                            let data = transcript::latest()?;
                            if Instant::now() >= until {
                                return None;
                            }
                            unsafe { AllowSetForegroundWindow(pid) };
                            let ack = pipe.send_transcript(&data).ok()?;
                            previous = Some(data);
                            Some(ack)
                        }
                    })
                    .unwrap_or(Ack::Rejected);
                let _ = send.try_send(response);
                unsafe { PostMessageW(owner as HWND, RECEIPT, 0, 0) };
                // Block only on this result's existing private pipe. No timer
                // or background scan remains active after the startup receipt.
                if response == Ack::Stored
                    && let Some(mut pipe) = link
                {
                    transcript::receive(&mut pipe, previous);
                }
            });
        if worker.is_err() {
            unsafe { KillTimer(host, TIMER) };
            return Err(Ack::Rejected);
        }
        self.opening = Some(Opening {
            child,
            until,
            result,
            reply,
            restoring,
        });
        Ok(())
    }

    pub(super) fn poll(&mut self, host: HWND) {
        let Some(start) = self.opening.as_ref() else {
            return;
        };
        let ack = match start.result.try_recv() {
            Ok(ack) => ack,
            Err(TryRecvError::Empty) if Instant::now() < start.until => return,
            Err(_) => Ack::Rejected,
        };
        self.finish(host, ack);
    }

    pub(in crate::tools) fn cancel(&mut self, host: HWND) {
        // A receipt already in the queue belongs to a live conversation.
        self.poll(host);
        self.finish(host, Ack::Rejected);
    }

    fn finish(&mut self, host: HWND, ack: Ack) {
        let Some(start) = self.opening.take() else {
            return;
        };
        unsafe { KillTimer(host, TIMER) };
        if ack == Ack::Stored {
            transcript::clear_recent();
            self.windows
                .retain(|child| !child.exited() && !reclaimable(child));
            self.windows.push(start.child);
        }
        self.restore_failed = start.restoring && ack != Ack::Stored;
        self.explain_failed = !start.restoring && start.reply.is_none() && ack != Ack::Stored;
        if let Some(reply) = start.reply {
            let _ = reply.try_send(ack);
        }
    }
}

unsafe extern "system" fn tick(host: HWND, _: u32, id: usize, _: u32) {
    if id == TIMER {
        STATE.with(|state| {
            if let Ok(mut s) = state.try_borrow_mut()
                && let Some(tools) = s.tools.as_mut()
            {
                tools.relay.answers.poll(host);
            }
        });
    }
}

fn recent() -> Option<HWND> {
    STATE.with_borrow(|s| {
        s.tools
            .as_ref()?
            .relay
            .answers
            .windows
            .iter()
            .rev()
            .find_map(window)
    })
}

pub(crate) fn has_answer() -> bool {
    recent().is_some() || transcript::available()
}

pub(crate) fn explain_clipboard(host: HWND, sequence: u32) {
    use windows_sys::Win32::System::DataExchange::{
        GetClipboardSequenceNumber, IsClipboardFormatAvailable,
    };
    if sequence == 0
        || unsafe {
            GetClipboardSequenceNumber() != sequence || IsClipboardFormatAvailable(13) == 0
        }
    {
        surface_notice("剪贴板没有可解释的文本或内容已变更");
        return;
    }
    let mut point = POINT::default();
    unsafe { GetCursorPos(&mut point) };
    let rect = [
        point.x,
        point.y,
        point.x.saturating_add(1),
        point.y.saturating_add(1),
    ];
    STATE.with_borrow_mut(|s| {
        let Some(tools) = s.tools.as_mut() else {
            return;
        };
        tools.dismiss(host);
        tools.notice = match tools
            .relay
            .answers
            .begin(host, Start::Clipboard(sequence, rect))
        {
            Ok(()) => None,
            Err(Ack::Busy) => Some("请先关闭一个划词结果窗口"),
            Err(_) => Some("无法打开解释窗口"),
        };
    });
}

pub(crate) fn restore_answer() {
    let Some(hwnd) = recent() else {
        let opened = STATE.with_borrow_mut(|s| {
            let host = s.icon.hWnd;
            s.tools
                .as_mut()
                .is_some_and(|tools| tools.relay.answers.begin(host, Start::Restore).is_ok())
        });
        if !opened {
            surface_notice("暂时无法恢复最近对话");
        }
        return;
    };
    unsafe {
        // Let the owning thread show and raise the window together. A
        // foreground request alone can race a queued show of a hidden result.
        if IsIconic(hwnd) != 0 {
            ShowWindowAsync(hwnd, SW_RESTORE);
        }
        SetWindowPos(
            hwnd,
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_SHOWWINDOW | SWP_ASYNCWINDOWPOS | SWP_NOSIZE | SWP_NOMOVE | SWP_NOOWNERZORDER,
        );
        SetForegroundWindow(hwnd);
    }
}
