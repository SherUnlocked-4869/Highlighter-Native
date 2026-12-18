//! Short, independent reads of peripheral batteries. Never enumerate the PC battery.
mod bluetooth;
mod dji;
mod mchose;
mod pnp;

use std::time::Instant;

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Kind {
    Mouse,
    Keyboard,
    Headphones,
    Speaker,
    Gamepad,
    Microphone,
    Other,
}

#[derive(Clone, Copy)]
pub enum Level {
    Percent(u8),
    /// Remaining bars, from one (nearly empty) to seven (full).
    Bars(u8),
    Unknown,
}

pub struct Device {
    pub name: String,
    pub kind: Kind,
    pub level: Level,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Issue {
    Incomplete,
    MicDriver,
    MicUnavailable,
    NoTransmitters,
}

#[derive(Default)]
pub struct Batch {
    pub devices: Vec<Device>,
    pub issue: Option<Issue>,
}

pub type Reader = fn(Instant) -> Batch;
pub const READERS: [Reader; 3] = [mchose::read, dji::read, bluetooth::read];
