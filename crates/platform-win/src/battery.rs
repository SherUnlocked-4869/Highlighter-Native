//! Short, independent reads of peripheral batteries. Never enumerate the PC battery.
mod bluetooth;
mod dji;
mod extended;
mod hid;
mod io;
mod mchose;
mod pnp;
mod xinput;

use std::time::Instant;

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Kind {
    Mouse,
    Keyboard,
    Headphones,
    Speaker,
    Gamepad,
    Microphone,
    Pen,
    Peripheral,
    Other,
}

#[derive(Clone, Copy)]
pub enum Level {
    Percent(u8),
    /// Derived from a discharge curve or a normalized HID strength.
    Estimated(u8),
    /// Native gauge reading and its maximum, not an estimated percentage.
    Bars(u8, u8),
    Unknown,
}

#[derive(Clone)]
pub struct Device {
    pub name: String,
    pub kind: Kind,
    pub level: Level,
    /// Only for correlating HID and Bluetooth views of the same peripheral.
    pub container: Option<[u8; 16]>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Issue {
    Incomplete,
    ReaderUnavailable,
    MicDriver,
    MicUnavailable,
    NoTransmitters,
}

#[derive(Default)]
pub struct Batch {
    pub devices: Vec<Device>,
    pub issue: Option<Issue>,
}

/// The callback supplies early results. The returned batch is authoritative.
pub type Reader = fn(Instant, &(dyn Fn(&[Device]) + Sync)) -> Batch;
pub const READERS: [Reader; 4] = [
    extended::read,
    |end, _| dji::read(end),
    |end, _| bluetooth::read(end),
    |end, _| xinput::read(end),
];
