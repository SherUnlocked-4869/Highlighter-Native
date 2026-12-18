//! 通信摘要只保留协议标识、长度、耗时和结果，不存报文内容或设备身份。
use super::BackendId;
use std::{
    collections::VecDeque,
    sync::{Mutex, OnceLock},
    time::Instant,
};

#[derive(Clone, Copy, Debug)]
pub enum Outcome {
    Ok,
    NoReply,
    Rejected(u32),
    InvalidData,
    Offline,
}

impl Outcome {
    fn text(self) -> String {
        match self {
            Self::Ok => "ok".into(),
            Self::NoReply => "no-reply".into(),
            Self::Rejected(code) => format!("rejected-{code:#x}"),
            Self::InvalidData => "invalid-data".into(),
            Self::Offline => "offline".into(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Event {
    pub channel: u64,
    pub address: Option<u8>,
    pub recorded_ms: u128,
    pub sequence: u64,
    pub backend: BackendId,
    pub vendor_id: u16,
    pub product_id: u16,
    pub operation: &'static str,
    pub feature: u16,
    pub function: u8,
    pub request_bytes: usize,
    pub reply_bytes: usize,
    pub elapsed_ms: u128,
    pub outcome: Outcome,
    pub sample_age_ms: Option<u128>,
}

const LIMIT: usize = 128;
static EVENTS: OnceLock<Mutex<VecDeque<Event>>> = OnceLock::new();
static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[allow(clippy::too_many_arguments)]
pub fn record(
    interface: &crate::hid::HidInterface,
    backend: BackendId,
    operation: &'static str,
    feature: u16,
    function: u8,
    request_bytes: usize,
    reply_bytes: usize,
    started: Instant,
    outcome: Outcome,
) {
    record_sample(
        interface,
        backend,
        operation,
        feature,
        function,
        request_bytes,
        reply_bytes,
        started,
        outcome,
        None,
    );
}

#[allow(clippy::too_many_arguments)]
pub fn record_sample(
    interface: &crate::hid::HidInterface,
    backend: BackendId,
    operation: &'static str,
    feature: u16,
    function: u8,
    request_bytes: usize,
    reply_bytes: usize,
    started: Instant,
    outcome: Outcome,
    measured: Option<Instant>,
) {
    record_scoped(
        interface,
        backend,
        None,
        operation,
        feature,
        function,
        request_bytes,
        reply_bytes,
        started,
        outcome,
        measured,
    );
}

#[allow(clippy::too_many_arguments)]
pub fn record_address(
    interface: &crate::hid::HidInterface,
    backend: BackendId,
    address: u8,
    operation: &'static str,
    feature: u16,
    function: u8,
    request_bytes: usize,
    reply_bytes: usize,
    started: Instant,
    outcome: Outcome,
) {
    record_scoped(
        interface,
        backend,
        Some(address),
        operation,
        feature,
        function,
        request_bytes,
        reply_bytes,
        started,
        outcome,
        None,
    );
}

#[allow(clippy::too_many_arguments)]
fn record_scoped(
    interface: &crate::hid::HidInterface,
    backend: BackendId,
    address: Option<u8>,
    operation: &'static str,
    feature: u16,
    function: u8,
    request_bytes: usize,
    reply_bytes: usize,
    started: Instant,
    outcome: Outcome,
    measured: Option<Instant>,
) {
}
