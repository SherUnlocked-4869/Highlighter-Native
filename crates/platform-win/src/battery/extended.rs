//! A short-lived process isolates third-party protocol code and synchronous driver calls.
//! Its only output is one bounded record per slot. No drivers or user settings are installed.
use super::{Batch, Device, Issue, Kind, Level, hid};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read},
    os::windows::process::CommandExt,
    process::{Child, Command, Stdio},
    sync::{Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MAX_ROWS: usize = 128;
const MAX_BYTES: u64 = 64 * 1024;
// A hint cannot select a device or bypass identification. Discard it on the
// next scan if the receiver disappears, is replaced or doesn't respond.
static HINTS: Mutex<String> = Mutex::new(String::new());

struct Worker(Child);

impl Drop for Worker {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn start() -> Option<Worker> {
    let exe = std::env::current_exe()
        .ok()?
        .with_file_name("highlighter-battery.exe");
    let hints = HINTS.lock().ok()?.clone();
    Command::new(exe)
        .creation_flags(CREATE_NO_WINDOW)
        .env("HL_BATTERY_ROUTES", hints)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()
        .map(Worker)
}

struct Row {
    bluetooth: bool,
    route: u8,
    device: Device,
}

fn parse(line: &str) -> Option<Row> {
    if line.len() > 512 {
        return None;
    }
    let mut fields = line.split('\t');
    let source = fields.next()?;
    if !matches!(source, "h" | "b") {
        return None;
    }
    let container = match fields.next()? {
        "" => None,
        s if s.len() == 32 => {
            let bytes = u128::from_str_radix(s, 16).ok()?.to_le_bytes();
            (bytes != [0; 16] && !(bytes[..8] == [0; 8] && bytes[8..] == [255; 8])).then_some(bytes)
        }
        _ => return None,
    };
    let route = fields.next()?.parse().ok()?;
    let kind = match fields.next()? {
        "mouse" => Kind::Mouse,
        "keyboard" => Kind::Keyboard,
        "pad" => Kind::Gamepad,
        "audio" => Kind::Headphones,
        "speaker" => Kind::Speaker,
        "mic" => Kind::Microphone,
        "pen" => Kind::Pen,
        "other" => Kind::Peripheral,
        _ => return None,
    };
    let value: u8 = fields.next()?.parse().ok()?;
    let level = match fields.next()? {
        "1" if value <= 100 => Level::Estimated(value),
        "0" if value <= 100 => Level::Percent(value),
        _ => return None,
    };
    let name = fields.next()?.trim();
    if fields.next().is_some() || name.is_empty() || name.contains(char::is_control) {
        return None;
    }
    Some(Row {
        bluetooth: source == "b",
        route,
        device: Device {
            kind,
            name: name.to_owned(),
            level,
            container,
        },
    })
}

pub(super) fn read(end: Instant, publish: &(dyn Fn(&[Device]) + Sync)) -> Batch {
    if Instant::now() >= end {
        return Batch {
            issue: Some(Issue::Incomplete),
            ..Default::default()
        };
    }
    let Some(mut worker) = start() else {
        // Portable/development copies without the helper retain the native paths.
        let mut result = hid::read(end, publish);
        result.issue = Some(Issue::ReaderUnavailable);
        return result;
    };
    let pipe = worker.0.stdout.take().expect("piped stdout");
    let mut result = Batch::default();
    let mut bluetooth = Vec::new();
    let mut hints = BTreeMap::new();
    let mut failed = false;
    thread::scope(|scope| {
        let (tx, rx) = mpsc::sync_channel(16);
        scope.spawn(move || {
            let lines = BufReader::new(pipe.take(MAX_BYTES)).lines();
            for line in lines.take(MAX_ROWS) {
                let Ok(line) = line else {
                    break;
                };
                if let Some(row) = parse(&line)
                    && tx.send(row).is_err()
                {
                    break;
                }
            }
        });
        loop {
            let Some(left) = end.checked_duration_since(Instant::now()) else {
                break;
            };
            match rx.recv_timeout(left) {
                Ok(row) => {
                    let device = row.device;
                    if row.bluetooth {
                        // Keep HID siblings. One BT view may describe the same physical device.
                        bluetooth.push(device);
                    } else {
                        if let Some(id) = device.container
                            && row.route > 0
                        {
                            hints.insert(u128::from_le_bytes(id), row.route);
                        }
                        publish(std::slice::from_ref(&device));
                        result.devices.push(device);
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    // EOF can precede the process signalled state by a scheduler tick.
                    while Instant::now() < end {
                        match worker.0.try_wait() {
                            Ok(Some(exit)) if exit.success() => return,
                            Ok(Some(exit)) => {
                                // Code 2 is a bounded, incomplete scan. Other
                                // exits include native exceptions before any HID row.
                                failed = exit.code() != Some(2);
                                break;
                            }
                            Ok(None) => thread::sleep(Duration::from_millis(2)),
                            Err(_) => break,
                        }
                    }
                    break;
                }
                Err(_) => break,
            }
        }
        result.issue = Some(Issue::Incomplete);
        // Unblock the pipe reader before the scoped thread is joined.
        drop(rx);
        let _ = worker.0.kill();
    });
    // Never overlap two readers on a receiver or repeat a successful query.
    // Reuse the remaining page budget if the worker crashed before producing HID.
    if failed && result.devices.is_empty() && Instant::now() < end {
        result = hid::read(end, publish);
        result.issue = Some(Issue::ReaderUnavailable);
    }
    for device in bluetooth {
        if let Some(id) = device.container
            && result.devices.iter().any(|d| d.container == Some(id))
        {
            continue;
        }
        result.devices.push(device);
    }
    if let Ok(mut current) = HINTS.lock() {
        *current = hints
            .into_iter()
            .take(32)
            .map(|(id, route)| format!("{id:032x}={route}"))
            .collect::<Vec<_>>()
            .join(",");
    }
    result.devices.sort_by(|a, b| a.name.cmp(&b.name));
    result
}
