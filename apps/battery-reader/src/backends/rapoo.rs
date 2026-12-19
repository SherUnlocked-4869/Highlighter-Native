//! nRF54L 鼠标持续状态报告；配置访问使用独立的兄弟集合。
use super::*;
use crate::hid::HidDevice;
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

pub struct Rapoo;
const VID: u16 = 0x24ae;
const STATUS_REPORT: u8 = 7;
// VT1 实机活动时约每三秒上报一次；静置停手时会暂停推送，需与其它被动协议一致保留 120 秒有效期。
const SAMPLE_LIFETIME: Duration = Duration::from_secs(120);
const SILENT_REOPEN: Duration = Duration::from_secs(30);
const DRAIN_BATCH_LIMIT: usize = 32;

type RawSample = (Instant, Option<Battery>);

#[derive(Default)]
struct StatusState {
    sample: Option<RawSample>,
    failed: bool,
}

impl StatusState {
    fn receive(&mut self, frame: &[u8], now: Instant) {
        if frame.first() == Some(&STATUS_REPORT) {
            if let Some(parsed) = parse_status(frame) {
                self.sample = Some((now, Some(parsed)));
            } else if frame.len() >= 9 && frame[7] == 0 && frame[2] <= 6 {
                // 完整的离线状态保留为状态证据；损坏报文不覆盖最后有效电量。
                self.sample = Some((now, None));
            }
        }
    }

    fn recent(&self, now: Instant) -> Option<&RawSample> {
        (!self.failed)
            .then_some(self.sample.as_ref())
            .flatten()
            .filter(|sample| now.saturating_duration_since(sample.0) < SAMPLE_LIFETIME)
    }
}

#[derive(Default)]
struct StatusReader {
    state: Mutex<StatusState>,
    changed: Condvar,
    stop: AtomicBool,
}

static READERS: OnceLock<Mutex<BTreeMap<String, Arc<StatusReader>>>> = OnceLock::new();

fn readers() -> &'static Mutex<BTreeMap<String, Arc<StatusReader>>> {
    READERS.get_or_init(Default::default)
}

fn status_reader(interface: &HidInterface) -> Arc<StatusReader> {
    let mut sessions = readers().lock().unwrap_or_else(|error| error.into_inner());
    if let Some(session) = sessions.get(&interface.path) {
        if !session
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .failed
        {
            return Arc::clone(session);
        }
        session.stop.store(true, Ordering::Release);
    }
    let session = Arc::new(StatusReader::default());
    sessions.insert(interface.path.clone(), Arc::clone(&session));
    let worker = Arc::clone(&session);
    let interface = interface.clone();
    let spawned = std::thread::Builder::new()
        .name("rapoo-status".into())
        .spawn(move || {
            // HID 句柄只在拥有它的线程中以只读模式打开；界面只读取经校验的采样。
            let started = Instant::now();
            let mut device = match HidDevice::open_read_only(&interface) {
                Ok(device) => device,
                Err(_) => {
                    worker
                        .state
                        .lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .failed = true;
                    worker.changed.notify_all();
                    return;
                }
            };
            let mut last_input = started;
            while !worker.stop.load(Ordering::Acquire) {
                // 无回帧时继续等下一帧，超时不重置仍在有效期内的采样；静默超过阈值时无闪烁重开只读句柄。
                let read_started = Instant::now();
                if let Some(frame) = device.read_report(400) {
                    last_input = Instant::now();
                    let mut frames = vec![frame];
                    while frames.len() < DRAIN_BATCH_LIMIT && !worker.stop.load(Ordering::Acquire) {
                        let Some(extra) = device.read_report(0) else {
                            break;
                        };
                        last_input = Instant::now();
                        frames.push(extra);
                    }
                    let mut state = worker
                        .state
                        .lock()
                        .unwrap_or_else(|error| error.into_inner());
                    for frame in &frames {
                        state.receive(frame, Instant::now());
                    }
                    worker.changed.notify_all();
                } else if read_started.elapsed() < Duration::from_millis(100) {
                    // 拔出设备等立即失败不能形成忙循环；下一轮枚举会重建监听。
                    worker
                        .state
                        .lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .failed = true;
                    worker.changed.notify_all();
                    break;
                } else if last_input.elapsed() >= SILENT_REOPEN {
                    drop(device);
                    match HidDevice::open_read_only(&interface) {
                        Ok(reopened) => {
                            device = reopened;
                            last_input = Instant::now();
                        }
                        Err(_) => {
                            worker
                                .state
                                .lock()
                                .unwrap_or_else(|error| error.into_inner())
                                .failed = true;
                            worker.changed.notify_all();
                            break;
                        }
                    }
                }
            }
        });
    if spawned.is_err() {
        session
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .failed = true;
        session.changed.notify_all();
    }
    session
}

// 型号与协议归属：Rapoo AHUB 官方 VT_nrf54L 清单。
fn model(pid: u16) -> Option<&'static str> {
    match pid {
        0x464d => Some("Rapoo ESM612ACE"),
        0x4681 => Some("Rapoo ESM612MAX"),
        0x4631 => Some("Rapoo ESM612PRO"),
        0x4637 => Some("Rapoo ESM622MAX"),
        0x4632 => Some("Rapoo ESM622PRO"),
        0x4633 => Some("Rapoo ESM652PRO"),
        0x4640 => Some("Rapoo ESM672MAX"),
        0x4635 => Some("Rapoo ESM672PRO"),
        0x4610 | 0x1410 => Some("Rapoo VT0"),
        0x46a1 | 0x14a1 => Some("Rapoo VT0 Air MAX"),
        0x4620 | 0x1420 => Some("Rapoo VT0 MAX"),
        0x464a | 0x144a => Some("Rapoo VT0 MAX MASTER"),
        0x4615 | 0x1415 => Some("Rapoo VT1"),
        0x4644 | 0x1444 => Some("Rapoo VT1 MAX"),
        0x4b0a | 0x1b0a => Some("Rapoo VT1S MAX V2"),
        0x466a | 0x146a => Some("Rapoo VT1S V2"),
        0x4622 | 0x1422 => Some("Rapoo VT2"),
        0x4b12 | 0x1b12 => Some("Rapoo VT2 Air MAX V2"),
        0x4623 | 0x1423 => Some("Rapoo VT2 MAX"),
        0x4675 | 0x1475 => Some("Rapoo VT2 MAX MASTER V2"),
        0x4b09 | 0x1b09 => Some("Rapoo VT2 MAX V2"),
        0x4668 | 0x1468 => Some("Rapoo VT2 V2"),
        0x46a4 | 0x14a4 => Some("Rapoo VT2K MAX"),
        0x4b13 | 0x1b13 => Some("Rapoo VT2S Air MAX V2"),
        0x4676 | 0x1476 => Some("Rapoo VT2S MAX MASTER V2"),
        0x4b04 | 0x1b04 => Some("Rapoo VT2S MAX V2"),
        0x465d | 0x145d => Some("Rapoo VT2S V2"),
        0x4612 | 0x1412 => Some("Rapoo VT3"),
        0x4b0c | 0x1b0c => Some("Rapoo VT3 Air MAX V2"),
        0x4617 | 0x1417 => Some("Rapoo VT3 MAX"),
        0x466d | 0x146d => Some("Rapoo VT3 MAX MASTER V2"),
        0x4b06 | 0x1b06 => Some("Rapoo VT3 MAX V2"),
        0x46a5 | 0x14a5 => Some("Rapoo VT3 PRO V2"),
        0x4662 | 0x1462 => Some("Rapoo VT3 V2"),
        0x4611 | 0x1411 => Some("Rapoo VT3S"),
        0x46a2 | 0x14a2 => Some("Rapoo VT3S Air Max"),
        0x4b0d | 0x1b0d => Some("Rapoo VT3S Air MAX V2"),
        0x4621 | 0x1421 => Some("Rapoo VT3S MAX"),
        0x464b | 0x144b => Some("Rapoo VT3S MAX MASTER"),
        0x466e | 0x146e => Some("Rapoo VT3S MAX MASTER V2"),
        0x4b07 | 0x1b07 => Some("Rapoo VT3S MAX V2"),
        0x46a6 | 0x14a6 => Some("Rapoo VT3S PRO V2"),
        0x4664 | 0x1464 => Some("Rapoo VT3S V2"),
        0x4b14 | 0x1b14 => Some("Rapoo VT4 Air MAX V2"),
        0x4677 | 0x1477 => Some("Rapoo VT4 MAX MASTER V2"),
        0x4b03 | 0x1b03 => Some("Rapoo VT4 MAX V2"),
        0x465b | 0x145b => Some("Rapoo VT4 V2"),
        0x4651 | 0x1451 => Some("Rapoo VT6"),
        0x4652 | 0x1452 => Some("Rapoo VT6 MAX"),
        0x4613 | 0x1413 => Some("Rapoo VT7"),
        0x4b0e | 0x1b0e => Some("Rapoo VT7 Air MAX V2"),
        0x4616 | 0x1416 => Some("Rapoo VT7 MAX"),
        0x4670 | 0x1470 => Some("Rapoo VT7 MAX MASTER V2"),
        0x4b05 | 0x1b05 => Some("Rapoo VT7 MAX V2"),
        0x46a7 | 0x14a7 => Some("Rapoo VT7 PRO V2"),
        0x4660 | 0x1460 => Some("Rapoo VT7 V2"),
        0x4b0f | 0x1b0f => Some("Rapoo VT7S Air MAX V2"),
        0x4671 | 0x1471 => Some("Rapoo VT7S MAX MASTER V2"),
        0x4b02 | 0x1b02 => Some("Rapoo VT7S MAX V2"),
        0x46a8 | 0x14a8 => Some("Rapoo VT7S PRO V2"),
        0x4659 | 0x1459 => Some("Rapoo VT7S V2"),
        0x4b15 | 0x1b15 => Some("Rapoo VT8 Air MAX V2"),
        0x4678 | 0x1478 => Some("Rapoo VT8 MAX MASTER V2"),
        0x4b0b | 0x1b0b => Some("Rapoo VT8 MAX V2"),
        0x466c | 0x146c => Some("Rapoo VT8 V2"),
        0x4614 | 0x1414 => Some("Rapoo VT9"),
        0x4b10 | 0x1b10 => Some("Rapoo VT9 Air MAX V2"),
        0x4618 | 0x1418 => Some("Rapoo VT9 MAX"),
        0x4673 | 0x1473 => Some("Rapoo VT9 MAX MASTER V2"),
        0x4b08 | 0x1b08 => Some("Rapoo VT9 MAX V2"),
        0x46a9 | 0x14a9 => Some("Rapoo VT9 PRO V2"),
        0x4666 | 0x1466 => Some("Rapoo VT9 V2"),
        0x4b11 | 0x1b11 => Some("Rapoo VT9S Air MAX V2"),
        0x4674 | 0x1474 => Some("Rapoo VT9S MAX MASTER V2"),
        0x4b01 | 0x1b01 => Some("Rapoo VT9S MAX V2"),
        0x46aa | 0x14aa => Some("Rapoo VT9S PRO V2"),
        0x4653 | 0x1453 => Some("Rapoo VT9S V2"),
        _ => None,
    }
}

fn is_control(interface: &HidInterface) -> bool {
    interface.vendor_id == VID
        && model(interface.product_id).is_some()
        && interface.usage_page == 0xff00
        && interface.usage == 2
        && (9..=65).contains(&interface.input_len)
}

fn parse_status(frame: &[u8]) -> Option<Battery> {
    // 电量和 X/Y DPI 需要完整的前八个数据字节；配置索引属于可选扩展。
    if frame.len() < 9 || frame[0] != STATUS_REPORT {
        return None;
    }
    let data = &frame[1..];
    let charging = match data[6] {
        1 => false,
        2 | 3 => true,
        _ => return None,
    };
    if data[7] > 100 || data[1] > 6 || data.get(11).is_some_and(|index| *index > 7) {
        return None;
    }
    Some(Battery::reading(Some(data[7]), Some(charging)))
}

fn offline_snapshot(target: &Target) -> Snapshot {
    Snapshot {
        target: target.clone(),
        battery: None,
        connected: false,
        battery_unavailable: true,
        battery_at: None,
    }
}

impl DeviceBackend for Rapoo {
    fn discover(&self, _: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        // 用完整接口路径隔离设备；拔出后停止旧监听，重连不沿用旧采样。
        readers()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .retain(|path, session| {
                let present = interfaces
                    .iter()
                    .any(|interface| is_control(interface) && &interface.path == path);
                if !present {
                    session.stop.store(true, Ordering::Release);
                }
                present
            });
        Ok(interfaces
            .iter()
            .filter(|interface| is_control(interface))
            .map(|interface| {
                let mut target = Target::new(BackendId::Rapoo, interface, 0);
                target.name = model(interface.product_id).unwrap().into();
                target.family = DeviceFamily::Mouse;
                target
            })
            .collect())
    }

    fn read(&self, _: &HidApi, target: &Target) -> Result<Snapshot, String> {
        let interface = &target.interface;
        if !is_control(interface) {
            return Err(crate::tr!("此雷柏型号尚未适配").into());
        }
        let session = status_reader(interface);
        let state = session.state.lock().unwrap_or_else(|e| e.into_inner());
        let (state, _) = session
            .changed
            .wait_timeout_while(state, Duration::ZERO, |s| {
                !s.failed
                    && !session.stop.load(Ordering::Acquire)
                    && s.recent(Instant::now()).is_none()
            })
            .unwrap_or_else(|e| e.into_inner());
        match state
            .recent(Instant::now())
            .filter(|_| !session.stop.load(Ordering::Acquire))
        {
            Some((taken, Some(battery))) => {
                Ok(Snapshot::measured(target.clone(), battery.clone(), *taken))
            }
            Some((_, None)) => Ok(offline_snapshot(target)),
            None => Err(crate::tr!("暂未收到设备状态更新，请轻动鼠标唤醒后再试").into()),
        }
    }
}
