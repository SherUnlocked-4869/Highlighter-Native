//! One private decision per confirmed maintenance request. The payload stays
//! on the inherited pipe. The tray and home share only an anonymous eight-byte
//! status word, so a late accept can never race a timeout or a closed window.
use super::{Change, OwnedHandle, SIGNAL, read_change, try_operation};
use std::{
    io::{self, Read, Write},
    os::windows::io::{AsRawHandle, FromRawHandle},
    ptr::{null, null_mut},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, AtomicU64, Ordering},
    },
};
use windows_sys::Win32::{
    Foundation::*,
    System::{Memory::*, SystemInformation::GetTickCount64, Threading::*},
};

const UNAVAILABLE: &str = "无法通知主进程，请稍后重试";
pub(crate) const EDITING: &str = "请先完成编辑或等待保存，再重试数据操作";
const TTL: u64 = 15_000;
// Old and new frames must never be mistaken for each other, especially reset.
const RECEIPT: usize = 1 << 30;
const ACCEPT: u64 = 1;
const REJECT: u64 = 2;
const CANCEL: u64 = 3;
static SEQUENCE: AtomicU32 = AtomicU32::new(1);
static REQUEST: Mutex<Option<Request>> = Mutex::new(None);

fn now() -> u64 {
    unsafe { GetTickCount64() }
}

struct Slot {
    handle: OwnedHandle,
    address: usize,
    ticket: u64,
    deadline: u64,
}

impl Slot {
    fn map(handle: OwnedHandle, ticket: u64, deadline: u64) -> Option<Self> {
        let address = unsafe {
            MapViewOfFile(
                handle.as_raw_handle(),
                FILE_MAP_WRITE,
                0,
                0,
                size_of::<AtomicU64>(),
            )
        }
        .Value as usize;
        (address != 0).then(|| Self {
            handle,
            address,
            ticket,
            deadline,
        })
    }

    fn word(&self) -> &AtomicU64 {
        // A base mapping is allocation-granularity aligned. Both processes
        // use only aligned atomic access until their own mapping is dropped.
        unsafe { AtomicU64::from_ptr(self.address as *mut u64) }
    }

    fn create() -> Option<Self> {
        let raw = unsafe {
            CreateFileMappingW(INVALID_HANDLE_VALUE, null(), PAGE_READWRITE, 0, 8, null())
        };
        if raw.is_null() {
            return None;
        }
        let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
        let ticket = u64::from(std::process::id()) << 32
            | u64::from(SEQUENCE.fetch_add(1, Ordering::Relaxed) << 2);
        let slot = Self::map(handle, ticket, now() + TTL)?;
        slot.word().store(ticket, Ordering::Release);
        Some(slot)
    }

    fn header(&self) -> [u64; 3] {
        [
            self.handle.as_raw_handle() as u64,
            self.ticket,
            self.deadline,
        ]
    }

    fn open(pid: u32, [remote, ticket, deadline]: [u64; 3]) -> Option<Self> {
        if pid == 0 || ticket >> 32 != u64::from(pid) || ticket & 3 != 0 || remote == 0 {
            return None;
        }
        let mut local = null_mut();
        let handle = unsafe {
            let source = OpenProcess(PROCESS_DUP_HANDLE, 0, pid);
            if source.is_null() {
                return None;
            }
            let source = OwnedHandle::from_raw_handle(source);
            if DuplicateHandle(
                source.as_raw_handle(),
                remote as HANDLE,
                GetCurrentProcess(),
                &mut local,
                FILE_MAP_READ | FILE_MAP_WRITE,
                0,
                0,
            ) == 0
            {
                return None;
            }
            OwnedHandle::from_raw_handle(local)
        };
        let slot = Self::map(handle, ticket, deadline)?;
        // Handles may be reused after a canceled request. Never change an
        // unrelated mapping, or accept a decision made by a previous request.
        (slot.word().load(Ordering::Acquire) == ticket).then_some(slot)
    }

    fn finish(&self, outcome: u64) -> bool {
        self.word()
            .compare_exchange(
                self.ticket,
                self.ticket | outcome,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
    }

    fn waiting(&self, at: u64) -> bool {
        if !(1..=TTL).contains(&self.deadline.saturating_sub(at)) {
            self.finish(CANCEL);
        }
        self.word().load(Ordering::Acquire) == self.ticket
    }

    fn result(&self, at: u64) -> Option<Result<(), &'static str>> {
        if self.waiting(at) {
            return None;
        }
        Some(match self.word().load(Ordering::Acquire) ^ self.ticket {
            ACCEPT => Ok(()),
            REJECT => Err(EDITING),
            _ => Err(UNAVAILABLE),
        })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        unsafe {
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                Value: self.address as _,
            })
        };
    }
}

/// The UI keeps the operation guard only while waiting or after acceptance.
/// Dropping the ticket disarms a pending request before releasing its guard.
pub struct Restart {
    slot: Arc<Slot>,
    _guard: OwnedHandle,
}

impl Restart {
    pub fn id(&self) -> u64 {
        self.slot.ticket
    }

    pub fn result(&self) -> Option<Result<(), &'static str>> {
        self.slot.result(now())
    }
}

impl Drop for Restart {
    fn drop(&mut self) {
        self.slot.finish(CANCEL);
    }
}

fn frame(out: &mut impl Write, slot: &Slot, bytes: &[u8], tag: usize) -> io::Result<()> {
    let signal = SIGNAL | (tag | RECEIPT | bytes.len()) as u64;
    out.write_all(&signal.to_le_bytes())?;
    for value in slot.header() {
        out.write_all(&value.to_le_bytes())?;
    }
    out.write_all(bytes)?;
    out.flush()
}

pub(super) fn send(bytes: Vec<u8>, tag: usize) -> Result<Restart, &'static str> {
    // A manually started UI with redirected stdout has no authenticated owner.
    platform_win::session::host_owner().ok_or(UNAVAILABLE)?;
    let guard = try_operation()?;
    let slot = Arc::new(Slot::create().ok_or(UNAVAILABLE)?);
    let writer = slot.clone();
    // The home UI must still be able to cancel if the pipe stops draining.
    std::thread::Builder::new()
        .name("data-request".into())
        .spawn(move || {
            let mut out = io::stdout().lock();
            if writer.waiting(now()) && frame(&mut out, &writer, &bytes, tag).is_err() {
                writer.finish(CANCEL);
            }
        })
        .map_err(|_| UNAVAILABLE)?;
    Ok(Restart {
        slot,
        _guard: guard,
    })
}

struct Request {
    slot: Slot,
    pid: u32,
    change: Change,
}

impl Request {
    fn read(pid: u32, size: usize, reader: &mut impl Read) -> io::Result<Option<Self>> {
        if size & RECEIPT == 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut header = [0; 3];
        for value in &mut header {
            let mut bytes = [0; 8];
            reader.read_exact(&mut bytes)?;
            *value = u64::from_le_bytes(bytes);
        }
        // Consume the entire private frame even if the window already canceled.
        let change = read_change(size & !RECEIPT, reader)?;
        Ok(Slot::open(pid, header).map(|slot| Self { slot, pid, change }))
    }

    fn decide(self, allowed: bool, at: u64) -> Option<Change> {
        if !self.slot.waiting(at) {
            return None;
        }
        if !allowed {
            self.slot.finish(REJECT);
            return None;
        }
        self.slot.finish(ACCEPT).then_some(self.change)
    }
}

pub(crate) fn receive(pid: u32, size: usize, reader: &mut impl Read) -> io::Result<Option<usize>> {
    let Some(request) = Request::read(pid, size, reader)? else {
        return Ok(None);
    };
    let ticket = request.slot.ticket as usize;
    let mut queue = REQUEST.lock().map_err(|_| io::ErrorKind::BrokenPipe)?;
    if queue.as_ref().is_some_and(|r| r.slot.waiting(now())) {
        if queue
            .as_ref()
            .is_some_and(|r| r.slot.ticket as usize != ticket)
        {
            request.slot.finish(CANCEL);
        }
        return Ok(None);
    }
    *queue = Some(request);
    Ok(Some(ticket))
}

pub(crate) fn pending() -> bool {
    REQUEST
        .lock()
        .is_ok_and(|q| q.as_ref().is_some_and(|r| r.slot.waiting(now())))
}

fn matching(queue: &mut Option<Request>, id: usize) -> Option<Request> {
    (queue.as_ref()?.slot.ticket as usize == id)
        .then(|| queue.take())
        .flatten()
}

pub(crate) fn abandon(id: usize) {
    if let Ok(mut q) = REQUEST.lock()
        && let Some(request) = matching(&mut q, id)
    {
        request.slot.finish(CANCEL);
    }
}

pub(crate) fn take(id: usize, allowed: impl FnOnce() -> bool) -> Option<Change> {
    let request = matching(&mut *REQUEST.lock().ok()?, id)?;
    if !request.slot.waiting(now()) || !crate::home::owns(request.pid) {
        request.slot.finish(CANCEL);
        return None;
    }
    request.decide(allowed(), now())
}

#[cfg(test)]
mod tests;
