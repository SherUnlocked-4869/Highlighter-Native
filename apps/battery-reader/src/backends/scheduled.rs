//! One independent schedule table per backend. The physical channel lock is
//! shared across backends, while throttling and pending readings are not.
use super::{channel, enumeration, HidApi, HidInterface, Snapshot, Target};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard, TryLockError},
    time::{Duration, Instant},
};

const QUERY_INTERVAL: Duration = Duration::from_secs(60);
const ROUND_BUDGET: Duration = Duration::from_millis(1500);
pub(super) const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

#[derive(Default)]
struct Schedule<P> {
    next_attempt: Option<Instant>,
    cached: Option<Snapshot>,
    pending: P,
}

type Entry<P> = (String, Arc<Mutex<Schedule<P>>>);

pub(super) struct Scheduled<P = ()> {
    schedules: Mutex<BTreeMap<String, Entry<P>>>,
    control: fn(&HidInterface) -> bool,
    management: fn(&HidInterface) -> bool,
    proven: fn(&HidApi, &HidInterface) -> bool,
    target: fn(&HidInterface) -> Target,
}

fn try_lock<T>(lock: &Mutex<T>) -> Result<MutexGuard<'_, T>, String> {
    match lock.try_lock() {
        Ok(guard) => Ok(guard),
        Err(TryLockError::Poisoned(poisoned)) => Ok(poisoned.into_inner()),
        Err(TryLockError::WouldBlock) => Err(UNAVAILABLE.into()),
    }
}

impl<P: Default + Copy> Scheduled<P> {
    pub(super) const fn new(
        control: fn(&HidInterface) -> bool,
        management: fn(&HidInterface) -> bool,
        proven: fn(&HidApi, &HidInterface) -> bool,
        target: fn(&HidInterface) -> Target,
    ) -> Self {
        Self {
            schedules: Mutex::new(BTreeMap::new()),
            control,
            management,
            proven,
            target,
        }
    }

    fn candidates<'a>(&self, interfaces: &'a [HidInterface]) -> Vec<&'a HidInterface> {
        channel::unique_controls(
            interfaces,
            self.control,
            self.management,
            channel::collection_group,
        )
    }

    fn for_interface(&self, interface: &HidInterface) -> Arc<Mutex<Schedule<P>>> {
        let mut schedules = self.schedules.lock().unwrap_or_else(|p| p.into_inner());
        let entry = schedules
            .entry(interface.path.to_ascii_lowercase())
            .or_insert_with(|| (interface.serial.clone(), Default::default()));
        if entry.0 != interface.serial {
            *entry = (interface.serial.clone(), Default::default());
        }
        entry.1.clone()
    }

    pub(super) fn discover(
        &self,
        api: &HidApi,
        interfaces: &[HidInterface],
    ) -> Result<Vec<Target>, String> {
        let present = self.candidates(interfaces);
        {
            let mut schedules = self.schedules.lock().unwrap_or_else(|p| p.into_inner());
            schedules.retain(|path, (serial, _)| {
                present.iter().any(|interface| {
                    interface.path.eq_ignore_ascii_case(path) && interface.serial == *serial
                })
            });
        }
        Ok(channel::discover(api, present, self.proven, self.target))
    }

    pub(super) fn read_with<R>(
        &self,
        api: &HidApi,
        original: &Target,
        query: impl FnOnce(&HidInterface, Instant, P) -> Result<R, String>,
        accept: impl FnOnce(&mut P, &HidInterface, P, R) -> Result<Snapshot, String>,
    ) -> Result<Snapshot, String> {
        let deadline = Instant::now() + ROUND_BUDGET;
        if original.address != 0 || !(self.control)(&original.interface) {
            return Err(UNAVAILABLE.into());
        }
        let expected = (self.target)(&original.interface);
        if original.backend != expected.backend || original.key != expected.key {
            return Err(UNAVAILABLE.into());
        }
        let interfaces = enumeration::scan(api)?.interfaces;
        let interface = self
            .candidates(&interfaces)
            .into_iter()
            .find(|interface| {
                interface
                    .path
                    .eq_ignore_ascii_case(&original.interface.path)
                    && interface.serial == original.interface.serial
            })
            .ok_or(UNAVAILABLE)?;
        let lock = channel::lock(&channel::collection_group(interface));
        let _guard = try_lock(&lock)?;
        if Instant::now() >= deadline
            || !(self.proven)(api, interface)
            || Instant::now() >= deadline
        {
            return Err(UNAVAILABLE.into());
        }
        let schedule = self.for_interface(interface);
        let mut schedule = try_lock(&schedule)?;
        let started = Instant::now();
        if schedule.next_attempt.is_some_and(|next| started < next) {
            return schedule
                .cached
                .clone()
                .filter(|snapshot| {
                    snapshot.battery_at.is_some_and(|at| {
                        started
                            .checked_duration_since(at)
                            .is_some_and(|age| age < original.backend.sample_lifetime())
                    })
                })
                .ok_or_else(|| UNAVAILABLE.into());
        }
        // Even a failed open consumes the round and any pending first reading.
        schedule.next_attempt = Some(started + QUERY_INTERVAL);
        let prior = std::mem::take(&mut schedule.pending);
        let result = query(interface, deadline, prior).and_then(|reading| {
            if !(self.proven)(api, interface) || Instant::now() >= deadline {
                return Err(UNAVAILABLE.into());
            }
            accept(&mut schedule.pending, interface, prior, reading)
        });
        schedule.cached = result.as_ref().ok().cloned();
        result
    }
}

impl Scheduled {
    pub(super) fn read(
        &self,
        api: &HidApi,
        original: &Target,
        query: impl FnOnce(&HidInterface, Instant) -> Result<Snapshot, String>,
    ) -> Result<Snapshot, String> {
        self.read_with(
            api,
            original,
            |interface, deadline, ()| query(interface, deadline),
            |_, _, (), snapshot| Ok(snapshot),
        )
    }
}
