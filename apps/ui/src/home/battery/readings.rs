//! A request owns its replies until the display deadline. Old calls still
//! occupy their reader slot, but cannot publish into a newer request.
use super::*;

#[derive(Default)]
struct Source {
    last: Batch,
    sampled: Option<Instant>,
    clock: [u16; 3],
    partial: Vec<Device>,
    pending: Option<Instant>,
}

impl Source {
    fn publish(&mut self, started: Instant, batch: Batch) {
        self.partial.clear();
        if batch.devices.is_empty()
            && matches!(
                batch.issue,
                Some(Issue::Incomplete | Issue::ReaderUnavailable | Issue::MicUnavailable)
            )
        {
            // A timeout is not evidence that an accessory was disconnected.
            // Preserve only as a previous reading, never advance its timestamp.
            self.last.issue = batch.issue;
        } else {
            self.last = batch;
            self.sampled = Some(started);
            let mut local = windows_sys::Win32::Foundation::SYSTEMTIME::default();
            unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut local); }
            self.clock = [local.wHour, local.wMinute, local.wSecond];
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
    Reading,
    Current,
    Previous,
}

#[derive(Clone, Copy)]
pub(super) struct Reading<'a> {
    pub device: &'a Device,
    pub state: State,
    pub success: Option<(Instant, [u16;3])>,
    latest: bool,
    seen_in: usize,
}

impl Reading<'_> {
    fn priority(self) -> (bool, u8) {
        let quality = match self.device.level {
            Level::Unknown => 0,
            Level::Bars(..) | Level::Estimated(_) => 1,
            Level::Percent(_) => 2,
        };
        (self.latest, quality)
    }
}

#[derive(Default)]
pub(super) struct Readings {
    sources: [Source; READERS.len()],
    last: Option<Instant>,
    pub visible: bool,
    pub reading: bool,
    cached: bool,
}

impl Readings {
    pub fn show(&mut self) {
        if !self.visible {
            self.cached = self.last.is_some() && !self.reading;
        }
        self.visible = true;
    }

    pub fn start(&mut self, now: Instant, force: bool) -> bool {
        if !self.visible
            || self.reading
            || self.sources.iter().all(|s| s.pending.is_some())
            || (!force
                && self
                    .last
                    .is_some_and(|t| now.saturating_duration_since(t) < CACHE_TIME))
        {
            return false;
        }
        self.cached = false;
        self.reading = true;
        self.last = Some(now);
        for source in &mut self.sources {
            if source.pending.is_none() {
                source.pending = Some(now);
                source.partial.clear();
            }
        }
        true
    }

    pub fn current(&self, index: usize, started: Instant) -> bool {
        self.reading && self.last == Some(started) && self.sources[index].pending == Some(started)
    }

    pub fn progress(
        &mut self,
        index: usize,
        started: Instant,
        devices: Vec<Device>,
        now: Instant,
    ) -> bool {
        if !self.current(index, started) || now.saturating_duration_since(started) >= DISPLAY_LIMIT
        {
            return false;
        }
        let source = &mut self.sources[index];
        source.partial.extend(devices);
        if source.last.devices.is_empty() {
            source.partial.sort_by(|a, b| a.name.cmp(&b.name));
            return self.visible;
        }
        false
    }

    pub fn finish(&mut self, index: usize, started: Instant, batch: Batch, now: Instant) -> bool {
        if self.sources[index].pending != Some(started) {
            return false;
        }
        if now.saturating_duration_since(started) >= DISPLAY_LIMIT {
            let notify = self.timeout(started);
            self.sources[index].pending = None;
            return notify;
        }
        self.sources[index].pending = None;
        if !self.reading || self.last != Some(started) {
            return false;
        }
        self.sources[index].publish(started, batch);
        self.reading = self.sources.iter().any(|s| s.pending == Some(started));
        self.visible
    }

    pub fn timeout(&mut self, started: Instant) -> bool {
        if !self.reading || self.last != Some(started) {
            return false;
        }
        for source in &mut self.sources {
            if source.pending == Some(started) {
                let devices = std::mem::take(&mut source.partial);
                source.publish(
                    started,
                    Batch {
                        devices,
                        issue: Some(Issue::Incomplete),
                    },
                );
            }
        }
        self.reading = false;
        self.visible
    }

    pub fn issues(&self) -> impl Iterator<Item = Issue> + '_ {
        self.sources
            .iter()
            .filter(|s| !self.reading || s.pending != self.last)
            .filter_map(|s| s.last.issue)
    }

    pub fn rows(&self, now: Instant) -> Vec<Reading<'_>> {
        let mut rows: Vec<Reading<'_>> = Vec::new();
        for (index, source) in self.sources.iter().enumerate() {
            // Match each earlier row at most once per source. Sibling slots
            // can share a USB container even if a third source saw it first.
            let pending = self.reading && source.pending == self.last;
            let streamed = pending && source.last.devices.is_empty();
            let devices = if streamed {
                &source.partial
            } else {
                &source.last.devices
            };
            let old = !streamed
                && (self.cached
                    || source.sampled != self.last
                    || source
                        .sampled
                        .is_none_or(|t| now.saturating_duration_since(t) >= CACHE_TIME));
            for device in devices {
                let state = if pending && matches!(device.level, Level::Unknown) {
                    State::Reading
                } else if old {
                    State::Previous
                } else {
                    State::Current
                };
                let reading = Reading {
                    device,
                    state,
                    success: if streamed || matches!(device.level, Level::Unknown) {
                        None
                    } else {
                        source.sampled.map(|sample| (sample,source.clock))
                    },
                    latest: streamed || source.sampled == self.last,
                    seen_in: index,
                };
                if let Some(id) = device.container
                    && let Some(existing) = rows
                        .iter_mut()
                        .find(|other| other.seen_in != index && other.device.container == Some(id))
                {
                    existing.seen_in = index;
                    if reading.priority() > existing.priority() {
                        *existing = reading;
                    }
                } else {
                    rows.push(reading);
                }
            }
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(name: &str, level: Level) -> Device {
        Device {
            name: name.to_owned(),
            kind: if name.contains("DJI") {
                Kind::Microphone
            } else {
                Kind::Mouse
            },
            level,
            container: Some([3; 16]),
        }
    }

    fn batch(level: Level) -> Batch {
        Batch {
            devices: vec![sample("迈从", level)],
            issue: None,
        }
    }

    fn opened() -> (Readings, Instant) {
        let now = Instant::now();
        let mut list = Readings::default();
        assert!(!list.start(now, true));
        list.show();
        assert!(list.start(now, false));
        assert!(!list.start(now, true));
        (list, now)
    }

    fn finish_rest(list: &mut Readings, now: Instant) {
        for i in 0..READERS.len() {
            if list.current(i, now) {
                list.finish(i, now, Batch::default(), now);
            }
        }
        assert!(!list.reading);
    }

    #[test]
    fn zero_unknown_estimates_and_native_bars_keep_their_meaning() {
        assert_eq!(level_text(Level::Percent(0), State::Current), "0%");
        assert_eq!(level_text(Level::Estimated(9), State::Previous), "≈9%");
        assert_eq!(level_text(Level::Bars(0, 7), State::Current), "0/7");
        assert_eq!(level_text(Level::Unknown, State::Reading), tr("读取中…"));
        assert_eq!(level_text(Level::Unknown, State::Current), tr("未上报"));
        assert!(platform_win::locale::search_names("上次读数").is_some());
    }

    #[test]
    fn cache_expiry_does_not_start_a_request_and_refresh_can_bypass_it() {
        let (mut list, now) = opened();
        assert!(list.finish(0, now, batch(Level::Percent(0)), now));
        finish_rest(&mut list, now);
        let early = now + CACHE_TIME - Duration::from_millis(1);
        assert_eq!(list.rows(early)[0].state, State::Current);
        assert_eq!(list.rows(now + CACHE_TIME)[0].state, State::Previous);
        let stamp = list.rows(early)[0].success.unwrap();
        assert_eq!(stamp.0,now);
        assert_eq!(list.rows(now + CACHE_TIME)[0].success,Some(stamp));
        assert!(!list.reading);
        list.visible = false;
        list.show();
        assert!(!list.start(early, false));
        assert_eq!(list.rows(early)[0].state, State::Previous);
        assert!(list.start(early, true));
        assert_eq!(list.rows(early)[0].state, State::Previous);
        assert_eq!(list.rows(early)[0].success,Some(stamp));
        list.finish(0, early, batch(Level::Unknown), early);
        assert_eq!(list.rows(early)[0].success,None);
        finish_rest(&mut list, early);
        let next = early + CACHE_TIME;
        assert!(list.start(next, false));
        assert_eq!(list.rows(next)[0].state, State::Reading);
    }

    #[test]
    fn sleeping_device_is_previous_and_late_replies_cannot_publish_or_reopen_the_reader() {
        let (mut list, now) = opened();
        list.finish(0, now, batch(Level::Percent(71)), now);
        finish_rest(&mut list, now);
        let second = now + CACHE_TIME;
        assert!(list.start(second, false));
        list.finish(1, second, Batch::default(), second);
        assert!(list.timeout(second));
        assert_eq!(list.rows(second)[0].state, State::Previous);
        assert_eq!(list.rows(second)[0].success.unwrap().0,now);
        assert!(list.issues().any(|i| i == Issue::Incomplete));
        let third = second + DISPLAY_LIMIT;
        assert!(list.start(third, true));
        assert!(!list.current(0, third));
        assert!(!list.finish(0, second, batch(Level::Percent(2)), third));
        assert!(!list.timeout(second));
        assert!(list.reading);
        assert!(matches!(
            list.rows(third)[0].device.level,
            Level::Percent(71)
        ));
        finish_rest(&mut list, third);
        let fourth = third + DISPLAY_LIMIT;
        assert!(list.start(fourth, true));
        assert!(list.current(0, fourth));
        assert!(!list.finish(0, second, batch(Level::Percent(40)), fourth));
        assert!(list.current(0, fourth));
        assert!(list.finish(0, fourth, batch(Level::Percent(0)), fourth));
        assert!(matches!(
            list.rows(fourth)[0].device.level,
            Level::Percent(0)
        ));
        assert_eq!(list.rows(fourth)[0].state, State::Current);
    }

    #[test]
    fn hidden_results_only_fill_cache_and_valid_disconnect_clears_previous_slots() {
        let (mut list, now) = opened();
        list.visible = false;
        let first = sample("DJI Mic Mini 2 A", Level::Bars(6, 7));
        let second = sample("DJI Mic Mini 2 B", Level::Unknown);
        assert!(!list.progress(1, now, vec![first, second], now));
        assert!(!list.timeout(now));
        assert_eq!(list.rows(now).len(), 2);
        for i in 0..READERS.len() {
            assert!(!list.finish(i, now, Batch::default(), now + DISPLAY_LIMIT));
        }
        list.show();
        assert!(list.rows(now).iter().all(|r| r.state == State::Previous));
        let t = now + DISPLAY_LIMIT;
        assert!(list.start(t, true));
        list.finish(
            1,
            t,
            Batch {
                issue: Some(Issue::MicUnavailable),
                ..Default::default()
            },
            t,
        );
        finish_rest(&mut list, t);
        assert_eq!(list.rows(t).len(), 2);
        let t = t + DISPLAY_LIMIT;
        assert!(list.start(t, true));
        list.finish(
            1,
            t,
            Batch {
                issue: Some(Issue::NoTransmitters),
                ..Default::default()
            },
            t,
        );
        assert!(list.rows(t).is_empty());
    }

    #[test]
    fn newer_bars_beat_old_percent_without_collapsing_sibling_slots() {
        let (mut list, now) = opened();
        list.finish(0, now, batch(Level::Percent(79)), now);
        finish_rest(&mut list, now);
        let t = now + CACHE_TIME;
        assert!(list.start(t, false));
        let slots = vec![
            sample("DJI Mic Mini 2 A", Level::Bars(2, 7)),
            sample("DJI Mic Mini 2 B", Level::Bars(7, 7)),
        ];
        list.finish(
            1,
            t,
            Batch {
                devices: slots,
                issue: None,
            },
            t,
        );
        assert!(list.finish(0, t, batch(Level::Percent(70)), t + DISPLAY_LIMIT));
        assert_eq!(list.rows(t).len(), 2);
        list.visible = false;
        list.show();
        assert!(matches!(list.rows(t)[0].device.level, Level::Bars(2, 7)));
        assert!(matches!(list.rows(t)[1].device.level, Level::Bars(7, 7)));
    }
}
