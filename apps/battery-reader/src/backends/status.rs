//! 连接证据和电量采样分别保存；查询超时不等于设备断开。
use crate::device::{Battery, ReadingQuality};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub battery: Option<Battery>,
    pub measured_at: Option<Instant>,
    /// 最近一次在已连接状态下由系统缓存确认电量的时刻（如 Windows 蓝牙 PnP 电量属性）。
    pub confirmed_at: Option<Instant>,
    pub queried_at: Option<Instant>,
    pub connection_known: bool,
    pub connected: bool,
    pub quality: ReadingQuality,
}

impl Status {
    fn valid_battery(battery: Option<&Battery>) -> Option<&Battery> {
        battery.filter(|battery| {
            battery.percent.is_none_or(|percent| percent <= 100)
                && battery
                    .estimated_percent
                    .is_none_or(|percent| percent <= 100)
                && (battery.percent.is_some()
                    || battery.level.is_some()
                    || battery.estimated_percent.is_some()
                    || battery.charging.is_some()
                    || battery.voltage_mv.is_some())
        })
    }

    fn has_active_confirmation(&self, now: Instant, lifetime: Duration) -> bool {
        self.connected
            && self.battery.is_some()
            && self
                .confirmed_at
                .is_some_and(|confirmed| now.saturating_duration_since(confirmed) < lifetime)
    }

    pub fn observe(
        &mut self,
        connected: Option<bool>,
        battery: Option<&Battery>,
        now: Instant,
        lifetime: Duration,
    ) {
        self.observe_sample(connected, battery, Some(now), now, lifetime);
    }

    pub fn observe_sample(
        &mut self,
        connected: Option<bool>,
        battery: Option<&Battery>,
        measured: Option<Instant>,
        now: Instant,
        lifetime: Duration,
    ) {
        self.queried_at = Some(now);
        self.connection_known = connected.is_some();
        if let Some(connected) = connected {
            self.connected = connected;
            if !connected {
                self.confirmed_at = None;
            }
        }
        let valid = Self::valid_battery(battery);
        if connected == Some(true) {
            if let Some(battery) = valid {
                // A fresh charge-only report replaces the whole sample. Its
                // missing percentage must clear the old number, not renew it.
                if battery.percent.is_some()
                    || battery.level.is_some()
                    || battery.estimated_percent.is_some()
                    || battery.charging.is_some()
                {
                    let measured = measured.unwrap_or(now).min(now);
                    if self.measured_at.is_none_or(|previous| measured > previous) {
                        self.measured_at = Some(measured);
                        self.confirmed_at = None;
                        self.battery = Some(battery.clone());
                    }
                    // 持续监听器重复发布仍然新鲜的同一采样，不延长测量时间，也不切成“上次电量”。
                    if self.measured_at == Some(measured)
                        && now.saturating_duration_since(measured) < lifetime
                    {
                        self.quality = ReadingQuality::Live;
                        return;
                    }
                }
            }
        }
        self.quality = match self.measured_at {
            Some(measured)
                if self.connected && now.saturating_duration_since(measured) < lifetime =>
            {
                ReadingQuality::Cached
            }
            Some(_) if self.has_active_confirmation(now, lifetime) => ReadingQuality::Cached,
            Some(_) => ReadingQuality::Stale,
            None => ReadingQuality::Unknown,
        };
    }
}
