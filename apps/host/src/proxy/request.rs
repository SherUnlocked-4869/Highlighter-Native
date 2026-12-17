//! One bounded HTTP/1 request per connection. Never pass a client URL,
//! cookie, Host, forwarding header or an arbitrary path to the upstream.
use super::{MODEL, upstream::Service};
use serde::{Deserialize, Deserializer};
use serde_json::value::RawValue;
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::TcpStream,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

pub(super) const CORS: &str = concat!(
    "Access-Control-Allow-Origin: *\r\n",
    "Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n",
    "Access-Control-Allow-Headers: Authorization, Content-Type, *\r\n",
    "Access-Control-Allow-Private-Network: true\r\n",
    "Access-Control-Max-Age: 86400\r\n",
    "Connection: close\r\n",
);
const MAX_BODY: usize = 32 * 1024 * 1024;
const HEADER: usize = 16 * 1024;
static BUFFERED: AtomicUsize = AtomicUsize::new(0);

fn respond(mut stream: &TcpStream, status: &str, content: &str, body: &str) {
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\n{CORS}Content-Type: {content}; charset=utf-8\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
}

fn error(stream: &TcpStream, code: u16) {
    let status = match code {
        404 => "404 Not Found",
        405 => "405 Method Not Allowed",
        411 => "411 Length Required",
        413 => "413 Payload Too Large",
        431 => "431 Request Header Fields Too Large",
        502 => "502 Bad Gateway",
        503 => "503 Service Unavailable",
        _ => "400 Bad Request",
    };
    respond(
        stream,
        status,
        "application/json",
        &format!(r#"{{"error":"{status}"}}"#),
    );
}

pub(super) fn busy(mut stream: &TcpStream) {
    // Still nonblocking. A saturated listener never waits on an extra client.
    let _ = stream.write(concat!("HTTP/1.1 503 Service Unavailable\r\n",
        "Connection: close\r\nRetry-After: 1\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: 0\r\n\r\n").as_bytes());
}

struct Incoming<'a>(&'a TcpStream, Instant);
impl Read for Incoming<'_> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        if self.1.elapsed() > Duration::from_secs(30) {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.0.read(bytes)
    }
}

fn line(input: &mut impl BufRead, left: &mut usize) -> Result<String, u16> {
    let mut bytes = Vec::new();
    let count = Read::take(input, *left as u64)
        .read_until(b'\n', &mut bytes)
        .map_err(|_| 400u16)?;
    *left -= count;
    if !bytes.ends_with(b"\r\n") {
        return Err(if *left == 0 { 431 } else { 400 });
    }
    bytes.truncate(count - 2);
    if !bytes
        .iter()
        .all(|b| *b == b'\t' || *b == b' ' || b.is_ascii_graphic())
    {
        return Err(400);
    }
    String::from_utf8(bytes).map_err(|_| 400)
}

struct Head {
    route: String,
    method: String,
    size: Option<usize>,
    chunked: bool,
    expect: bool,
    authorization: Option<Zeroizing<String>>,
}

fn headers(input: &mut impl BufRead) -> Result<Head, u16> {
    let mut left = HEADER;
    let first = line(input, &mut left)?;
    let mut parts = first.split(' ');
    let (Some(method), Some(target), Some("HTTP/1.0" | "HTTP/1.1"), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(400);
    };
    if !target.starts_with('/') || target.starts_with("//") || target.contains(['#', '\\', '\t']) {
        return Err(400);
    }
    let mut h = Head {
        route: target.split('?').next().unwrap_or("").to_owned(),
        method: method.to_owned(),
        size: None,
        chunked: false,
        expect: false,
        authorization: None,
    };
    loop {
        let field = Zeroizing::new(line(input, &mut left)?);
        if field.is_empty() {
            break;
        }
        let (name, value) = field.split_once(':').ok_or(400u16)?;
        if name.is_empty()
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_|~".contains(&b))
        {
            return Err(400);
        }
        let value = value.trim();
        match name.to_ascii_lowercase().as_str() {
            "content-length" => {
                if h.size.is_some() || h.chunked || !value.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(400);
                }
                h.size = Some(value.parse().map_err(|_| 400u16)?);
            }
            "transfer-encoding" => {
                if h.size.is_some() || h.chunked || !value.eq_ignore_ascii_case("chunked") {
                    return Err(400);
                }
                h.chunked = true;
            }
            "authorization" => {
                if h.authorization.is_some() || value.contains('\t') {
                    return Err(400);
                }
                h.authorization = Some(Zeroizing::new(value.to_owned()));
            }
            "expect" if value.eq_ignore_ascii_case("100-continue") => h.expect = true,
            "expect" => return Err(400),
            "content-encoding" if !value.eq_ignore_ascii_case("identity") => return Err(400),
            _ => {}
        }
    }
    Ok(h)
}

// Requests share a single body budget. A group of clients cannot each
// allocate the maximum, even when they send unbounded chunked input.
#[derive(Default)]
pub(super) struct Body {
    pub(super) bytes: Zeroizing<Vec<u8>>,
    reserved: usize,
}
impl Drop for Body {
    fn drop(&mut self) {
        BUFFERED.fetch_sub(self.reserved, Ordering::AcqRel);
    }
}
impl Body {
    fn read(&mut self, input: &mut impl Read, size: usize) -> Result<(), u16> {
        let old = self.bytes.len();
        let end = old
            .checked_add(size)
            .filter(|&n| n <= MAX_BODY)
            .ok_or(413u16)?;
        if end > self.reserved {
            let wanted = end.next_multiple_of(16 * 1024);
            let extra = wanted.max((2 * self.reserved).min(MAX_BODY)) - self.reserved;
            BUFFERED
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                    (used + extra <= MAX_BODY).then_some(used + extra)
                })
                .map_err(|_| 503u16)?;
            self.reserved += extra;
            self.bytes
                .try_reserve_exact(self.reserved - old + 96)
                .map_err(|_| 503u16)?;
        }
        self.bytes.resize(end, 0);
        input.read_exact(&mut self.bytes[old..]).map_err(|_| 400u16)
    }

    fn chunked(&mut self, input: &mut impl BufRead) -> Result<(), u16> {
        let mut overhead = 128 * 1024;
        loop {
            let field = line(input, &mut overhead)?;
            let hex = field.split(';').next().unwrap_or("");
            if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(400);
            }
            let count = usize::from_str_radix(hex, 16).map_err(|_| 400u16)?;
            if count == 0 {
                while !line(input, &mut overhead)?.is_empty() {}
                return Ok(());
            }
            self.read(input, count)?;
            if !line(input, &mut overhead)?.is_empty() {
                return Err(400);
            }
        }
    }
}

// Borrow just the two fields being amended. Avoid materializing messages,
// base64 content or a whole DOM, and preserve explicitly supplied choices.
fn present<'de, D: Deserializer<'de>>(d: D) -> Result<Option<&'de RawValue>, D::Error> {
    <&RawValue>::deserialize(d).map(Some)
}

#[derive(Deserialize)]
struct Defaults<'a> {
    #[serde(borrow, default, deserialize_with = "present")]
    temperature: Option<&'a RawValue>,
    #[serde(borrow, default, deserialize_with = "present")]
    chat_template_kwargs: Option<&'a RawValue>,
}
#[derive(Deserialize)]
struct Template<'a> {
    #[serde(borrow, default, deserialize_with = "present")]
    enable_thinking: Option<&'a RawValue>,
}

fn defaults(bytes: &mut Vec<u8>) {
    let Some(start) = bytes.iter().position(|c| !c.is_ascii_whitespace()) else {
        return;
    };
    if bytes[start] != b'{' {
        return;
    }
    let Ok(fields) = serde_json::from_slice::<Defaults>(bytes) else {
        return;
    };
    let mut insert = Vec::<(usize, usize, &'static str)>::new();
    let offset = |s: &str| s.as_ptr() as usize - bytes.as_ptr() as usize;
    let mut extra = Vec::new();
    match fields.temperature.map(RawValue::get) {
        None => extra.push(r#""temperature":0"#),
        Some(s @ "null") => insert.push((offset(s), s.len(), "0")),
        _ => {}
    }
    const KW: &str = r#"{"enable_thinking":false}"#;
    match fields.chat_template_kwargs.map(RawValue::get) {
        None => extra.push(r#""chat_template_kwargs":{"enable_thinking":false}"#),
        Some(s) if !s.starts_with('{') => insert.push((offset(s), s.len(), KW)),
        Some(s) => {
            let Ok(obj) = serde_json::from_str::<Template>(s) else {
                return;
            };
            if obj.enable_thinking.is_none() {
                let empty = s[1..].trim_start().starts_with('}');
                insert.push((
                    offset(s) + 1,
                    0,
                    if empty {
                        r#""enable_thinking":false"#
                    } else {
                        r#""enable_thinking":false,"#
                    },
                ));
            }
        }
    }
    insert.sort_unstable_by_key(|(at, _, _)| std::cmp::Reverse(*at));
    for (at, len, text) in insert {
        bytes.splice(at..at + len, text.bytes());
    }
    if !extra.is_empty() {
        let mut text = extra.join(",");
        if bytes[start + 1..].iter().find(|c| !c.is_ascii_whitespace()) != Some(&b'}') {
            text.push(',');
        }
        bytes.splice(start + 1..start + 1, text.bytes());
    }
}

pub(super) fn serve(mut stream: &TcpStream, service: &Service) {
    if service.stopped() {
        return;
    }
    let mut input = BufReader::new(Incoming(stream, Instant::now()));
    let h = match headers(&mut input) {
        Ok(h) => h,
        Err(code) => return error(stream, code),
    };
    match (h.method.as_str(), h.route.as_str()) {
        ("OPTIONS", _) => return respond(stream, "200 OK", "text/plain", ""),
        ("GET", "/") => {
            return respond(
                stream,
                "200 OK",
                "text/plain",
                "Index-Translate Proxy Ready",
            );
        }
        ("GET", "/models" | "/v1/models") => {
            return respond(
                stream,
                "200 OK",
                "application/json",
                &format!(r#"{{"object":"list","data":[{{"id":"{MODEL}","object":"model"}}]}}"#),
            );
        }
        ("GET", _) => return error(stream, 404),
        ("POST", _) => {}
        _ => return error(stream, 405),
    }
    let Some(path) = ["/chat/completions", "/completions", "/responses"]
        .into_iter()
        .find(|tail| h.route.trim_end_matches('/').ends_with(*tail))
    else {
        return error(stream, 404);
    };
    if h.size.is_some_and(|size| size > MAX_BODY) {
        return error(stream, 413);
    }
    if !h.chunked && h.size.is_none() {
        return error(stream, 411);
    }
    let Ok(base) = service.destination() else {
        return error(stream, 502);
    };
    if h.expect && stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").is_err() {
        return;
    }
    let mut body = Body::default();
    let result = if let Some(size) = h.size {
        body.read(&mut input, size)
    } else {
        body.chunked(&mut input)
    };
    if let Err(code) = result {
        return error(stream, code);
    }
    defaults(&mut body.bytes);
    if service
        .forward(
            stream,
            &base,
            path,
            h.authorization.as_ref().map(|v| v.as_str()),
            body,
        )
        .is_err()
    {
        error(stream, 502);
    }
}
