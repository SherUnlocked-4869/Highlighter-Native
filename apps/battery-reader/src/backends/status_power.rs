//! HECATE 35BB:D3FB and Pulsar 3554:F508 share the 17-byte STATUS/POWER
//! exchange. Device names and the meaning of byte 7 are receiver-specific.
use super::*;
use crate::hid::HidDevice;
use std::{
    sync::TryLockError,
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
pub(super) enum Receiver {
    HecateWireless,
    Pulsar,
}

const LENGTH: u16 = 17;
const REPORT_ID: u8 = 8;
const STATUS: u8 = 3;
const POWER: u8 = 4;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn checksum(frame: &[u8]) -> u8 {
    frame
        .iter()
        .fold(0x55u8, |sum, byte| sum.wrapping_sub(*byte))
}

fn request(command: u8) -> Option<[u8; LENGTH as usize]> {
    if !matches!(command, STATUS | POWER) {
        return None;
    }
    let mut packet = [0; LENGTH as usize];
    packet[0] = REPORT_ID;
    packet[1] = command;
    packet[16] = checksum(&packet[..16]);
    Some(packet)
}

fn matches_reply(packet: &[u8], response: &[u8]) -> bool {
    packet.len() == usize::from(LENGTH)
        && response.len() == usize::from(LENGTH)
        && response[0] == REPORT_ID
        && response[1] == packet[1]
        && response != packet
        && response[16] == checksum(&response[..16])
        && match response[1] {
            STATUS => response[6] <= 1,
            POWER => response[6] <= 100,
            _ => false,
        }
}

impl Receiver {
    fn backend(self) -> BackendId {
        match self {
            Self::HecateWireless => BackendId::HecateWireless,
            Self::Pulsar => BackendId::Pulsar,
        }
    }

    fn management(self, i: &HidInterface) -> bool {
        let usb = match self {
            Self::HecateWireless => (0x35bb, 0xd3fb),
            Self::Pulsar => (0x3554, 0xf508),
        };
        (i.vendor_id, i.product_id) == usb && i.usage_page == 0xff02 && i.usage == 2
    }

    fn control(self, i: &HidInterface) -> bool {
        self.management(i)
            && i.input_len == LENGTH
            && i.output_len == LENGTH
            && i.path.to_ascii_lowercase().contains("&mi_01&col05#")
    }

    fn candidates(self, interfaces: &[HidInterface]) -> Vec<&HidInterface> {
        channel::unique_controls(
            interfaces,
            |i| self.control(i),
            |i| self.management(i),
            channel::collection_group,
        )
    }

    fn proven(self, api: &HidApi, i: &HidInterface) -> bool {
        self.control(i)
            && descriptor::Descriptor::open(api, i)
                .is_some_and(|d| d.only_input_output_report(i, REPORT_ID, LENGTH))
    }

    fn target(self, i: &HidInterface) -> Target {
        let mut target = Target::new(self.backend(), i, 0);
        target.name = match (self, i.product.trim()) {
            (_, "") => self.backend().name().into(),
            (Self::HecateWireless, product) => product.into(),
            (Self::Pulsar, product) => format!("Pulsar {product}"),
        };
        target.family = DeviceFamily::Mouse;
        target
    }

    fn battery(self, response: &[u8]) -> Option<Battery> {
        if !matches_reply(&request(POWER)?, response) {
            return None;
        }
        let voltage = u16::from_be_bytes([response[8], response[9]]);
        let mut battery = Battery::reported(response[6]);
        battery.voltage_mv = (!matches!(voltage, 0 | u16::MAX)).then_some(voltage);
        battery.charging = match (self, response[7]) {
            (Self::Pulsar, 0) => Some(false),
            (Self::Pulsar, 1) => Some(true),
            _ => None,
        };
        Some(battery)
    }

    fn query(self, i: &HidInterface) -> Result<Snapshot, String> {
        let mut device = HidDevice::open(i)?;
        if !device.writable || device.input_len() != LENGTH || device.output_len() != LENGTH {
            return Err(UNAVAILABLE.into());
        }
        let deadline = Instant::now() + Duration::from_millis(3200);
        let mut query = |command| -> Result<Vec<u8>, String> {
            let packet = request(command).ok_or(UNAVAILABLE)?;
            let timeout = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .min(1200) as u32;
            if timeout == 0 {
                return Err(UNAVAILABLE.into());
            }
            device
                .transact(&packet, timeout, |response| {
                    matches_reply(&packet, response)
                })
                .filter(|response| matches_reply(&packet, response) && Instant::now() < deadline)
                .ok_or_else(|| UNAVAILABLE.into())
        };
        let offline = || Snapshot {
            target: self.target(i),
            battery: None,
            battery_at: None,
            connected: false,
            battery_unavailable: true,
        };
        if query(STATUS)?[6] == 0 {
            return Ok(offline());
        }
        let power = self.battery(&query(POWER)?).ok_or(UNAVAILABLE)?;
        let measured = Instant::now();
        if query(STATUS)?[6] == 0 {
            return Ok(offline());
        }
        Ok(Snapshot::measured(self.target(i), power, measured))
    }
}

impl DeviceBackend for Receiver {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(channel::discover(
            api,
            self.candidates(interfaces),
            |api, i| self.proven(api, i),
            |i| self.target(i),
        ))
    }

    fn read(&self, api: &HidApi, original: &Target) -> Result<Snapshot, String> {
        if original.backend != self.backend()
            || original.address != 0
            || !self.control(&original.interface)
            || original.key != self.target(&original.interface).key
        {
            return Err(UNAVAILABLE.into());
        }
        let interfaces = enumeration::scan(api)?.interfaces;
        let interface = self
            .candidates(&interfaces)
            .into_iter()
            .find(|i| i.path.eq_ignore_ascii_case(&original.interface.path))
            .ok_or(UNAVAILABLE)?;
        let lock = channel::lock(&channel::collection_group(interface));
        let _guard = match lock.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return Err(UNAVAILABLE.into()),
        };
        if !self.proven(api, interface) {
            return Err(UNAVAILABLE.into());
        }
        let snapshot = self.query(interface)?;
        if !self.proven(api, interface) {
            return Err(UNAVAILABLE.into());
        }
        Ok(snapshot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn power_requires_valid_reply_and_charging_is_pulsar_only() {
        let mut reply = request(POWER).unwrap();
        assert!(Receiver::Pulsar.battery(&reply).is_none());
        reply[6] = 71;
        reply[7] = 1;
        reply[16] = checksum(&reply[..16]);
        let hecate = Receiver::HecateWireless.battery(&reply).unwrap();
        assert_eq!((hecate.percent, hecate.charging), (Some(71), None));
        assert_eq!(
            Receiver::Pulsar.battery(&reply).unwrap().charging,
            Some(true)
        );
        reply[16] ^= 1;
        assert!(Receiver::HecateWireless.battery(&reply).is_none());
    }
}
