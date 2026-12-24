//! Async WinHTTP driven by one request worker. Only a missing route can
//! select a compatible path on the same host. Never follow a redirect.
use super::{Provider, endpoint, image_translate, local, valid_header};
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::{Win32::Networking::WinHttp::*, core::w};
use zeroize::Zeroizing;

#[cfg(test)]
mod tests;
mod transfer;

struct Handle(*mut c_void);
impl Handle {
    fn new(ptr: *mut c_void) -> Result<Self, String> {
        if ptr.is_null() {
            Err(network_error())
        } else {
            Ok(Self(ptr))
        }
    }
    fn set(&self, key: u32, value: u32) -> Result<(), String> {
        if unsafe { WinHttpSetOption(self.0, key, (&value as *const u32).cast(), 4) } == 0 {
            return Err("无法应用网络连接设置".into());
        }
        Ok(())
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn network_error() -> String {
    network_error_code(std::io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32)
}
pub(super) const CONNECTION_TIMEOUT: &str = "连接超时，请稍后重试";
pub(super) const RESPONSE_TIMEOUT: &str = "模型服务响应超时";
pub(super) const REQUEST_TIMEOUT: &str = "模型服务返回 HTTP 408，请检查协议、模型和请求参数";
pub(super) const GATEWAY_TIMEOUT: &str = "模型服务返回 HTTP 504，请检查协议、模型和请求参数";
fn network_error_code(code: u32) -> String {
    match code {
        12002 => CONNECTION_TIMEOUT.into(),
        12007 => "无法解析供应商地址".into(),
        12175 => "供应商连接的安全证书无效".into(),
        _ => format!("无法连接模型服务，请检查 API 地址和网络（{code}）"),
    }
}
fn check(cancel: &AtomicBool, start: Instant, limit: Duration) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        return Err("已停止生成".into());
    }
    if start.elapsed() > limit {
        return Err(RESPONSE_TIMEOUT.into());
    }
    Ok(())
}
fn headers(provider: &Provider, post: bool, index: bool) -> Result<Zeroizing<Vec<u16>>, String> {
    static SESSION: OnceLock<String> = OnceLock::new();
    let session = SESSION.get_or_init(|| {
        format!(
            "hln-{:x}-{:x}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        )
    });
    let mut text = Zeroizing::new(String::new());
    if post {
        text.push_str("Content-Type: application/json\r\n");
    }
    for (name, value) in &provider.headers {
        if !valid_header(name, value) {
            return Err("自定义请求头无效".into());
        }
        if index && name.eq_ignore_ascii_case("user-agent") {
            continue;
        }
        text.push_str(name);
        text.push_str(": ");
        text.push_str(
            &value
                .replace("\x24{sessionId}", session)
                .replace("\x24{appVersion}", env!("CARGO_PKG_VERSION")),
        );
        text.push_str("\r\n");
    }
    if !provider.api_key.is_empty() {
        if !provider.api_key.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("请检查 API 密钥".into());
        }
        text.push_str("Authorization: Bearer ");
        text.push_str(&provider.api_key);
        text.push_str("\r\n");
    }
    Ok(Zeroizing::new(wide(&text)))
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Text,
    Image,
    ImageTranslation,
}
pub(super) fn request(
    provider: &Provider,
    cancel: &AtomicBool,
    // None requests the model catalogue. The flag selects the Responses format.
    payload: impl Fn(bool) -> Option<serde_json::Value>,
    read: impl FnMut(&[u8]) -> Result<bool, String>,
) -> Result<(), String> {
    request_bounded(provider, cancel, payload, read, Kind::Text, None)
}

// OCR shares a single deadline across all batches. Enforce it even during
// WinHTTP waits, before the first response chunk has arrived.
pub(super) fn request_until(
    provider: &Provider,
    cancel: &AtomicBool,
    deadline: Instant,
    payload: impl Fn(bool) -> Option<serde_json::Value>,
    read: impl FnMut(&[u8]) -> Result<bool, String>,
) -> Result<(), String> {
    request_bounded(provider, cancel, payload, read, Kind::Text, Some(deadline))
}

pub(super) fn image_request(
    provider: &Provider,
    cancel: &AtomicBool,
    kind: Kind,
    payload: impl Fn(bool) -> serde_json::Value,
    read: impl FnMut(&[u8]) -> Result<bool, String>,
) -> Result<(), String> {
    request_bounded(
        provider,
        cancel,
        |responses| Some(payload(responses)),
        read,
        kind,
        None,
    )
}

fn request_bounded(
    provider: &Provider,
    cancel: &AtomicBool,
    payload: impl Fn(bool) -> Option<serde_json::Value>,
    mut read: impl FnMut(&[u8]) -> Result<bool, String>,
    kind: Kind,
    deadline: Option<Instant>,
) -> Result<(), String> {
    if !provider.enabled {
        return Err("该模型供应商已禁用，请前往“模型与翻译”启用".into());
    }
    let base = endpoint(&provider.base_url)?;
    let direct = kind == Kind::ImageTranslation;
    let image = kind != Kind::Text;
    let index = image_translate::official(&provider.base_url)
        && matches!(
            provider.connection.request_path.as_str(),
            "" | "/chat/completions"
        )
        && (direct || matches!(provider.connection.models_path.as_str(), "" | "/models"));
    if provider.api_key.is_empty() && !local(&base) && !index {
        return Err("请先在“模型与翻译”设置中为该供应商配置 API 密钥".into());
    }
    provider.connection.validate()?;
    let timeout = provider.connection.timeout_secs.or(direct.then_some(120));
    let limit = Duration::from_secs(timeout.unwrap_or(180) as u64);
    let ms = timeout.map(|s| (s * 1000) as i32);
    let start = Instant::now();
    let limit = deadline.map_or(limit, |end| limit.min(end.saturating_duration_since(start)));
    check(cancel, start, limit)?;
    let access = if local(&base) {
        WINHTTP_ACCESS_TYPE_NO_PROXY
    } else {
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
    };
    let session = Handle::new(unsafe {
        WinHttpOpen(
            if index {
                w!("Index-Translate-Client/1.0")
            } else {
                w!("Highlighter-Native")
            },
            access,
            null(),
            null(),
            WINHTTP_FLAG_ASYNC,
        )
    })?;
    if unsafe {
        WinHttpSetTimeouts(
            session.0,
            ms.unwrap_or(6000),
            ms.unwrap_or(10000),
            ms.unwrap_or(15000),
            ms.unwrap_or(30000),
        )
    } == 0
    {
        return Err(network_error());
    }
    let host = wide(base.host_str().ok_or("无效的 API 地址")?);
    let port = base.port_or_known_default().ok_or("无效的 API 端口")?;
    let conn = Handle::new(unsafe { WinHttpConnect(session.0, host.as_ptr(), port, 0) })?;
    let prefix = base.path().trim_end_matches('/');
    let flags = WINHTTP_FLAG_ESCAPE_DISABLE
        | if base.scheme() == "https" {
            WINHTTP_FLAG_SECURE
        } else {
            0
        };
    for version in ["", "/v1"] {
        if !version.is_empty() && prefix.ends_with("/v1") {
            break;
        }
        for responses in [true, false] {
            if responses && (provider.protocol != "openai-responses" || (direct && index)) {
                continue;
            }
            check(cancel, start, limit)?;
            let body = payload(responses);
            if responses && body.is_none() {
                continue;
            }
            let route = match (&body, responses) {
                (None, _) => "models",
                (_, true) => "responses",
                _ => "chat/completions",
            };
            let custom = if body.is_none() {
                &provider.connection.models_path
            } else {
                &provider.connection.request_path
            };
            let path = if custom.is_empty() {
                wide(&format!("{prefix}{version}/{route}"))
            } else {
                wide(&format!("{prefix}{custom}"))
            };
            let verb = if body.is_some() {
                w!("POST")
            } else {
                w!("GET")
            };
            let req = Handle::new(unsafe {
                WinHttpOpenRequest(conn.0, verb, path.as_ptr(), null(), null(), null(), flags)
            })?;
            req.set(
                WINHTTP_OPTION_REDIRECT_POLICY,
                WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
            )?;
            req.set(
                WINHTTP_OPTION_DISABLE_FEATURE,
                WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION,
            )?;
            let raw = Zeroizing::new(match &body {
                Some(data) => serde_json::to_vec(data).map_err(|_| "请求格式无效")?,
                None => Vec::new(),
            });
            let post = body.is_some();
            drop(body);
            if image && raw.len() > 20 * 1024 * 1024 + 65536 {
                return Err("图片过大，请缩小选区".into());
            }
            if !image && raw.len() > 4 * 1024 * 1024 {
                return Err("对话内容过长，请缩短原文或追问".into());
            }
            let headers = headers(provider, post, index)?;
            let transfer = transfer::Transfer::new(req, headers, raw, cancel, start, limit)?;
            let status = transfer.send()?;
            match status {
                200..=299 => {}
                // A fallback POST would send the same image twice.
                404 if direct => {
                    return Err("未找到图片翻译模型或接口，请检查功能模型和请求路径".into());
                }
                404 if custom.is_empty() => continue,
                412 if index => {
                    return Err("bilibili 拒绝了请求，请检查官方接口地址和请求头".into());
                }
                413 if image => return Err("图片过大，请缩小选区".into()),
                300..=399 => return Err("供应商地址发生重定向，请填写最终 API 地址".into()),
                401 | 403 => return Err("模型服务拒绝访问，请检查 API 密钥和模型权限".into()),
                408 => return Err(REQUEST_TIMEOUT.into()),
                429 => return Err("模型服务额度不足或请求频繁，请稍后重试".into()),
                504 => return Err(GATEWAY_TIMEOUT.into()),
                _ => {
                    return Err(format!(
                        "模型服务返回 HTTP {status}，请检查协议、模型和请求参数"
                    ));
                }
            }
            return transfer.receive(&mut read);
        }
    }
    Err("未找到模型或接口，请检查 API 地址、协议和模型 ID".into())
}
