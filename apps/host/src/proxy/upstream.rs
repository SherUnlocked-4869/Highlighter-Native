//! Fixed-destination relay. Neither the model provider store nor its keys
//! participate here. Each client supplies its own optional Authorization.
use super::{
    Config,
    request::{Body, CORS},
};
use platform_win::wide;
use std::{
    ffi::c_void,
    io::Write,
    net::TcpStream,
    ptr::{null, null_mut},
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use url::Url;
use windows_sys::{Win32::Networking::WinHttp::*, core::w};
use zeroize::Zeroizing;

struct Handle(*mut c_void);
impl Handle {
    fn new(h: *mut c_void) -> Result<Self, ()> {
        if h.is_null() { Err(()) } else { Ok(Self(h)) }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}

// Only the immutable WinHTTP session is shared, never individual request
// handles. All workers retain the Service while using this connection pool.
struct Session(Handle);
unsafe impl Send for Session {}
unsafe impl Sync for Session {}

impl Session {
    fn new() -> Result<Self, ()> {
        let handle = Handle::new(unsafe {
            WinHttpOpen(
                w!("Index-Translate-Client/1.0"),
                WINHTTP_ACCESS_TYPE_NO_PROXY,
                null(),
                null(),
                0,
            )
        })?;
        if unsafe { WinHttpSetTimeouts(handle.0, 6000, 10000, 15000, 120000) } == 0 {
            return Err(());
        }
        Ok(Self(handle))
    }
}

pub(super) struct Service {
    bound_port: u16,
    session: OnceLock<Session>,
    cancelled: AtomicBool,
}

impl Service {
    pub fn new(bound_port: u16) -> Self {
        Self {
            bound_port,
            session: OnceLock::new(),
            cancelled: AtomicBool::new(false),
        }
    }
    pub fn stop(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
    pub fn stopped(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    // Resolve once before accepting a POST body. New requests pick up an
    // edited upstream immediately. Existing requests retain their destination.
    pub fn destination(&self) -> Result<Url, ()> {
        let config = Config::stored().map_err(|_| ())?.ok_or(())?;
        // Bind changes are deferred until restart. Prevent a loop back into
        // the actual port as well as the port saved for the next start.
        config.upstream(Some(self.bound_port)).map_err(|_| ())
    }

    fn connect(&self, base: &Url) -> Result<Handle, ()> {
        if self.session.get().is_none() {
            let _ = self.session.set(Session::new()?);
        }
        let session = &self.session.get().ok_or(())?.0;
        let host = wide(base.host_str().ok_or(())?);
        let port = base.port_or_known_default().ok_or(())?;
        Handle::new(unsafe { WinHttpConnect(session.0, host.as_ptr(), port, 0) })
    }

    // Err means no status has been emitted and a local 502 is still valid.
    // A truncated upstream response must not get a second HTTP response.
    pub fn forward(
        &self,
        mut client: &TcpStream,
        base: &Url,
        suffix: &str,
        auth: Option<&str>,
        payload: Body,
    ) -> Result<(), ()> {
        if self.stopped() {
            return Ok(());
        }
        let start = Instant::now();
        let conn = self.connect(base)?;
        let path = wide(&format!("{}{suffix}", base.path().trim_end_matches('/')));
        let flags = WINHTTP_FLAG_ESCAPE_DISABLE
            | if base.scheme() == "https" {
                WINHTTP_FLAG_SECURE
            } else {
                0
            };
        let req = Handle::new(unsafe {
            WinHttpOpenRequest(
                conn.0,
                w!("POST"),
                path.as_ptr(),
                null(),
                null(),
                null(),
                flags,
            )
        })?;
        let disable =
            WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION | WINHTTP_DISABLE_REDIRECTS;
        let mut headers = Zeroizing::new(String::from("Content-Type: application/json\r\n"));
        if let Some(value) = auth.filter(|s| !s.is_empty()) {
            headers.push_str("Authorization: ");
            headers.push_str(value);
            headers.push_str("\r\n");
        }
        let headers = Zeroizing::new(wide(&headers));
        let body = &payload.bytes;
        let data = if body.is_empty() {
            null()
        } else {
            body.as_ptr().cast()
        };
        let n = body.len() as u32;
        let mut status = 0u32;
        let mut len = 4;
        unsafe {
            if WinHttpSetOption(
                req.0,
                WINHTTP_OPTION_DISABLE_FEATURE,
                (&raw const disable).cast(),
                4,
            ) == 0
                || self.stopped()
                || WinHttpSendRequest(
                    req.0,
                    headers.as_ptr(),
                    (headers.len() - 1) as u32,
                    data,
                    n,
                    n,
                    0,
                ) == 0
                || self.stopped()
                || WinHttpReceiveResponse(req.0, null_mut()) == 0
                || WinHttpQueryHeaders(
                    req.0,
                    WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                    null(),
                    (&raw mut status).cast(),
                    &mut len,
                    null_mut(),
                ) == 0
                || !(200..=599).contains(&status)
            {
                return Err(());
            }
        }
        // WinHTTP no longer references the optional request buffer after
        // ReceiveResponse. Free its allocation before a long streamed answer.
        drop(payload);
        let mut out = format!("HTTP/1.1 {status} Relay\r\n{CORS}");
        for (key, name) in [
            (WINHTTP_QUERY_CONTENT_TYPE, "Content-Type"),
            (WINHTTP_QUERY_CACHE_CONTROL, "Cache-Control"),
            (WINHTTP_QUERY_CONTENT_ENCODING, "Content-Encoding"),
            (WINHTTP_QUERY_RETRY_AFTER, "Retry-After"),
        ] {
            if let Some(value) = header(&req, key) {
                out.push_str(name);
                out.push_str(": ");
                out.push_str(&value);
                out.push_str("\r\n");
            }
        }
        if matches!(status, 204 | 304) {
            out.push_str("\r\n");
            let _ = client.write_all(out.as_bytes());
            return Ok(());
        }
        out.push_str("Transfer-Encoding: chunked\r\n\r\n");
        let _ = client.set_nodelay(true);
        if self.stopped() || client.write_all(out.as_bytes()).is_err() {
            return Ok(());
        }

        let mut block = [0u8; 8192];
        while !self.stopped() && start.elapsed() < Duration::from_secs(120) {
            let mut available = 0;
            if unsafe { WinHttpQueryDataAvailable(req.0, &mut available) } == 0 {
                break;
            }
            if available == 0 {
                let _ = client.write_all(b"0\r\n\r\n");
                break;
            }
            let mut count = 0;
            if self.stopped()
                || unsafe {
                    WinHttpReadData(
                        req.0,
                        block.as_mut_ptr().cast(),
                        available.min(block.len() as u32),
                        &mut count,
                    )
                } == 0
                || count == 0
            {
                break;
            }
            if write!(client, "{count:x}\r\n").is_err()
                || client.write_all(&block[..count as usize]).is_err()
                || client.write_all(b"\r\n").is_err()
            {
                break;
            }
        }
        Ok(())
    }
}

fn header(request: &Handle, key: u32) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut bytes = size_of_val(&buf) as u32;
    if unsafe {
        WinHttpQueryHeaders(
            request.0,
            key,
            null(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
            null_mut(),
        )
    } == 0
    {
        return None;
    }
    let text = String::from_utf16(buf.get(..bytes as usize / 2)?).ok()?;
    (!text.is_empty() && text.bytes().all(|b| b.is_ascii_graphic() || b == b' ')).then_some(text)
}
