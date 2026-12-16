//! Result windows have their own jobs. A pinned or streaming conversation
//! survives a new selection, independently of the clipboard panel.
use super::*;

const TIMER: usize = 52;
const MAX_WINDOWS: usize = 3;
const PROPERTY: *const u16 = w!("Highlighter.SelectionAnswer");

struct Opening {
    child: UiChild,
    until: Instant,
    result: Receiver<Ack>,
    reply: SyncSender<Ack>,
}

#[derive(Default)]
pub(in crate::tools) struct Answers {
    opening: Option<Opening>,
    windows: Vec<UiChild>,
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
        self.cancel(host);
        self.windows.retain(|child| !child.exited());
        if self.windows.len() >= MAX_WINDOWS {
            let Some(index) = self.windows.iter().position(reclaimable) else {
                return Err(Ack::Busy);
            };
            self.windows.remove(index);
        }
        let until = item.until.min(Instant::now() + LIMIT);
        let mut child = child_path("highlighter-native.exe")
            .and_then(|exe| UiChild::spawn(&exe, &["--selection-answer"], true))
            .map_err(|_| Ack::Rejected)?;
        let handles = Handles::take(&mut child).map_err(|_| Ack::Rejected)?;
        let pid = child.id();
        let reply = item.reply.clone();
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
                let response = handles.connect(Kind::Answer).and_then(|mut pipe| {
                    // The toolbar may have been dismissed, or focus may have
                    // changed, while the GPUI process was starting.
                    item.deliver(Target::current(), Instant::now(), |text| {
                        if Instant::now() >= until {
                            return Ok(Ack::Rejected);
                        }
                        unsafe { AllowSetForegroundWindow(pid) };
                        pipe.answer(tool, text, bounds)
                    })
                });
                let _ = send.try_send(response.unwrap_or(Ack::Rejected));
                unsafe { PostMessageW(owner as HWND, RECEIPT, 0, 0) };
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
            self.windows
                .retain(|child| !child.exited() && !reclaimable(child));
            self.windows.push(start.child);
        }
        let _ = start.reply.try_send(ack);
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
    recent().is_some()
}

pub(crate) fn restore_answer() {
    let Some(hwnd) = recent() else {
        surface_notice("最近的对话已关闭");
        return;
    };
    unsafe {
        let mode = if IsIconic(hwnd) != 0 {
            SW_RESTORE
        } else {
            SW_SHOW
        };
        ShowWindowAsync(hwnd, mode);
        SetForegroundWindow(hwnd);
    }
}
