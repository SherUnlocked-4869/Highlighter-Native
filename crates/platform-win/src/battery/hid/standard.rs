//! Generic Device Controls (0x06), Battery Strength (0x20). Ask only for
//! the report containing that usage. Never subscribe to keyboard input.
use super::*;
use windows_sys::Win32::Devices::Properties::DEVPKEY_Device_FriendlyName;

pub(super) struct Strength {
    cap: HIDP_VALUE_CAPS,
    ty: HIDP_REPORT_TYPE,
    len: u16,
}

pub(super) fn identify(i: &Interface) -> Option<Strength> {
    let c = &i.caps;
    if matches!(c.UsagePage, 0x84 | 0x85) {
        return None;
    }
    for (ty, len, count) in [
        (
            HidP_Feature,
            c.FeatureReportByteLength,
            c.NumberFeatureValueCaps,
        ),
        (HidP_Input, c.InputReportByteLength, c.NumberInputValueCaps),
    ] {
        if count == 0 || !(2..=1024).contains(&len) {
            continue;
        }
        let mut n = 1;
        let mut cap = HIDP_VALUE_CAPS::default();
        let status =
            unsafe { HidP_GetSpecificValueCaps(ty, 6, 0, 0x20, &mut cap, &mut n, i.descriptor.0) };
        if status == HIDP_STATUS_SUCCESS
            && n == 1
            && cap.ReportCount == 1
            && cap.IsAbsolute
            && cap.LogicalMin >= 0
            && cap.LogicalMax > cap.LogicalMin
            && cap.Units == 0
            && (1..=32).contains(&cap.BitSize)
        {
            return Some(Strength { cap, ty, len });
        }
    }
    None
}

impl Strength {
    pub(super) fn read(
        self,
        ch: &Channel,
        i: &Interface,
        name: String,
        instance: &str,
    ) -> Option<Device> {
        let c = self.cap;
        let report = ch.report(self.ty == HidP_Feature, c.ReportID, self.len.into())?;
        if report.len() != usize::from(self.len) {
            return None;
        }
        let mut raw = 0;
        let status = unsafe {
            HidP_GetUsageValue(
                self.ty,
                6,
                c.LinkCollection,
                0x20,
                &mut raw,
                i.descriptor.0,
                report.as_ptr(),
                report.len() as u32,
            )
        };
        if status != HIDP_STATUS_SUCCESS
            || !(c.LogicalMin as u32..=c.LogicalMax as u32).contains(&raw)
        {
            return None;
        }
        let span = (c.LogicalMax - c.LogicalMin) as u64;
        let value = u64::from(raw - c.LogicalMin as u32);
        let level = if span <= 10 {
            Level::Bars(value as u8, span as u8)
        } else if c.LogicalMin == 0 && span == 100 {
            Level::Percent(raw as u8)
        } else {
            Level::Estimated(((value * 100 + span / 2) / span) as u8)
        };
        let kind = match (i.caps.UsagePage, i.caps.Usage) {
            (1, 2) => Kind::Mouse,
            (1, 4 | 5) => Kind::Gamepad,
            (1, 6 | 7) => Kind::Keyboard,
            (0x0b, 5) => Kind::Headphones,
            _ => Kind::Peripheral,
        };
        let name = if name.is_empty() {
            pnp::text(pnp::locate(instance)?, DEVPKEY_Device_FriendlyName)?
        } else {
            name
        };
        Some(Device {
            name,
            kind,
            level,
            container: None,
        })
    }
}
