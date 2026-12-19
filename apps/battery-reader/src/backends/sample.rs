//! Common fields for a reported percentage or charging state. Coarse estimates,
//! missing-battery evidence and disconnected snapshots stay protocol-specific.
use super::{Battery, Snapshot, Target};
use std::time::Instant;

impl Battery {
    pub(super) fn reported(percent: u8) -> Self {
        Self::reading(Some(percent), None)
    }

    pub(super) fn reading(percent: Option<u8>, charging: Option<bool>) -> Self {
        Self {
            percent,
            charging,
            estimated_percent: None,
            voltage_mv: None,
            approximate: false,
            level: None,
        }
    }
}

impl Snapshot {
    pub(super) fn fresh(target: Target, battery: Battery) -> Self {
        Self::measured(target, battery, Instant::now())
    }

    pub(super) fn measured(target: Target, battery: Battery, measured: Instant) -> Self {
        Self {
            target,
            battery: Some(battery),
            battery_at: Some(measured),
            connected: true,
            battery_unavailable: false,
        }
    }
}

#[derive(Clone)]
pub(super) struct BluetoothSample {
    pub battery: Battery,
    pub measured_at: Instant,
}
