//! Connection-specific protocol facts, kept separate from the shared Razer codec.
//! See docs/PROTOCOLS.md for source revisions and evidence; none are locally hardware-verified.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BatteryProtocol {
    pub name: &'static str,
    pub transaction_id: u8,
    pub charging_query: bool,
}

pub fn battery_protocol(pid: u16) -> Option<BatteryProtocol> {
    let (name, charging_query) = match pid {
        0x00b3 => ("Razer HyperPolling Wireless Dongle", true),
        0x00b4 => ("Razer Naga V2 HyperSpeed", false),
        0x00b9 => ("Razer Basilisk V3 X HyperSpeed", false),
        0x00bf | 0x00f0 => ("Razer DeathAdder V4 Pro", true),
        0x00c5 => ("Razer DeathAdder V3 HyperSpeed", true),
        0x00c8 => ("Razer Pro Click V2 Vertical Edition", true),
        0x00cd => ("Razer Basilisk V3 Pro 35K", true),
        0x00d1 => ("Razer Pro Click V2", true),
        0x00d4 => ("Razer Basilisk Mobile", true),
        0x00d7 => ("Razer Basilisk V3 Pro 35K Phantom Green", true),
        0x00db => ("Razer Cobra HyperSpeed", true),
        0x00df => ("Razer Viper V3 Pro SE", true),
        0x00e0 => ("Razer Orochi V2 (2026)", false),
        0x00e3 => ("Razer Basilisk V4 Pro", true),
        0x00e6 => ("Razer Viper V4 Pro", true),
        _ => return None,
    };
    Some(BatteryProtocol {
        name,
        transaction_id: 0x1f,
        charging_query,
    })
}

pub fn has_mouse_fallback(pid: u16) -> bool {
    matches!(
        pid,
        0x0078 | 0x0084 | 0x00a5 | 0x00a6 | 0x00b6..=0x00b8 | 0x00c0 | 0x00c1
    )
}
