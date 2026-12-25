//! Opt-in update channel. Nothing here runs at startup or while capturing.
//! Release manifests and signing certificates are supplied at runtime; no
//! endpoint or key is compiled into the application.
use crate::preferences;
use serde::{Deserialize, Serialize};
use std::{
    ffi::c_void,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::Mutex,
    time::{Duration, Instant},
};
use url::Url;
use windows_sys::{
    Win32::{
        Networking::WinHttp::*,
        Security::{
            Cryptography::{CERT_SHA256_HASH_PROP_ID, CertGetCertificateContextProperty},
            WinTrust::*,
        },
        Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT,
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    core::{GUID, w},
};

const KEY: &str = "UpdateSource";
pub(crate) const SOURCE_LIMIT: usize = 2048;
const MANIFEST_LIMIT: usize = 64 * 1024;
const NOTES_LIMIT: usize = 4000;
const REQUEST_LIMIT: usize = 4096;
const MAX_INSTALLER_BYTES: u64 = 512 * 1024 * 1024;
pub(crate) const SIGNAL: u64 = 0xffff_fffc_0000_0000;

const INVALID_SOURCE: &str =
    "更新源地址无效，请填写不含凭据、参数或片段的 HTTPS 地址";
const LOAD_SOURCE: &str = "无法读取更新源设置";
const SAVE_SOURCE: &str = "无法保存更新源设置";
const MANIFEST_LARGE: &str = "更新清单过大";
const MANIFEST_BAD: &str = "更新清单格式无效";
const MANIFEST_SCHEMA: &str = "更新清单版本不受支持";
const MANIFEST_VERSION: &str = "更新清单版本号无效";
const MANIFEST_URL: &str = "更新清单下载地址必须是 HTTPS 地址";
const MANIFEST_SHA: &str = "更新清单 SHA-256 无效";
const MANIFEST_SIGNER: &str = "更新清单签名指纹无效";
const MANIFEST_SIZE: &str = "更新清单文件大小无效";
const MANIFEST_NOTES: &str = "更新清单说明过长";
const CONNECT: &str = "无法连接更新服务，请检查网络和更新源";
const RESPONSE: &str = "更新服务返回了错误状态";
const REDIRECT: &str = "更新服务发生重定向，请填写最终更新源地址";
const DOWNLOAD_DIR: &str = "更新下载目录无效";
const DOWNLOAD_CREATE: &str = "无法创建更新下载目录";
const DOWNLOAD_CONNECT: &str = "下载更新时连接中断，可重试继续下载";
const DOWNLOAD_WRITE: &str = "无法写入更新安装包";
const SIZE_MISMATCH: &str = "更新安装包大小与清单不一致";
const SHA_FAIL: &str = "更新安装包 SHA-256 校验失败";
const TRUST_FAIL: &str = "更新安装包签名校验失败";
const TRUST_MISMATCH: &str = "更新安装包签名指纹与清单不一致";
const FILE_BAD: &str = "更新安装包文件无效";
const REQUEST_BAD: &str = "更新安装请求无效";
const NOTIFY: &str = "无法通知主进程，请稍后重试";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Release {
    pub schema: u32,
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub signer: String,
    #[serde(default)]
    pub notes: String,
}

pub fn current_version() -> String {
    let version = env!("CARGO_PKG_VERSION");
    match crate::build_id::current().revision {
        0 => version.to_owned(),
        n => format!("{version}.{n}"),
    }
}

// A legacy release compares like revision zero. Only a stamped build may
// provide a fourth component, within the Windows file-version range.
fn parse_version(value: &str) -> Option<[u32; 4]> {
    let mut parts = value.split('.');
    let mut numbers = [0; 4];
    for n in &mut numbers[..3] {
        let part = parts.next()?;
        if part.is_empty() || part.len() > 6 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *n = part.parse().ok()?;
    }
    if let Some(revision) = parts.next() {
        if revision.len() > 5 || !revision.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        numbers[3] = u32::from(revision.parse::<std::num::NonZeroU16>().ok()?.get());
    }
    parts.next().is_none().then_some(numbers)
}

fn validate_https(value: &str, invalid: &'static str) -> Result<Url, &'static str> {
    let value = value.trim();
    if value.is_empty() || value.len() > SOURCE_LIMIT || value.chars().any(char::is_control) {
        return Err(invalid);
    }
    let url = Url::parse(value).map_err(|_| invalid)?;
    if url.scheme() != "https"
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.port() == Some(0)
    {
        return Err(invalid);
    }
    Ok(url)
}

fn normalize_hex64(value: &str) -> Option<String> {
    (value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| value.to_ascii_lowercase())
}

pub fn is_newer(candidate: &str, current: &str) -> Result<bool, &'static str> {
    let candidate = parse_version(candidate).ok_or(MANIFEST_VERSION)?;
    let current = parse_version(current).ok_or(MANIFEST_VERSION)?;
    Ok(candidate > current)
}

fn validate_release(mut release: Release) -> Result<Release, &'static str> {
    if release.schema != 1 {
        return Err(MANIFEST_SCHEMA);
    }
    if parse_version(&release.version).is_none() {
        return Err(MANIFEST_VERSION);
    }
    validate_https(&release.url, MANIFEST_URL)?;
    release.sha256 = normalize_hex64(&release.sha256).ok_or(MANIFEST_SHA)?;
    release.signer = normalize_hex64(&release.signer).ok_or(MANIFEST_SIGNER)?;
    if release.size == 0 || release.size > MAX_INSTALLER_BYTES {
        return Err(MANIFEST_SIZE);
    }
    if release.notes.chars().count() > NOTES_LIMIT
        || release
            .notes
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(MANIFEST_NOTES);
    }
    Ok(release)
}

pub fn parse_manifest(bytes: &[u8]) -> Result<Release, &'static str> {
    let release: Release = serde_json::from_slice(bytes).map_err(|_| MANIFEST_BAD)?;
    validate_release(release)
}

pub fn load_source() -> Result<String, &'static str> {
    let Some(bytes) = preferences::binary(KEY, SOURCE_LIMIT).map_err(|_| LOAD_SOURCE)? else {
        return Ok(String::new());
    };
    String::from_utf8(bytes)
        .map(|value| value.trim().to_owned())
        .map_err(|_| LOAD_SOURCE)
}

pub fn save_source(value: &str) -> Result<(), &'static str> {
    let trimmed = value.trim();
    if !trimmed.is_empty() {
        validate_https(trimmed, INVALID_SOURCE)?;
    }
    preferences::set_binary(KEY, trimmed.as_bytes())
        .then_some(())
        .ok_or(SAVE_SOURCE)
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

fn path_wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

struct Handle(*mut c_void);
impl Handle {
    fn new(pointer: *mut c_void) -> Result<Self, &'static str> {
        if pointer.is_null() {
            Err(CONNECT)
        } else {
            Ok(Self(pointer))
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

struct Response {
    request: Handle,
    _connection: Handle,
    _session: Handle,
}

impl Response {
    fn open(url: &Url, headers: &str) -> Result<Self, &'static str> {
        let session = Handle::new(unsafe {
            WinHttpOpen(
                w!("Highlighter-Native"),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                null(),
                null(),
                0,
            )
        })?;
        if unsafe { WinHttpSetTimeouts(session.0, 10_000, 15_000, 30_000, 30_000) } == 0 {
            return Err(CONNECT);
        }
        let host = wide(url.host_str().ok_or(CONNECT)?);
        let port = url.port_or_known_default().ok_or(CONNECT)?;
        let connection =
            Handle::new(unsafe { WinHttpConnect(session.0, host.as_ptr(), port, 0) })?;
        let path = if url.path().is_empty() { "/" } else { url.path() };
        let path = wide(path);
        let request = Handle::new(unsafe {
            WinHttpOpenRequest(
                connection.0,
                w!("GET"),
                path.as_ptr(),
                null(),
                null(),
                null(),
                WINHTTP_FLAG_ESCAPE_DISABLE | WINHTTP_FLAG_SECURE,
            )
        })?;
        let redirect = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
        if unsafe {
            WinHttpSetOption(
                request.0,
                WINHTTP_OPTION_REDIRECT_POLICY,
                (&redirect as *const u32).cast(),
                4,
            )
        } == 0
        {
            return Err(CONNECT);
        }
        let disable = WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION;
        if unsafe {
            WinHttpSetOption(
                request.0,
                WINHTTP_OPTION_DISABLE_FEATURE,
                (&disable as *const u32).cast(),
                4,
            )
        } == 0
        {
            return Err(CONNECT);
        }
        let headers = wide(headers);
        if unsafe {
            WinHttpSendRequest(
                request.0,
                headers.as_ptr(),
                (headers.len() - 1) as u32,
                null(),
                0,
                0,
                0,
            )
        } == 0
        {
            return Err(CONNECT);
        }
        if unsafe { WinHttpReceiveResponse(request.0, null_mut()) } == 0 {
            return Err(CONNECT);
        }
        Ok(Self {
            request,
            _connection: connection,
            _session: session,
        })
    }

    fn status(&self) -> Result<u32, &'static str> {
        let mut status = 0u32;
        let mut bytes = 4u32;
        if unsafe {
            WinHttpQueryHeaders(
                self.request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                (&mut status as *mut u32).cast(),
                &mut bytes,
                null_mut(),
            )
        } == 0
        {
            return Err(CONNECT);
        }
        Ok(status)
    }

    fn read(&self, buffer: &mut [u8]) -> Result<usize, ()> {
        let mut count = 0u32;
        if unsafe {
            WinHttpReadData(
                self.request.0,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut count,
            )
        } == 0
        {
            return Err(());
        }
        Ok(count as usize)
    }
}

pub fn check(source: &str) -> Result<Release, &'static str> {
    let url = validate_https(source, INVALID_SOURCE)?;
    let headers = format!(
        "User-Agent: Highlighter-Native/{}\r\nAccept: application/json\r\n",
        current_version()
    );
    let response = Response::open(&url, &headers)?;
    match response.status()? {
        200 => {}
        300..=399 => return Err(REDIRECT),
        _ => return Err(RESPONSE),
    }
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        match response.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => {
                if bytes.len() + n > MANIFEST_LIMIT {
                    return Err(MANIFEST_LARGE);
                }
                bytes.extend_from_slice(&buffer[..n]);
            }
            Err(()) => return Err(CONNECT),
        }
    }
    if bytes.is_empty() {
        return Err(MANIFEST_BAD);
    }
    parse_manifest(&bytes)
}

fn updates_dir() -> Result<PathBuf, &'static str> {
    let root = crate::settings::data_root().map_err(|_| "无法确定软件数据目录")?;
    let dir = root.join("updates");
    match fs::symlink_metadata(&dir) {
        Ok(meta) => {
            if meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
                Ok(dir)
            } else {
                Err(DOWNLOAD_DIR)
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            fs::create_dir(&dir).map_err(|_| DOWNLOAD_CREATE)?;
            let meta = fs::symlink_metadata(&dir).map_err(|_| DOWNLOAD_CREATE)?;
            if meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
                Ok(dir)
            } else {
                Err(DOWNLOAD_DIR)
            }
        }
        Err(_) => Err(DOWNLOAD_CREATE),
    }
}

fn installer_path(dir: &Path, release: &Release) -> Result<PathBuf, &'static str> {
    if parse_version(&release.version).is_none() {
        return Err(MANIFEST_VERSION);
    }
    Ok(dir.join(format!(
        "Highlighter-Native-Setup-{}-x64.exe",
        release.version
    )))
}

fn partial_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "update.exe".to_owned());
    path.with_file_name(format!("{name}.part"))
}

fn hex32(bytes: &[u8; 32]) -> String {
    let mut output = String::with_capacity(64);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(output, "{byte:02x}");
    }
    output
}

fn verify_authenticode(path: &Path, expected_signer: &str) -> Result<(), &'static str> {
    let path = path_wide(path);
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: path.as_ptr(),
        hFile: null_mut(),
        pgKnownSubject: null_mut(),
    };
    let mut data = WINTRUST_DATA {
        cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 {
            pFile: &mut file,
        },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_REVOCATION_CHECK_NONE
            | WTD_CACHE_ONLY_URL_RETRIEVAL
            | WTD_DISABLE_MD2_MD4,
        dwUIContext: WTD_UICONTEXT_INSTALL,
        ..Default::default()
    };
    let mut action: GUID = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    let status = unsafe { WinVerifyTrustEx(null_mut(), &mut action, &mut data) };
    let mut digest = None;
    if status == 0 && !data.hWVTStateData.is_null() {
        unsafe {
            let provider = WTHelperProvDataFromStateData(data.hWVTStateData);
            if !provider.is_null() {
                let signer = WTHelperGetProvSignerFromChain(provider, 0, 0, 0);
                if !signer.is_null() {
                    let cert = WTHelperGetProvCertFromChain(signer, 0);
                    if !cert.is_null() && !(*cert).pCert.is_null() {
                        let mut hash = [0u8; 32];
                        let mut len = 32u32;
                        if CertGetCertificateContextProperty(
                            (*cert).pCert,
                            CERT_SHA256_HASH_PROP_ID,
                            hash.as_mut_ptr().cast(),
                            &mut len,
                        ) != 0
                            && len == 32
                        {
                            digest = Some(hex32(&hash));
                        }
                    }
                }
            }
        }
    }
    if !data.hWVTStateData.is_null() {
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        unsafe {
            WinVerifyTrustEx(null_mut(), &mut action, &mut data);
        }
    }
    if status != 0 {
        return Err(TRUST_FAIL);
    }
    match digest {
        Some(ref digest) if digest == expected_signer => Ok(()),
        Some(_) => Err(TRUST_MISMATCH),
        None => Err(TRUST_FAIL),
    }
}

fn verify_file(path: &Path, release: &Release) -> Result<(), &'static str> {
    let meta = fs::symlink_metadata(path).map_err(|_| FILE_BAD)?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(FILE_BAD);
    }
    if meta.len() != release.size {
        return Err(SIZE_MISMATCH);
    }
    let mut file = File::open(path).map_err(|_| FILE_BAD)?;
    let mut hash = crate::sha256::Sha256::new()?;
    let mut buffer = [0u8; 65536];
    loop {
        let count = file.read(&mut buffer).map_err(|_| FILE_BAD)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count])?;
    }
    let digest = hex32(&hash.finish()?);
    if digest != release.sha256 {
        return Err(SHA_FAIL);
    }
    verify_authenticode(path, &release.signer)
}

fn validate_upgrade(release: Release) -> Result<Release, &'static str> {
    let release = validate_release(release)?;
    if !is_newer(&release.version, &current_version())? {
        return Err("此版本不高于当前版本，请重新检查更新");
    }
    Ok(release)
}

pub fn download(input: &Release) -> Result<PathBuf, &'static str> {
    let release = validate_upgrade(input.clone())?;
    let dir = updates_dir()?;
    let final_path = installer_path(&dir, &release)?;
    if final_path.is_file() && verify_file(&final_path, &release).is_ok() {
        return Ok(final_path);
    }
    if let Ok(meta) = fs::symlink_metadata(&final_path) {
        if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(DOWNLOAD_DIR);
        }
        fs::remove_file(&final_path).map_err(|_| DOWNLOAD_WRITE)?;
    }
    let part = partial_path(&final_path);
    let mut offset = match fs::symlink_metadata(&part) {
        Ok(meta) => {
            if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return Err(DOWNLOAD_DIR);
            }
            meta.len()
        }
        Err(_) => 0,
    };
    if offset > release.size {
        let _ = fs::remove_file(&part);
        offset = 0;
    }
    let url = validate_https(&release.url, MANIFEST_URL)?;
    for _attempt in 0..2 {
        if offset == release.size {
            break;
        }
        let mut headers = format!(
            "User-Agent: Highlighter-Native/{}\r\n",
            current_version()
        );
        if offset > 0 {
            headers.push_str(&format!("Range: bytes={offset}-\r\n"));
        }
        let response = match Response::open(&url, &headers) {
            Ok(response) => response,
            Err(_) => return Err(CONNECT),
        };
        let status = response.status()?;
        if status == 416 && offset > 0 {
            let _ = fs::remove_file(&part);
            offset = 0;
            continue;
        }
        let append = match status {
            200 => {
                offset = 0;
                false
            }
            206 => offset > 0,
            300..=399 => return Err(REDIRECT),
            _ => return Err(RESPONSE),
        };
        let mut file = if append {
            OpenOptions::new().append(true).open(&part)
        } else {
            OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .open(&part)
        }
        .map_err(|_| DOWNLOAD_WRITE)?;
        let mut written = if append { offset } else { 0 };
        let mut buffer = [0u8; 32768];
        loop {
            match response.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => {
                    if written + n as u64 > release.size {
                        drop(file);
                        let _ = fs::remove_file(&part);
                        return Err(SIZE_MISMATCH);
                    }
                    file.write_all(&buffer[..n]).map_err(|_| DOWNLOAD_WRITE)?;
                    written += n as u64;
                }
                Err(()) => {
                    let _ = file.flush();
                    return Err(DOWNLOAD_CONNECT);
                }
            }
        }
        file.flush().map_err(|_| DOWNLOAD_WRITE)?;
        drop(file);
        offset = written;
        if offset < release.size {
            return Err(DOWNLOAD_CONNECT);
        }
    }
    if offset != release.size {
        return Err(DOWNLOAD_CONNECT);
    }
    if let Err(error) = verify_file(&part, &release) {
        let _ = fs::remove_file(&part);
        return Err(error);
    }
    if fs::rename(&part, &final_path).is_err() {
        let _ = fs::remove_file(&final_path);
        fs::rename(&part, &final_path).map_err(|_| DOWNLOAD_WRITE)?;
    }
    Ok(final_path)
}

pub fn verify_installer(release: &Release, path: &Path) -> Result<(), &'static str> {
    let release = validate_upgrade(release.clone())?;
    let dir = updates_dir()?;
    let expected = installer_path(&dir, &release)?;
    if path != expected {
        return Err(FILE_BAD);
    }
    verify_file(path, &release)
}

pub(crate) fn verify_release(release: &Release) -> Result<PathBuf, &'static str> {
    let release = validate_upgrade(release.clone())?;
    let dir = updates_dir()?;
    let path = installer_path(&dir, &release)?;
    verify_file(&path, &release)?;
    Ok(path)
}

pub fn request_install(release: &Release) -> Result<(), &'static str> {
    let release = validate_upgrade(release.clone())?;
    let bytes = serde_json::to_vec(&release).map_err(|_| REQUEST_BAD)?;
    if bytes.is_empty() || bytes.len() > REQUEST_LIMIT {
        return Err(REQUEST_BAD);
    }
    let mut output = io::stdout().lock();
    output
        .write_all(&(SIGNAL | bytes.len() as u64).to_le_bytes())
        .and_then(|_| output.write_all(&bytes))
        .and_then(|_| output.flush())
        .map_err(|_| NOTIFY)
}

static PENDING: Mutex<Option<(u32, Instant, Release)>> = Mutex::new(None);

pub(crate) fn receive(
    pid: u32,
    size: usize,
    reader: &mut impl Read,
) -> io::Result<()> {
    if size == 0 || size > REQUEST_LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = vec![0u8; size];
    reader.read_exact(&mut bytes)?;
    let release: Release =
        serde_json::from_slice(&bytes).map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
    let release =
        validate_upgrade(release).map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
    let mut pending = PENDING
        .lock()
        .map_err(|_| io::Error::from(io::ErrorKind::Other))?;
    *pending = Some((pid, Instant::now(), release));
    Ok(())
}

pub(crate) fn take() -> Option<Release> {
    let mut pending = PENDING.lock().ok()?;
    let expired = pending.as_ref().is_some_and(|(pid, time, _)| {
        time.elapsed() >= Duration::from_secs(15) || !crate::home::owns(*pid)
    });
    if expired {
        pending.take();
        return None;
    }
    pending.take().map(|(_, _, release)| release)
}

pub(crate) fn launch_installer(path: &Path) -> bool {
    let path = path_wide(path);
    (unsafe {
        ShellExecuteW(
            null_mut(),
            w!("open"),
            path.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    }) as isize
        > 32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Release {
        Release {
            schema: 1,
            version: "0.9.4".into(),
            url: "https://example.com/Highlighter-Native-Setup-0.9.4-x64.exe".into(),
            sha256: "a".repeat(64),
            size: 1024,
            signer: "b".repeat(64),
            notes: "Security fixes".into(),
        }
    }

    #[test]
    fn manifest_requires_complete_https_and_signature_fields() {
        let valid = parse_manifest(&serde_json::to_vec(&sample()).unwrap()).unwrap();
        assert_eq!(valid.version, "0.9.4");
        assert_eq!(valid.sha256, "a".repeat(64));

        let mut bad = sample();
        bad.schema = 2;
        assert_eq!(parse_manifest(&serde_json::to_vec(&bad).unwrap()), Err(MANIFEST_SCHEMA));
        let mut bad = sample();
        bad.version = "0.9".into();
        assert_eq!(parse_manifest(&serde_json::to_vec(&bad).unwrap()), Err(MANIFEST_VERSION));
        let mut bad = sample();
        bad.url = "http://example.com/setup.exe".into();
        assert_eq!(parse_manifest(&serde_json::to_vec(&bad).unwrap()), Err(MANIFEST_URL));
        let mut bad = sample();
        bad.sha256 = "xyz".into();
        assert_eq!(parse_manifest(&serde_json::to_vec(&bad).unwrap()), Err(MANIFEST_SHA));
        let mut bad = sample();
        bad.signer = String::new();
        assert_eq!(parse_manifest(&serde_json::to_vec(&bad).unwrap()), Err(MANIFEST_SIGNER));
        let mut bad = sample();
        bad.size = MAX_INSTALLER_BYTES + 1;
        assert_eq!(parse_manifest(&serde_json::to_vec(&bad).unwrap()), Err(MANIFEST_SIZE));
        assert_eq!(parse_manifest(b"{"), Err(MANIFEST_BAD));
        assert_eq!(
            parse_manifest(br#"{"schema":1,"url":"https://example.com/a","sha256":"","size":1,"signer":""}"#),
            Err(MANIFEST_BAD)
        );
    }

    #[test]
    fn versions_compare_numerically() {
        assert_eq!(is_newer("0.10.0", "0.9.3"), Ok(true));
        assert_eq!(is_newer("0.9.3", "0.9.3"), Ok(false));
        assert_eq!(is_newer("0.9.2", "0.9.3"), Ok(false));
        assert_eq!(is_newer("1.0.0", "0.99.99"), Ok(true));
        assert_eq!(is_newer("next", "0.9.3"), Err(MANIFEST_VERSION));
    }

    #[test]
    fn legacy_patch_revisions_and_installed_build_are_distinct() {
        for (candidate, current, expected) in [
            ("0.9.4", "0.9.3.21", true),
            ("0.9.3.21", "0.9.4", false),
            ("0.9.4.1", "0.9.4", true),
            ("0.9.4", "0.9.4.1", false),
            ("0.9.4.00021", "0.9.4.21", false),
            ("0.9.4.22", "0.9.4.21", true),
            ("0.9.4.9", "0.9.4.10", false),
            ("0.9.5", "0.9.4.65535", true),
        ] {
            assert_eq!(is_newer(candidate, current), Ok(expected));
        }
        for bad in [
            "0.9.4.0",
            "0.9.4.",
            "0.9.4.65536",
            "0.9.4.000001",
            "0.9.4.1.1",
            "0.9.4.-1",
            "0.9.4.+1",
            "0.9.4.2 ",
            "0.9.4.beta",
            "0.9.4.3/1",
        ] {
            assert_eq!(is_newer(bad, "0.9.4"), Err(MANIFEST_VERSION));
        }
        let installed = current_version();
        assert_eq!(
            parse_version(&installed).unwrap()[3],
            u32::from(crate::build_id::current().revision)
        );
        let mut r = sample();
        r.version = installed;
        assert!(validate_upgrade(r.clone()).is_err());
        r.version = "0.1.1".into();
        assert!(validate_upgrade(r.clone()).is_err());
        r.version = "99.0.1.1".into();
        assert!(validate_upgrade(r).is_ok());
    }

    #[test]
    fn source_validation_rejects_credentials_query_fragment_and_http() {
        assert!(validate_https("https://example.com/update.json", INVALID_SOURCE).is_ok());
        for bad in [
            "http://example.com/update.json",
            "https://user:pass@example.com/update.json",
            "https://example.com/update.json?token=1",
            "https://example.com/update.json#frag",
            "https://example.com:0/update.json",
            "",
        ] {
            assert_eq!(validate_https(bad, INVALID_SOURCE), Err(INVALID_SOURCE), "{bad}");
        }
    }

    #[test]
    fn installer_paths_use_version_only_and_unsigned_files_fail_trust() {
        let release = sample();
        let path = installer_path(Path::new("updates"), &release).unwrap();
        assert_eq!(path, Path::new("updates/Highlighter-Native-Setup-0.9.4-x64.exe"));
        assert_eq!(
            partial_path(&path),
            Path::new("updates/Highlighter-Native-Setup-0.9.4-x64.exe.part")
        );
        let exe = std::env::current_exe().unwrap();
        assert_eq!(verify_authenticode(&exe, &release.signer), Err(TRUST_FAIL));
    }
}
