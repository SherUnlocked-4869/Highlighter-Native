//! nRF54L profile-scoped DPI tables and polling rate. Register reads do not replace battery telemetry.
use super::{channel, feature::FeatureChannel, rapoo, trace, BackendId, Dpi, Target};
use crate::{
    device::{DpiStage, PollingRate, StageContext},
    hid::HidInterface,
    win32::HidApi,
};
use std::time::{Duration, Instant};

const LENGTH: usize = 33;
const PROFILE: u32 = 0x010c;
const RATE: u32 = 640;
const X: u32 = 648;
const ENABLE_GEAR: u32 = 662;
const Y: u32 = 712;
const ACTIVE: u32 = 664;
const BASE: u32 = 1536;
const STRIDE: u32 = 1024;
const SLOTS: usize = 7;
const TRANSACTION_TIMEOUT: Duration = Duration::from_secs(8);
const RETAIL_RATES: [(u8, u16); 7] = [
    (8, 125),
    (4, 250),
    (2, 500),
    (1, 1000),
    (132, 2000),
    (130, 4000),
    (129, 8000),
];
const CYBERCAFE_RATES: [(u8, u16); 4] = [(1, 1000), (132, 2000), (130, 4000), (129, 8000)];

fn rate_table(product_id: u16) -> &'static [(u8, u16)] {
    if rapoo::is_cybercafe(product_id) {
        &CYBERCAFE_RATES
    } else {
        &RETAIL_RATES
    }
}

fn max_dpi(product_id: u16) -> u16 {
    let Some(name) = rapoo::model(product_id) else {
        return 26_000;
    };
    if !name.contains("ESM")
        && (name.contains("MAX") || name.contains("V2") || name.contains("MASTER"))
    {
        45_000
    } else {
        26_000
    }
}

fn dpi_options(product_id: u16) -> Vec<u16> {
    (50..=max_dpi(product_id)).step_by(50).collect()
}

fn address(profile: u8, offset: u32) -> u32 {
    BASE + u32::from(profile) * STRIDE + offset
}

fn endpoints<'a>(
    status: &HidInterface,
    interfaces: &'a [HidInterface],
) -> Option<(&'a HidInterface, &'a HidInterface)> {
    let group = channel::collection_group(status);
    // Unstructured paths cannot establish that separate collections belong to one receiver.
    if !group.contains('#') {
        return None;
    }
    let siblings: Vec<_> = interfaces
        .iter()
        .filter(|i| {
            i.vendor_id == status.vendor_id
                && i.product_id == status.product_id
                && i.usage_page == 0xff00
                && channel::collection_group(i) == group
        })
        .collect();
    let outputs: Vec<_> = siblings
        .iter()
        .copied()
        .filter(|i| i.usage == 0x0e && i.output_len == LENGTH as u16)
        .collect();
    let features: Vec<_> = siblings
        .iter()
        .copied()
        .filter(|i| i.usage == 0x0f && i.feature_len == LENGTH as u16)
        .collect();
    (outputs.len() == 1 && features.len() == 1).then(|| (outputs[0], features[0]))
}

fn packet(mode: u8, command: u8, address: u32, count: usize, data: &[u8]) -> Option<[u8; LENGTH]> {
    if !matches!(mode, 0xa5 | 0xff)
        || !(1..=25).contains(&count)
        || !matches!(command, 0xa4 | 0xa5)
        || (command == 0xa5 && data.len() != count)
    {
        return None;
    }
    let mut p = [0; LENGTH];
    p[0] = 6;
    p[1] = mode;
    p[2] = command;
    p[3] = count as u8;
    p[4..8].copy_from_slice(&address.to_le_bytes());
    if command == 0xa5 {
        p[8..8 + count].copy_from_slice(data);
    }
    Some(p)
}

#[derive(Debug, PartialEq, Eq)]
enum Reply<'a> {
    Busy,
    Data(&'a [u8]),
    Rejected,
}

#[derive(Debug)]
enum QueryError {
    NotSent(&'static str),
    Rejected,
    Unconfirmed(String),
}

impl From<QueryError> for String {
    fn from(error: QueryError) -> Self {
        match error {
            QueryError::NotSent(message) => message.into(),
            QueryError::Rejected => "设备暂未接受此次配置请求".into(),
            QueryError::Unconfirmed(message) => message,
        }
    }
}

fn reply(frame: &[u8], count: usize) -> Option<Reply<'_>> {
    if frame.len() > LENGTH || !(1..=25).contains(&count) {
        return None;
    }
    let data = if frame.first() == Some(&8) {
        frame.get(1..)?
    } else {
        frame
    };
    match data.first()? {
        2 => Some(Reply::Busy),
        1 => Some(Reply::Data(data.get(4..4 + count)?)),
        0 => Some(Reply::Rejected),
        _ => None,
    }
}

trait Channel {
    fn send(&mut self, packet: &[u8]) -> Result<(), String>;
    fn receive(&mut self) -> Result<Vec<u8>, String>;
    fn pause(&self) {}
}
struct Transport {
    output: FeatureChannel,
    feature: FeatureChannel,
}
impl Channel for Transport {
    fn send(&mut self, p: &[u8]) -> Result<(), String> {
        self.output.send_output(p, 120)
    }
    fn receive(&mut self) -> Result<Vec<u8>, String> {
        self.feature.receive_raw(8, 120)
    }
    fn pause(&self) {
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Config {
    profile: u8,
    x: Vec<u8>,
    y: Vec<u8>,
    rate: u8,
}

struct RegisterChange {
    offset: u32,
    before: Vec<u8>,
    after: Vec<u8>,
}

impl Config {
    fn decode(profile: u8, x: Vec<u8>, y: Vec<u8>, rate: u8) -> Result<Self, String> {
        if profile > 7 || x.len() != 17 || y.len() != 14 || x[14] >= SLOTS as u8 || x[16] > x[14] {
            return Err("读取到的设备 DPI 配置异常，请刷新重试".into());
        }
        for index in 0..=usize::from(x[14]) {
            if !(50..u16::MAX).contains(&Self::axis(&x, index))
                || !(50..u16::MAX).contains(&Self::axis(&y, index))
            {
                return Err("读取到的设备 DPI 配置异常，请刷新重试".into());
            }
        }
        Ok(Self {
            profile,
            x,
            y,
            rate,
        })
    }
    fn axis(bytes: &[u8], index: usize) -> u16 {
        u16::from_le_bytes([bytes[index * 2], bytes[index * 2 + 1]])
    }
    fn active(&self) -> u8 {
        self.x[16]
    }
    fn token(&self) -> u64 {
        let mut h = 0xcbf29ce484222325u64;
        for v in std::iter::once(&self.profile).chain(&self.x).chain(&self.y) {
            h = (h ^ u64::from(*v)).wrapping_mul(0x100000001b3);
        }
        h
    }
    fn matches_status(&self, status: &Dpi) -> bool {
        let i = usize::from(self.active());
        status.profile == Some(u16::from(self.profile))
            && status.active_stage == Some(self.active())
            && status.current == Some(Self::axis(&self.x, i))
            && status.current_y == Some(Self::axis(&self.y, i))
    }
    fn dpi(&self, status: &Dpi, product_id: u16) -> Dpi {
        let matched = self.matches_status(status);
        let mut dpi = Dpi {
            current: status.current,
            current_y: status.current_y,
            values: dpi_options(product_id),
            profile: Some(u16::from(self.profile)),
            active_stage: matched.then_some(self.active()),
            configuration_token: Some(self.token()),
            stage_writable: matched,
            stage_editable: matched,
            max_stages: if matched { SLOTS as u8 } else { 0 },
            ..Default::default()
        };
        for i in 0..=self.x[14] {
            dpi.stages.push(DpiStage {
                index: i,
                value: Self::axis(&self.x, usize::from(i)),
            });
            dpi.stage_y.insert(i, Self::axis(&self.y, usize::from(i)));
        }
        dpi
    }
    fn polling_rate(&self, status: &Dpi, product_id: u16) -> PollingRate {
        let table = rate_table(product_id);
        let current = table
            .iter()
            .find(|&&(raw, _)| raw == self.rate)
            .map(|&(_, hz)| hz);
        let values = if current.is_some() {
            table.iter().map(|&(_, hz)| hz).collect()
        } else {
            Vec::new()
        };
        PollingRate {
            current,
            values,
            writable: current.is_some() && self.matches_status(status),
            ..Default::default()
        }
    }
}

struct Session<C> {
    channel: C,
    interface: HidInterface,
    mode: u8,
    deadline: Instant,
}
impl<C: Channel> Session<C> {
    fn new(channel: C, interface: &HidInterface) -> Self {
        // The official paired PID catalog distinguishes wired 4xxx from receiver 1xxx.
        Self {
            channel,
            interface: interface.clone(),
            mode: if interface.product_id >= 0x4000 {
                0xff
            } else {
                0xa5
            },
            deadline: Instant::now() + Duration::from_secs(2),
        }
    }
    fn query(
        &mut self,
        command: u8,
        address: u32,
        count: usize,
        data: &[u8],
    ) -> Result<Vec<u8>, QueryError> {
        let started = Instant::now();
        let result = (|| {
            if started >= self.deadline {
                return Err(QueryError::NotSent("等待设备配置响应超时，请唤醒后重试"));
            }
            let p = packet(self.mode, command, address, count, data)
                .ok_or(QueryError::NotSent("读取到的设备 DPI 配置异常，请刷新重试"))?;
            self.channel.send(&p).map_err(QueryError::Unconfirmed)?;
            // Never resend a write when its acknowledgement is lost.
            for _ in 0..5 {
                if Instant::now() >= self.deadline {
                    break;
                }
                self.channel.pause();
                let Ok(frame) = self.channel.receive() else {
                    continue;
                };
                match reply(&frame, count) {
                    Some(Reply::Data(data)) => return Ok(data.to_vec()),
                    Some(Reply::Rejected) => return Err(QueryError::Rejected),
                    _ => {}
                }
            }
            Err(QueryError::Unconfirmed(
                "暂未获取到设备配置响应，请重试".into(),
            ))
        })();
        trace::record(
            &self.interface,
            BackendId::Rapoo,
            if command == 0xa4 {
                "read-register"
            } else {
                "set-stage"
            },
            address as u16,
            command,
            LENGTH,
            if result.is_ok() { LENGTH } else { 0 },
            started,
            match &result {
                Ok(_) => trace::Outcome::Ok,
                Err(QueryError::Rejected) => trace::Outcome::Rejected(0),
                Err(_) => trace::Outcome::NoReply,
            },
        );
        result
    }
    fn read(&mut self, address: u32, count: usize) -> Result<Vec<u8>, String> {
        self.query(0xa4, address, count, &[]).map_err(String::from)
    }
    fn profile(&mut self) -> Result<u8, String> {
        let p = self.read(PROFILE, 1)?[0];
        if p > 7 {
            Err("读取到的设备 DPI 配置异常，请刷新重试".into())
        } else {
            Ok(p)
        }
    }
    fn config(&mut self) -> Result<Config, String> {
        let profile = self.profile()?;
        let rate = self.read(address(profile, RATE), 1)?[0];
        let x = self.read(address(profile, X), 17)?;
        let y = self.read(address(profile, Y), 14)?;
        if self.profile()? != profile {
            return Err("设备配置已变化，请刷新后重试".into());
        }
        // The documented ACK has no confirmed transaction/address echo. Repeat
        // independent tables in reverse order and cross-check live telemetry.
        if self.read(address(profile, Y), 14)? != y
            || self.read(address(profile, X), 17)? != x
            || self.read(address(profile, RATE), 1)?[0] != rate
            || self.profile()? != profile
        {
            return Err("设备配置已变化，请刷新后重试".into());
        }
        Config::decode(profile, x, y, rate)
    }
}

fn open(target: &Target, interfaces: &[HidInterface]) -> Result<Session<Transport>, String> {
    let (output, feature) =
        endpoints(target.hid()?, interfaces).ok_or("暂未找到设备配置通道，请检查连接后重试")?;
    Ok(Session::new(
        Transport {
            output: FeatureChannel::open_output(output)?,
            feature: FeatureChannel::open(feature)?,
        },
        target.hid()?,
    ))
}

pub(super) fn read(
    api: &HidApi,
    target: &Target,
    status: &Dpi,
) -> Result<(Dpi, PollingRate), String> {
    let interfaces = super::enumeration::scan(api)?.interfaces;
    let pid = target.hid()?.product_id;
    let key = channel::collection_group(target.hid()?);
    let lock = channel::lock(&key);
    let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    let config = open(target, &interfaces)?.config()?;
    // 遥测状态未与 EEPROM 对齐时仍返回只读档位与回报率，避免整页退化为空白状态页。
    Ok((config.dpi(status, pid), config.polling_rate(status, pid)))
}
