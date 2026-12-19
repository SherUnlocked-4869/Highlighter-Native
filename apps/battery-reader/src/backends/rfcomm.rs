//! Nonblocking Winsock RFCOMM with explicit connect/read/write deadlines.
use super::{Battery, sample::BluetoothSample};
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use winapi::um::winsock2::*;
use winapi::um::ws2bth::{AF_BTH, BTHPROTO_RFCOMM, SOCKADDR_BTH};
use windows::core::GUID;

pub(super) trait Link {
    fn send_all(&mut self, bytes: &[u8], deadline: Instant) -> bool;
    fn receive(&mut self, deadline: Instant) -> Option<Vec<u8>>;
}

pub(super) struct Socket(SOCKET);
impl Drop for Socket {
    fn drop(&mut self) {
        unsafe {
            let _ = closesocket(self.0);
        }
    }
}

impl Socket {
    pub fn connect(address: u64, service: u128, deadline: Instant) -> Option<Self> {
        if Instant::now() >= deadline || address == 0 || address > 0xffff_ffff_ffff || service == 0
        {
            return None;
        }
        static STARTED: OnceLock<bool> = OnceLock::new();
        if !*STARTED.get_or_init(|| unsafe { WSAStartup(0x0202, &mut std::mem::zeroed()) == 0 }) {
            return None;
        }
        let raw = unsafe { socket(AF_BTH as i32, SOCK_STREAM, BTHPROTO_RFCOMM as i32) };
        if raw == INVALID_SOCKET {
            return None;
        }
        let socket = Self(raw);
        if unsafe { ioctlsocket(socket.0, FIONBIO, &mut 1) } != 0 {
            return None;
        }
        let guid = GUID::from_u128(service);
        let endpoint = SOCKADDR_BTH {
            addressFamily: AF_BTH,
            btAddr: address,
            serviceClassId: winapi::shared::guiddef::GUID {
                Data1: guid.data1,
                Data2: guid.data2,
                Data3: guid.data3,
                Data4: guid.data4,
            },
            port: 0,
        };
        let result = unsafe {
            connect(
                socket.0,
                (&endpoint as *const SOCKADDR_BTH).cast(),
                std::mem::size_of::<SOCKADDR_BTH>() as i32,
            )
        };
        if result != 0 {
            let error = unsafe { WSAGetLastError() };
            if ![WSAEWOULDBLOCK, WSAEINPROGRESS, WSAEALREADY].contains(&error)
                || !socket.wait(false, deadline)
            {
                return None;
            }
        }
        Some(socket)
    }

    fn wait(&self, reading: bool, deadline: Instant) -> bool {
        let Some(left) = deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
        else {
            return false;
        };
        let timeout = timeval {
            tv_sec: left.as_secs().min(i32::MAX as u64) as i32,
            tv_usec: left.subsec_micros() as i32,
        };
        let mut ready = fd_set {
            fd_count: 1,
            fd_array: [0; FD_SETSIZE],
        };
        ready.fd_array[0] = self.0;
        let mut errors = ready;
        let result = unsafe {
            select(
                0,
                if reading {
                    &mut ready
                } else {
                    std::ptr::null_mut()
                },
                if reading {
                    std::ptr::null_mut()
                } else {
                    &mut ready
                },
                &mut errors,
                &timeout,
            )
        };
        if result <= 0 || errors.fd_count != 0 || ready.fd_count == 0 {
            return false;
        }
        let mut error = 0i32;
        let mut length = std::mem::size_of::<i32>() as i32;
        unsafe {
            getsockopt(
                self.0,
                SOL_SOCKET,
                SO_ERROR,
                (&mut error as *mut i32).cast(),
                &mut length,
            ) == 0
                && error == 0
        }
    }
}

impl Link for Socket {
    fn send_all(&mut self, mut bytes: &[u8], deadline: Instant) -> bool {
        while !bytes.is_empty() {
            if Instant::now() >= deadline {
                return false;
            }
            let sent = unsafe {
                send(
                    self.0,
                    bytes.as_ptr().cast(),
                    bytes.len().min(i32::MAX as usize) as i32,
                    0,
                )
            };
            if sent > 0 {
                bytes = &bytes[sent as usize..];
            } else if sent < 0
                && unsafe { WSAGetLastError() } == WSAEWOULDBLOCK
                && self.wait(false, deadline)
            {
                continue;
            } else {
                return false;
            }
        }
        true
    }

    fn receive(&mut self, deadline: Instant) -> Option<Vec<u8>> {
        loop {
            if !self.wait(true, deadline) {
                return None;
            }
            let mut bytes = [0u8; 512];
            let received =
                unsafe { recv(self.0, bytes.as_mut_ptr().cast(), bytes.len() as i32, 0) };
            if received > 0 {
                return Some(bytes[..received as usize].to_vec());
            }
            if received == 0 || unsafe { WSAGetLastError() } != WSAEWOULDBLOCK {
                return None;
            }
        }
    }
}

pub(super) const SAMPLE_LIFETIME: Duration = Duration::from_secs(660);

#[derive(Default)]
struct Slot {
    token: u64,
    running: bool,
    attempted: Option<Instant>,
    failures: u32,
    last: Option<BluetoothSample>,
}
#[derive(Default)]
pub(super) struct Cache {
    slots: HashMap<u64, Slot>,
    active: HashMap<u64, u64>,
    next_token: u64,
}

fn delay(failures: u32) -> Duration {
    Duration::from_secs((300u64 << failures.saturating_sub(1).min(3)).min(1800))
}

impl Cache {
    fn prepare<R: Clone>(
        &mut self,
        requests: &[R],
        now: Instant,
        address: fn(&R) -> u64,
        max_devices: usize,
        max_workers: usize,
    ) -> Vec<(R, u64)> {
        self.slots.retain(|key, _| {
            requests
                .iter()
                .take(max_devices)
                .any(|r| address(r) == *key)
        });
        let mut jobs = Vec::new();
        for request in requests.iter().take(max_devices) {
            let slot = self.slots.entry(address(request)).or_default();
            if slot.running
                || self.active.len() >= max_workers
                || self.active.contains_key(&address(request))
                || slot
                    .attempted
                    .is_some_and(|at| now.saturating_duration_since(at) < delay(slot.failures))
            {
                continue;
            }
            self.next_token = self.next_token.wrapping_add(1);
            slot.token = self.next_token;
            slot.running = true;
            slot.attempted = Some(now);
            self.active.insert(address(request), slot.token);
            jobs.push((request.clone(), slot.token));
        }
        jobs
    }

    fn complete(&mut self, address: u64, token: u64, battery: Option<Battery>, now: Instant) {
        if self.active.get(&address) != Some(&token) {
            return;
        }
        self.active.remove(&address);
        let Some(slot) = self
            .slots
            .get_mut(&address)
            .filter(|s| s.token == token && s.running)
        else {
            return;
        };
        slot.running = false;
        if let Some(battery) = battery {
            slot.last = Some(BluetoothSample {
                battery,
                measured_at: now,
            });
            slot.failures = 0;
        } else {
            slot.failures = slot.failures.saturating_add(1);
        }
    }

    fn samples(&self, now: Instant) -> HashMap<u64, BluetoothSample> {
        self.slots
            .iter()
            .filter_map(|(&address, slot)| {
                let sample = slot.last.as_ref()?;
                (now.saturating_duration_since(sample.measured_at) < SAMPLE_LIFETIME)
                    .then(|| (address, sample.clone()))
            })
            .collect()
    }
}

/// Per-protocol cache, worker limit and device limit. A delayed response cannot
/// resurrect a disconnected slot or overwrite a later connection generation.
pub(super) fn poll<R: Clone + Send + 'static>(
    storage: &'static OnceLock<Mutex<Cache>>,
    requests: &[R],
    max_devices: usize,
    max_workers: usize,
    thread_name: &'static str,
    address: fn(&R) -> u64,
    read: fn(&R) -> Option<Battery>,
) -> HashMap<u64, BluetoothSample> {
    let cache = storage.get_or_init(Default::default);
    let jobs = cache.lock().unwrap_or_else(|p| p.into_inner()).prepare(
        requests,
        Instant::now(),
        address,
        max_devices,
        max_workers,
    );
    for (request, token) in jobs {
        let key = address(&request);
        if std::thread::Builder::new()
            .name(thread_name.into())
            .spawn(move || {
                let result = read(&request);
                cache.lock().unwrap_or_else(|p| p.into_inner()).complete(
                    key,
                    token,
                    result,
                    Instant::now(),
                );
            })
            .is_err()
        {
            cache.lock().unwrap_or_else(|p| p.into_inner()).complete(
                key,
                token,
                None,
                Instant::now(),
            );
        }
    }
    cache
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .samples(Instant::now())
}
