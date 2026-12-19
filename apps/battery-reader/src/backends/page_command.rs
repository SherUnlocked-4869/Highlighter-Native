//! Read-only CompX page/command Feature Report family (distinct from EEPROM16).
//! Lamzu/WLMouse protocol evidence and exceptions are listed in docs/PROTOCOLS.md.
use super::*;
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
    ) -> Option<Vec<u8>> {
        let started = Instant::now();
        let p = packet(target, page, command, length, args);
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
                    Some(Reply::Data(data)) => {
                        result = Some(data);
                        break;
                    }
                    Some(Reply::Unsupported) => {
                        break;
                    }
                    _ => {}
                }
            }
        }
        result
    }
    fn pairing(&mut self) -> Option<(u16, u16)> {
        let r = self.query(1, 0, 0x8b, 6, &[2], 6)?;
        let (vid, pid) = (
            u16::from_be_bytes([r[2], r[3]]),
            u16::from_be_bytes([r[4], r[5]]),
        );
        (matches!(vid, 0x373e | 0x37b0 | 0x36a7) && pid != 0 && pid != 65535).then_some((vid, pid))
    }

    fn read_snapshot(&mut self, target: &Target) -> Option<Snapshot> {
        let battery = self
            .query(self.address, 0, 0x83, 2, &[], 2)
            .and_then(|r| parse_battery(&r));
        let battery_at = Instant::now();
        let shared =
            self.interface.vendor_id == 0x37b0 && matches!(self.interface.product_id, 1 | 3);
        let paired = if shared { self.pairing() } else { None };
        let battery = battery?;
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
        Some(Snapshot::measured(target, battery, battery_at))
    }
}
fn parse_battery(r: &[u8]) -> Option<Battery> {
    if r.len() < 2 || r[1] > 100 {
        return None;
    }
    Some(Battery::reading(
        Some(r[1]),
        match r[0] {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        },
    ))
}
impl DeviceBackend for PageCommand {
    fn discover(&self, _: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(interfaces
            .iter()
            .filter(|i| control(i))
            .map(candidate)
            .collect())
    }
    fn read(&self, _: &HidApi, target: &Target) -> Result<Snapshot, String> {
        if !control(&target.interface) {
            return Err(crate::tr!("设备通信数据格式异常").into());
        }
        let lock = channel::lock(&target.interface.path);
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut s = Session {
            channel: feature::FeatureChannel::open(&target.interface)?,
            interface: target.interface.clone(),
            address: target_address(&target.interface),
        };
        s.read_snapshot(target)
            .ok_or_else(|| crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").into())
    }
}
