//! A single sleeping accept thread while enabled. The stop event wakes it
//! without a loopback connection, a timer or a second control socket.
use super::{Config, FAILED, OCCUPIED, Status, request, upstream};
use std::{
    io,
    net::{Ipv4Addr, Shutdown, TcpListener, TcpStream},
    os::windows::io::{AsRawHandle, AsRawSocket, FromRawHandle, OwnedHandle},
    ptr::null_mut,
    sync::{
        Arc, Weak,
        atomic::{AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::WAIT_OBJECT_0,
    Networking::WinSock::{
        FD_ACCEPT, FD_CLOSE, WSAEnumNetworkEvents, WSAEventSelect, WSANETWORKEVENTS,
    },
    System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects},
};

fn event() -> Result<OwnedHandle, &'static str> {
    let raw = unsafe { CreateEventW(null_mut(), 1, 0, null_mut()) };
    if raw.is_null() {
        return Err(FAILED);
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
}

pub(super) struct Server {
    status: Status,
    stop: Arc<OwnedHandle>,
    task: Option<JoinHandle<()>>,
    service: Arc<upstream::Service>,
}

impl Server {
    pub fn bind(config: &Config, base: url::Url) -> Result<Self, &'static str> {
        let ip = if config.lan {
            Ipv4Addr::UNSPECIFIED
        } else {
            Ipv4Addr::LOCALHOST
        };
        let stop = Arc::new(event()?);
        let ready = event()?;
        let socket = TcpListener::bind((ip, config.port)).map_err(|err| {
            if err.kind() == io::ErrorKind::AddrInUse {
                OCCUPIED
            } else {
                FAILED
            }
        })?;
        let flags = (FD_ACCEPT | FD_CLOSE) as i32;
        if unsafe {
            WSAEventSelect(
                socket.as_raw_socket() as _,
                ready.as_raw_handle() as _,
                flags,
            )
        } != 0
        {
            return Err(FAILED);
        }
        let service = Arc::new(upstream::Service::new(base));
        let owner = service.clone();
        let signal = stop.clone();
        let task = thread::Builder::new()
            .name("translation-bridge".into())
            .spawn(move || accept(socket, ready, signal, owner))
            .map_err(|_| FAILED)?;
        Ok(Self {
            status: Status::Running {
                port: config.port,
                lan: config.lan,
            },
            stop,
            task: Some(task),
            service,
        })
    }

    pub fn finished(&self) -> bool {
        self.task.as_ref().is_none_or(JoinHandle::is_finished)
    }
    pub fn status(&self) -> Status {
        self.status
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.service.stop();
        unsafe {
            SetEvent(self.stop.as_raw_handle());
        }
        if let Some(task) = self.task.take() {
            // Only the nonblocking accept thread is joined, never a network read.
            let _ = task.join();
        }
    }
}

// One shared cap across generations, including any WinHTTP calls still
// unwinding after Stop. No unbounded thread pool or backlog of payloads.
const LIMIT: usize = 6;
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
struct Slot;
impl Drop for Slot {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::AcqRel);
    }
}

fn accept(
    socket: TcpListener,
    ready: OwnedHandle,
    stop: Arc<OwnedHandle>,
    service: Arc<upstream::Service>,
) {
    let handles = [stop.as_raw_handle(), ready.as_raw_handle()];
    let mut clients: Vec<Weak<TcpStream>> = Vec::with_capacity(LIMIT);
    while unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) } == WAIT_OBJECT_0 + 1 {
        let mut events = WSANETWORKEVENTS::default();
        if unsafe {
            WSAEnumNetworkEvents(
                socket.as_raw_socket() as _,
                ready.as_raw_handle() as _,
                &mut events,
            )
        } != 0
            || events.lNetworkEvents & FD_CLOSE as i32 != 0
        {
            break;
        }
        // A successful accept re-enables FD_ACCEPT for the next queued client.
        let stream = match socket.accept() {
            Ok((stream, _)) => stream,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::ConnectionAborted
                        | io::ErrorKind::ConnectionReset
                ) =>
            {
                continue;
            }
            Err(_) => break,
        };
        if service.stopped() {
            break;
        }
        // Winsock passes the listening socket's event association down to
        // accepted sockets. Remove it before switching a client to blocking I/O.
        if unsafe { WSAEventSelect(stream.as_raw_socket() as _, 0, 0) } != 0 {
            continue;
        }
        if ACTIVE
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < LIMIT).then_some(n + 1)
            })
            .is_err()
        {
            request::busy(&stream);
            continue;
        }
        let slot = Slot;
        if stream.set_nonblocking(false).is_err()
            || stream
                .set_read_timeout(Some(Duration::from_secs(10)))
                .is_err()
            || stream
                .set_write_timeout(Some(Duration::from_secs(15)))
                .is_err()
        {
            continue;
        }
        let stream = Arc::new(stream);
        clients.retain(|s| s.strong_count() != 0);
        clients.push(Arc::downgrade(&stream));
        let service = service.clone();
        let _ = thread::Builder::new()
            .name("translation-request".into())
            .spawn(move || {
                let _slot = slot;
                request::serve(&stream, &service);
            });
    }
    service.stop();
    drop(socket);
    for stream in clients.into_iter().filter_map(|w| w.upgrade()) {
        let _ = stream.shutdown(Shutdown::Both);
    }
}
