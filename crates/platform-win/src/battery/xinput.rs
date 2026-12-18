//! XInput exposes a slot and a coarse gauge. Do not read buttons or call
//! the vibration API. Wired and unknown battery types have no usable level.
use super::{Batch, Device, Issue, Kind, Level};
use std::time::Instant;
use windows_sys::Win32::UI::Input::XboxController::*;

pub(super) fn read(deadline: Instant) -> Batch {
    let mut result = Batch::default();
    for slot in 0..4 {
        if Instant::now() >= deadline {
            result.issue = Some(Issue::Incomplete);
            break;
        }
        let mut info = XINPUT_BATTERY_INFORMATION::default();
        if unsafe { XInputGetBatteryInformation(slot, BATTERY_DEVTYPE_GAMEPAD, &mut info) } == 0
            && matches!(info.BatteryType, BATTERY_TYPE_ALKALINE | BATTERY_TYPE_NIMH)
            && info.BatteryLevel <= BATTERY_LEVEL_FULL
        {
            result.devices.push(Device {
                name: format!("XInput #{}", slot + 1),
                kind: Kind::Gamepad,
                level: Level::Bars(info.BatteryLevel, BATTERY_LEVEL_FULL),
                container: None,
            });
        }
    }
    result
}
