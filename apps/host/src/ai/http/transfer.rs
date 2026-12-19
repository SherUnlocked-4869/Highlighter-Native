//! Only the worker issues WinHTTP calls, one operation at a time. Closing
//! the request can finish asynchronously, even after that worker exits.
use super::*;
use std::sync::{Arc, Mutex, mpsc};

const NOTIFICATIONS: u32 = WINHTTP_CALLBACK_FLAG_SENDREQUEST_COMPLETE
    | WINHTTP_CALLBACK_FLAG_HEADERS_AVAILABLE
    | WINHTTP_CALLBACK_FLAG_DATA_AVAILABLE
    | WINHTTP_CALLBACK_FLAG_READ_COMPLETE
    | WINHTTP_CALLBACK_FLAG_REQUEST_ERROR
    | WINHTTP_CALLBACK_STATUS_HANDLE_CREATED
    | WINHTTP_CALLBACK_STATUS_HANDLE_CLOSING;

enum Event {
    Sent,
    Headers,
    Available(u32),
    Read(usize),
    Error(u32),
}

// WinHTTP can still access all three buffers after a cancelled call returns.
// The callback holds a separate Arc until HANDLE_CLOSING, its last notification.
struct Context {
    events: mpsc::SyncSender<Event>,
    headers: Zeroizing<Vec<u16>>,
    body: Zeroizing<Vec<u8>>,
    buffer: Mutex<[u8; 8192]>,
}

#[cfg(test)]
thread_local! {
    static LAST: std::cell::RefCell<std::sync::Weak<Context>> = const {
        std::cell::RefCell::new(std::sync::Weak::new())
    };
}

#[cfg(test)]
pub(super) fn released() -> impl Fn() -> bool {
    let context = LAST.with_borrow(Clone::clone);
    move || context.strong_count() == 0
}

unsafe extern "system" fn notify(
    _: *mut c_void,
    context: usize,
    status: u32,
    info: *mut c_void,
    bytes: u32,
) {
    if context == 0 {
        return;
    }
    let ptr = context as *const Context;
    let event = match status {
        WINHTTP_CALLBACK_STATUS_HANDLE_CLOSING => {
            // SAFETY: new registers exactly one strong reference per handle.
            drop(unsafe { Arc::from_raw(ptr) });
            return;
        }
        WINHTTP_CALLBACK_STATUS_SENDREQUEST_COMPLETE => Event::Sent,
        WINHTTP_CALLBACK_STATUS_HEADERS_AVAILABLE => Event::Headers,
        WINHTTP_CALLBACK_STATUS_DATA_AVAILABLE => {
            if info.is_null() || bytes as usize != size_of::<u32>() {
                Event::Error(0)
            } else {
                // The callback owns the DWORD, copy it before returning.
                Event::Available(unsafe { info.cast::<u32>().read_unaligned() })
            }
        }
        WINHTTP_CALLBACK_STATUS_READ_COMPLETE => Event::Read(bytes as usize),
        WINHTTP_CALLBACK_STATUS_REQUEST_ERROR => {
            let code = if !info.is_null() && bytes as usize >= size_of::<WINHTTP_ASYNC_RESULT>() {
                // The error structure is valid only during this callback.
                unsafe { (*info.cast::<WINHTTP_ASYNC_RESULT>()).dwError }
            } else {
                0
            };
            Event::Error(code)
        }
        _ => return,
    };
    // Never wait on a worker (the callback may even be running on it).
    let _ = unsafe { &*ptr }.events.try_send(event);
}

pub(super) struct Transfer<'a> {
    request: Handle,
    context: usize,
    state: Arc<Context>,
    events: mpsc::Receiver<Event>,
    cancel: &'a AtomicBool,
    start: Instant,
    limit: Duration,
}

impl<'a> Transfer<'a> {
    pub(super) fn new(
        request: Handle,
        headers: Zeroizing<Vec<u16>>,
        body: Zeroizing<Vec<u8>>,
        cancel: &'a AtomicBool,
        start: Instant,
        limit: Duration,
    ) -> Result<Self, String> {
        let (tx, events) = mpsc::sync_channel(1);
        let state = Arc::new(Context {
            events: tx,
            headers,
            body,
            buffer: Mutex::new([0; 8192]),
        });
        // A fresh request has no previous callback. Register the context
        // before SendRequest so even immediate failures have a closing path.
        let context = unsafe {
            if WinHttpSetStatusCallback(request.0, Some(notify), NOTIFICATIONS, 0).is_some() {
                return Err(network_error());
            }
            let context = Arc::into_raw(state.clone());
            if WinHttpSetOption(
                request.0,
                WINHTTP_OPTION_CONTEXT_VALUE,
                (&raw const context).cast(),
                size_of_val(&context) as u32,
            ) == 0
            {
                let error = network_error();
                drop(Arc::from_raw(context));
                return Err(error);
            }
            context as usize
        };
        #[cfg(test)]
        LAST.set(Arc::downgrade(&state));
        Ok(Self {
            request,
            context,
            state,
            events,
            cancel,
            start,
            limit,
        })
    }

    fn check(&self) -> Result<(), String> {
        check(self.cancel, self.start, self.limit)
    }

    fn wait(&self, started: i32) -> Result<Event, String> {
        if started == 0 {
            return Err(network_error());
        }
        loop {
            self.check()?;
            // Bound cancellation latency only while I/O is pending. This
            // does not change WinHTTP's per-phase timeouts or retry a POST.
            let wait = self
                .limit
                .saturating_sub(self.start.elapsed())
                .min(Duration::from_millis(40));
            match self.events.recv_timeout(wait) {
                Ok(Event::Error(code)) => return Err(network_error_code(code)),
                Ok(event) => {
                    self.check()?;
                    return Ok(event);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err("连接中断".into()),
            }
        }
    }

    pub(super) fn send(&self) -> Result<u32, String> {
        self.check()?;
        let req = self.request.0;
        let len = self.state.body.len() as u32;
        let sent = unsafe {
            WinHttpSendRequest(
                req,
                self.state.headers.as_ptr(),
                (self.state.headers.len() - 1) as u32,
                if len == 0 {
                    null()
                } else {
                    self.state.body.as_ptr().cast()
                },
                len,
                len,
                self.context,
            )
        };
        let Event::Sent = self.wait(sent)? else {
            return Err("无法发送模型请求".into());
        };
        let Event::Headers = self.wait(unsafe { WinHttpReceiveResponse(req, null_mut()) })? else {
            return Err("无法读取模型响应".into());
        };
        let mut status = 0u32;
        let mut bytes = 4;
        if unsafe {
            WinHttpQueryHeaders(
                req,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                (&raw mut status).cast(),
                &mut bytes,
                null_mut(),
            )
        } == 0
        {
            return Err(network_error());
        }
        Ok(status)
    }

    pub(super) fn receive(
        self,
        mut read: impl FnMut(&[u8]) -> Result<bool, String>,
    ) -> Result<(), String> {
        let mut total = 0usize;
        let mut buffer = self.state.buffer.lock().map_err(|_| "无法读取模型响应")?;
        loop {
            self.check()?;
            // A fixed-size ReadData can wait for enough bytes to fill the
            // buffer. Deliver small SSE deltas as soon as they are available.
            let query = unsafe { WinHttpQueryDataAvailable(self.request.0, null_mut()) };
            let Event::Available(available) = self.wait(query)? else {
                return Err("无法读取模型响应".into());
            };
            // Confirm EOF with a read even when the availability hint is zero.
            let capacity = available.clamp(1, buffer.len() as u32);
            // Do not touch the buffer again until READ_COMPLETE. On error
            // the worker relinquishes it to the closing callback.
            let started = unsafe {
                WinHttpReadData(
                    self.request.0,
                    buffer.as_mut_ptr().cast(),
                    capacity,
                    null_mut(),
                )
            };
            let Event::Read(count) = self.wait(started)? else {
                return Err("无法读取模型响应".into());
            };
            total += count;
            if total > 8 * 1024 * 1024 {
                return Err("模型服务返回数据过大".into());
            }
            if count == 0 || read(&buffer[..count])? {
                return self.check();
            }
        }
    }
}
