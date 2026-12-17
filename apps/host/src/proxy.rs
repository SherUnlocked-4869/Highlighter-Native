//! Opt-in Index-Translate bridge. Only the host owns a socket. The settings
//! window can close or be reclaimed without stopping an active listener.
//! Protocol based on bilibili/Index-Translate (Apache-2.0), call_api.py at
//! 9aff74ca50c60873916f99269b10cd0d79237b4a. Independent Rust implementation.
use crate::preferences;
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Write},
    sync::{
        Mutex,
        atomic::{AtomicU32, Ordering},
        mpsc,
    },
    time::Duration,
};
use url::Url;

mod listener;
mod request;
mod upstream;

const KEY: &str = "TranslationBridgeV1";
const CLOUD: &str = "https://index-translate.bilibili.com/v1";
pub const MODEL: &str = "Index-Translate-35B-A3B";
pub const CHANGED: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 131;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Config {
    pub auto_start: bool,
    pub lan: bool,
    pub port: u16,
    pub api_base: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            auto_start: false,
            lan: false,
            port: 8080,
            api_base: String::new(),
        }
    }
}

impl Config {
    pub fn load() -> Result<Self, &'static str> {
        Ok(Self::stored()?.unwrap_or_default())
    }

    fn stored() -> Result<Option<Self>, &'static str> {
        const BAD: &str = "无法读取翻译服务配置，未启动代理";
        match preferences::binary(KEY, 16384).map_err(|_| BAD)? {
            None => Ok(None),
            Some(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|_| BAD),
        }
    }

    fn upstream(&self, bound_port: Option<u16>) -> Result<Url, &'static str> {
        if self.port == 0 {
            return Err("端口范围为 1 到 65535");
        }
        let base = if self.api_base.is_empty() {
            CLOUD
        } else {
            &self.api_base
        };
        let url = crate::ai::endpoint(base)
            .map_err(|_| "请使用不含密钥、参数或片段的 HTTPS 地址，HTTP 仅限本机")?;
        if (crate::ai::local(&url) || url.host_str() == Some("0.0.0.0"))
            && url
                .port_or_known_default()
                .is_some_and(|p| p == self.port || Some(p) == bound_port)
        {
            return Err("上游 API 不能指向代理自身");
        }
        Ok(url)
    }

    pub fn save(&self, bound_port: Option<u16>) -> Result<(), &'static str> {
        self.upstream(bound_port)?;
        let bytes = serde_json::to_vec(self).map_err(|_| "翻译服务配置无效")?;
        if bytes.len() > 16384 {
            return Err("翻译服务配置过长");
        }
        preferences::set_binary(KEY, &bytes)
            .then_some(())
            .ok_or("翻译服务配置保存失败")
    }

    // Persist defaults on first manual start. While running, a missing
    // setting must never silently route a custom endpoint back to the cloud.
    fn for_start() -> Result<Self, &'static str> {
        if let Some(config) = Self::stored()? {
            return Ok(config);
        }
        let config = Self::default();
        config.save(None)?;
        Ok(config)
    }

    pub fn endpoint(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }
}

#[derive(Clone, Copy)]
#[repr(u8)]
pub enum Action {
    Status = 1,
    Start,
    Stop,
    Toggle,
}

#[derive(Clone, Copy, Debug)]
pub enum Status {
    Idle,
    Running { port: u16, lan: bool },
    Error(&'static str),
}

impl Status {
    pub fn running(self) -> bool {
        matches!(self, Self::Running { .. })
    }
}

const OCCUPIED: &str = "端口已被占用，请更换端口并同步修改沉浸式翻译的接口地址";
const FAILED: &str = "无法监听，请检查端口和监听地址";
const INVALID: &str = "翻译服务配置无效，请检查上游 API 地址与端口";
const OFFLINE: &str = "未收到代理状态，请重新打开系统与数据页";

struct Controller {
    client: u32,
    server: Option<listener::Server>,
    error: Option<&'static str>,
}

impl Controller {
    fn start(&mut self, config: Config) {
        let result = config
            .upstream(None)
            .map_err(|_| INVALID)
            .and_then(|_| listener::Server::bind(&config));
        match result {
            Ok(server) => {
                self.server = Some(server);
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
    }

    fn command(&mut self, action: u8) -> Status {
        if self.server.as_ref().is_some_and(|s| s.finished()) {
            self.server.take();
            self.error = Some(FAILED);
        }
        let toggle = action == Action::Toggle as u8;
        if action == Action::Stop as u8 || (toggle && self.server.is_some()) {
            self.server.take();
            self.error = None;
        } else if (action == Action::Start as u8 || toggle) && self.server.is_none() {
            match Config::for_start() {
                Ok(config) => self.start(config),
                Err(_) => self.error = Some(INVALID),
            }
        }
        match &self.server {
            Some(server) => server.status(),
            None => self.error.map_or(Status::Idle, Status::Error),
        }
    }
}

static HOST: Mutex<Controller> = Mutex::new(Controller {
    client: 0,
    server: None,
    error: None,
});

pub(crate) fn startup() {
    if let Ok(mut host) = HOST.lock() {
        match Config::load() {
            Ok(config) if config.auto_start => host.start(config),
            Err(_) => host.error = Some(INVALID),
            _ => {}
        }
    }
}

pub(crate) fn attach(pid: u32) {
    if let Ok(mut host) = HOST.lock() {
        host.client = pid;
    }
}

pub(crate) fn shutdown() {
    if let Ok(mut host) = HOST.lock() {
        host.client = 0;
        host.server.take();
    }
}

pub(crate) fn status() -> Status {
    HOST.lock()
        .map(|mut host| host.command(Action::Status as u8))
        .unwrap_or(Status::Error(FAILED))
}

pub(crate) fn from_host(action: Action) {
    if let Ok(mut host) = HOST.lock() {
        host.command(action as u8);
    }
    crate::home::notify_proxy();
}

// Commands and replies travel only over the private child pipes. A window
// message cannot start a listener or opt the user into LAN access.
pub(crate) const SIGNAL: u64 = 0xffff_fffd_0000_0000;
pub(crate) fn receive(pid: u32, command: u32) -> [u8; 8] {
    let result = HOST
        .lock()
        .ok()
        .filter(|host| pid != 0 && host.client == pid)
        .map(|mut host| host.command(command as u8));
    let (code, port) = match result {
        Some(Status::Idle) => (1, 0),
        Some(Status::Running { port, lan }) => (if lan { 3 } else { 2 }, port),
        Some(Status::Error(message)) if message == OCCUPIED => (4, 0),
        Some(Status::Error(message)) if message == INVALID => (5, 0),
        Some(Status::Error(_)) => (6, 0),
        None => (0, 0),
    };
    let mut frame = [b'P', code, 0, 0, 0, 0, 0, 0];
    frame[2..4].copy_from_slice(&port.to_le_bytes());
    frame[4..].copy_from_slice(&command.to_le_bytes());
    frame
}

static NEXT: AtomicU32 = AtomicU32::new(1);
static REPLY: Mutex<Option<(u32, mpsc::SyncSender<Status>)>> = Mutex::new(None);

/// The UI calls this on its background executor. Opening the page only asks
/// the controller for its current state. No network request or timer poll.
pub fn control(action: Action) -> Status {
    let (tx, rx) = mpsc::sync_channel(1);
    let id = (NEXT.fetch_add(1, Ordering::Relaxed) << 8) | action as u32;
    let Ok(mut pending) = REPLY.lock() else {
        return Status::Error(OFFLINE);
    };
    if pending.is_some() {
        return Status::Error("代理正在切换，请稍后再试");
    }
    *pending = Some((id, tx));
    drop(pending);
    let result = {
        let mut out = io::stdout().lock();
        out.write_all(&(SIGNAL | u64::from(id)).to_le_bytes())
            .and_then(|_| out.flush())
    };
    if result.is_ok()
        && let Ok(status) = rx.recv_timeout(Duration::from_secs(3))
    {
        return status;
    }
    if let Ok(mut pending) = REPLY.lock() {
        pending.take_if(|(key, _)| *key == id);
    }
    Status::Error(OFFLINE)
}

pub fn reply(code: u8, data: [u8; 6]) {
    let port = u16::from_le_bytes([data[0], data[1]]);
    let id = u32::from_le_bytes([data[2], data[3], data[4], data[5]]);
    let status = match code {
        1 => Status::Idle,
        2 | 3 if port != 0 => Status::Running {
            port,
            lan: code == 3,
        },
        4 => Status::Error(OCCUPIED),
        5 => Status::Error(INVALID),
        6 => Status::Error(FAILED),
        _ => Status::Error(OFFLINE),
    };
    if let Ok(mut slot) = REPLY.lock()
        && let Some((_, send)) = slot.take_if(|(key, _)| *key == id)
    {
        let _ = send.try_send(status);
    }
}
