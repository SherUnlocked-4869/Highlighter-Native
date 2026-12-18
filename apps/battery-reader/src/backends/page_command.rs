//! Read-only CompX page/command Feature Report family (distinct from EEPROM16).
//! Lamzu/WLMouse protocol evidence and exceptions are listed in docs/PROTOCOLS.md.
use super::*;
use crate::device::{DpiStage, PollingRate};
use std::time::{Duration, Instant};

pub struct PageCommand;

fn control(i: &HidInterface) -> bool {
    matches!(i.vendor_id, 0x373e | 0x37b0 | 0x36a7)
        && i.usage_page >= 0xff00
        && i.feature_len == 65
        && !(i.vendor_id == 0x36a7 && i.product_id == 0xa887)
        && !(i.vendor_id == 0x37b0 && matches!(i.product_id, 2 | 4 | 8 | 10))
        && !(i.vendor_id == 0x373e && i.product_id & 0xf000 == 0xb000)
}
fn target_address(i: &HidInterface) -> u8 {
    if i.vendor_id == 0x373e && matches!(i.product_id, 0x006a | 0x0032 | 0x0054 | 0x0085) {
        0
    } else {
        2
    }
}
fn standard_layout(i: &HidInterface, paired: Option<(u16, u16)>) -> Option<u8> {
    // LunaFury uses a different DPI storage layout, despite sharing transport.
    let (vid, pid) = paired.unwrap_or((i.vendor_id, i.product_id));
    match (vid, pid) {
        (0x37b0, 7 | 13 | 14 | 9 | 15 | 16) => Some(6),
        (
            0x373e,
            0x001c..=0x001e
            | 0x006a
            | 0x006b
            | 0x0046
            | 0x0047
            | 0x0021
            | 0x0022
            | 0x003a
            | 0x003b
            | 0x0098
            | 0x0099,
        ) => Some(6),
        (0x373e, 0x0066 | 0x0067) => Some(5),
        (0x36a7, 0xa887) => None,
        (0x36a7, _) => Some(6),
        _ => None,
    }
}
fn candidate(i: &HidInterface) -> Target {
    let mut t = Target::new(BackendId::PageCommand, i, target_address(i));
    t.family = DeviceFamily::Mouse;
    if t.name.is_empty() {
        t.name = match i.vendor_id {
            0x36a7 => "WLMouse",
            0x37b0 => "Lamzu",
            _ => "CompX Mouse",
        }
        .into();
    }
    t
}
fn packet(target: u8, page: u8, command: u8, length: u8, args: &[u8]) -> [u8; 65] {
    let mut p = [0; 65];
    p[3] = target;
    p[4] = length;
    p[5] = page;
    p[6] = command;
    p[7..7 + args.len()].copy_from_slice(args);
    p
}
enum Reply {
    Pending,
    Unsupported,
    Data(Vec<u8>),
}
fn parse(r: &[u8], p: &[u8], minimum: usize) -> Option<Reply> {
    if r.len() != 65 || r[0] != 0 || r[5..7] != p[5..7] || r[4] > 58 {
        return None;
    }
    // Some firmware leaves target at zero in replies. A nonzero, different
    // target is invalid; requests are serialized on the exact control interface.
    if r[3] != 0 && r[3] != p[3] {
        return None;
    }
    match r[1] {
        0 | 0xa0 | 0xa3 => Some(Reply::Pending),
        0xa2 => Some(Reply::Unsupported),
        0xa1 if usize::from(r[4]) >= minimum => {
            Some(Reply::Data(r[7..7 + usize::from(r[4])].to_vec()))
        }
        _ => None,
    }
}
trait Channel {
    fn send(&mut self, p: &[u8]) -> bool;
    fn receive(&mut self, timeout: u32) -> Option<Vec<u8>>;
    fn pause(&self) {}
}
impl Channel for feature::FeatureChannel {
    fn send(&mut self, p: &[u8]) -> bool {
        self.send(p, 150).is_ok()
    }
    fn receive(&mut self, timeout: u32) -> Option<Vec<u8>> {
        self.receive(0, timeout).ok()
    }
    fn pause(&self) {
        std::thread::sleep(Duration::from_millis(30));
    }
}
struct Session<C> {
    channel: C,
    interface: HidInterface,
    address: u8,
}
impl<C: Channel> Session<C> {
    #[allow(clippy::too_many_arguments)]
    fn query(
        &mut self,
        target: u8,
        page: u8,
        command: u8,
        length: u8,
        args: &[u8],
        minimum: usize,
        profile: Option<u8>,
    ) -> Option<Vec<u8>> {
        let started = Instant::now();
        let p = packet(target, page, command, length, args);
        let mut outcome = trace::Outcome::NoReply;
        let mut result = None;
        if self.channel.send(&p) {
            for _ in 0..8 {
                self.channel.pause();
                let Some(left) = Duration::from_millis(800).checked_sub(started.elapsed()) else {
                    break;
                };
                let Some(r) = self.channel.receive(left.as_millis().clamp(1, 100) as u32) else {
                    continue;
                };
                match parse(&r, &p, minimum) {
                    Some(Reply::Data(data))
                        if profile.is_none_or(|profile| data.first() == Some(&profile)) =>
                    {
                        outcome = trace::Outcome::Ok;
                        result = Some(data);
                        break;
                    }
                    Some(Reply::Unsupported) => {
                        outcome = trace::Outcome::Rejected(0xa2);
                        break;
                    }
                    _ => {}
                }
            }
        }
        trace::record(
            &self.interface,
            BackendId::PageCommand,
            "query",
            u16::from(page),
            command,
            65,
            if result.is_some() { 65 } else { 0 },
            started,
            outcome,
        );
        result
    }
    fn profile(&mut self) -> Option<u8> {
        self.query(self.address, 0, 0x85, 1, &[], 1, None)?
            .first()
            .copied()
            .filter(|p| (1..=5).contains(p))
    }
    fn pairing(&mut self) -> Option<(u16, u16)> {
        let r = self.query(1, 0, 0x8b, 6, &[2], 6, None)?;
        let (vid, pid) = (
            u16::from_be_bytes([r[2], r[3]]),
            u16::from_be_bytes([r[4], r[5]]),
        );
        (matches!(vid, 0x373e | 0x37b0 | 0x36a7) && pid != 0 && pid != 65535).then_some((vid, pid))
    }

    fn read_with_detail(&mut self, target: &Target, detail: bool) -> Option<Snapshot> {
        let battery = self
            .query(self.address, 0, 0x83, 2, &[], 2, None)
            .and_then(|r| parse_battery(&r));
        let battery_at = battery.as_ref().map(|_| Instant::now());
        let shared =
            self.interface.vendor_id == 0x37b0 && matches!(self.interface.product_id, 1 | 3);
        let paired = if shared { self.pairing() } else { None };
        let layout = if shared && paired.is_none() {
            None
        } else {
            standard_layout(&self.interface, paired)
        };
        let mut dpi = Dpi::default();
        let mut rate = PollingRate::default();
        if let Some(max) = layout.filter(|_| detail) {
            if let Some(profile) = self.profile() {
                let stages = self
                    .query(self.address, 1, 0x81, 10, &[profile, max], 2, Some(profile))
                    .and_then(|r| parse_stages(&r, profile, max));
                let active = self
                    .query(self.address, 1, 0x82, 2, &[profile], 2, Some(profile))
                    .map(|r| r[1]);
                let current = self
                    .query(self.address, 1, 0x80, 2, &[profile], 2, Some(profile))
                    .and_then(|r| decode_rate(r[1]));
                // A profile switch during polling invalidates the collected settings,
                // while independent battery data remains valid.
                if self.profile() == Some(profile) {
                    rate.current = current;
                    if let (Some((stages, ys)), Some(active)) = (stages, active) {
                        if (1..=stages.len() as u8).contains(&active) {
                            let index = active - 1;
                            dpi.current = Some(stages[usize::from(index)].value);
                            dpi.current_y = ys.get(&index).copied();
                            dpi.stages = stages;
                            dpi.stage_y = ys;
                            dpi.active_stage = Some(index);
                            dpi.profile = Some(u16::from(profile));
                        }
                    }
                }
            }
        }
        if battery.is_none() && dpi.current.is_none() && rate.current.is_none() {
            return None;
        }
        let mut target = target.clone();
        target.key = target.unverified_key();
        target.verified_identity = false;
        if let Some((vid, pid)) = paired {
            target.key = crate::device::stable_key(&format!(
                "{}:{vid:04x}:{pid:04x}",
                candidate(&self.interface).key
            ));
            target.verified_identity = true;
            // Confirms the paired model only, not a unique unit; this adapter has no writes.
        }
        Some(Snapshot {
            target,
            battery,
            battery_unavailable: false,
            battery_at,
            dpi,
            polling_rate: rate,
            sensor_mode: Default::default(),
            connected: true,
        })
    }
}
fn parse_battery(r: &[u8]) -> Option<Battery> {
    if r.len() < 2 || r[1] > 100 {
        return None;
    }
    Some(Battery {
        estimated_percent: None,
        percent: Some(r[1]),
        charging: match r[0] {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        },
        voltage_mv: None,
        approximate: false,
        level: None,
    })
}
fn parse_stages(
    r: &[u8],
    profile: u8,
    max: u8,
) -> Option<(Vec<DpiStage>, std::collections::BTreeMap<u8, u16>)> {
    if r.len() < 2
        || r[0] != profile
        || !(1..=max).contains(&r[1])
        || r.len() < 2 + usize::from(r[1]) * 4
    {
        return None;
    }
    let mut stages = Vec::new();
    let mut ys = std::collections::BTreeMap::new();
    for (index, row) in r[2..2 + usize::from(r[1]) * 4]
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
    {
        let x = u16::from_be_bytes([row[0], row[1]]);
        let y = u16::from_be_bytes([row[2], row[3]]);
        if x == 0 || y == 0 || x == 65535 || y == 65535 {
            return None;
        }
        stages.push(DpiStage {
            index: index as u8,
            value: x,
        });
        ys.insert(index as u8, y);
    }
    Some((stages, ys))
}
fn decode_rate(raw: u8) -> Option<u16> {
    match raw {
        8 => Some(125),
        4 => Some(250),
        2 => Some(500),
        1 | 16 => Some(1000),
        32 => Some(2000),
        64 => Some(4000),
        128 => Some(8000),
        _ => None,
    }
}
impl DeviceBackend for PageCommand {
    fn discover(&self, _: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(interfaces
            .iter()
            .filter(|i| control(i))
            .map(candidate)
            .collect())
    }
    fn read(&self, _: &HidApi, target: &Target, detail: bool) -> Result<Snapshot, String> {
        if !control(target.hid()?) {
            return Err(crate::tr!("设备通信数据格式异常").into());
        }
        let lock = channel::lock(&target.hid()?.path);
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut s = Session {
            channel: feature::FeatureChannel::open(target.hid()?)?,
            interface: target.hid()?.clone(),
            address: target_address(target.hid()?),
        };
        s.read_with_detail(target, detail)
            .ok_or_else(|| crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").into())
    }
}
