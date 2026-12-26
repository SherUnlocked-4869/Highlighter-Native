//! A single slow filesystem query must never stall the writer, bar or stop.
//! Each session has a revocable view. Old results cannot affect the next take.
use super::*;
use std::{
    os::windows::fs::OpenOptionsExt,
    sync::mpsc::{self, RecvTimeoutError},
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ADD_SUBDIRECTORY, FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY, GetDiskFreeSpaceExW,
    GetVolumeNameForVolumeMountPointW, GetVolumePathNameW,
};

static CURRENT: Mutex<Option<Arc<Session>>> = Mutex::new(None);
static BUSY: AtomicBool = AtomicBool::new(false);
const INTERVAL: Duration = Duration::from_secs(5);

struct Probe;
impl Drop for Probe {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::Release);
    }
}

#[derive(Default)]
struct Session {
    done: AtomicBool,
    view: Mutex<View>,
}

pub(in crate::recording) struct Watch {
    owner: Arc<Session>,
    stop: mpsc::Sender<()>,
}

pub(in crate::recording) fn view() -> View {
    CURRENT
        .lock()
        .ok()
        .and_then(|v| v.as_ref().and_then(|s| s.view.lock().ok().map(|v| *v)))
        .unwrap_or_default()
}

impl Watch {
    pub fn start(rec: &'static Recorder, dir: &Path, requested: u8) -> Self {
        let owner = Arc::new(Session::default());
        let (stop, receiver) = mpsc::channel();
        *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = Some(owner.clone());
        let session = dir.to_owned();
        let state = owner.clone();
        let worker = thread::Builder::new()
            .name("highlighter-recording-space".into())
            .spawn(move || {
                let mut monitor = Monitor::default();
                let active = || {
                    !state.done.load(Ordering::Acquire)
                        && !rec.stop.load(Ordering::Acquire)
                        && !rec.paused.load(Ordering::Acquire)
                };
                poll(receiver, INTERVAL, active, || {
                    // At most one outstanding probe, including a slow path
                    // reached by an earlier session which has since stopped.
                    let result = if !BUSY.swap(true, Ordering::AcqRel) {
                        let _busy = Probe;
                        sample(rec, &session, requested, active)
                            .map(|v| monitor.update(v))
                            .unwrap_or(View::Unknown)
                    } else {
                        View::Unknown
                    };
                    if active() {
                        *state.view.lock().unwrap_or_else(|e| e.into_inner()) = result;
                    }
                });
            });
        if worker.is_err() {
            *owner.view.lock().unwrap_or_else(|e| e.into_inner()) = View::Unknown;
        }
        Self { owner, stop }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.owner.done.store(true, Ordering::Release);
        let _ = self.stop.send(());
        let mut current = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
        if current
            .as_ref()
            .is_some_and(|s| Arc::ptr_eq(s, &self.owner))
        {
            *current = None;
        }
    }
}

pub(super) fn poll(
    receiver: mpsc::Receiver<()>,
    interval: Duration,
    active: impl Fn() -> bool,
    mut read: impl FnMut(),
) {
    while receiver.recv_timeout(interval) == Err(RecvTimeoutError::Timeout) {
        if active() {
            read();
        }
    }
}

fn available(path: &Path) -> Option<u64> {
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([92, 0]).collect();
    let mut free = 0u64;
    // Use the current user's free bytes so a quota is respected too.
    (unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut free, null_mut(), null_mut()) } != 0)
        .then_some(free)
}

fn volume(path: &Path) -> Option<[u16; 64]> {
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut mount = vec![0u16; 32768];
    let mut id = [0u16; 64];
    // Drive letters can point at the same volume and mounted folders can
    // cross volumes. Unsupported shares must remain unknown.
    unsafe {
        if GetVolumePathNameW(path.as_ptr(), mount.as_mut_ptr(), mount.len() as u32) == 0
            || GetVolumeNameForVolumeMountPointW(mount.as_ptr(), id.as_mut_ptr(), id.len() as u32)
                == 0
        {
            return None;
        }
    }
    Some(id)
}

fn track_storage(output: &Path, active: impl Fn() -> bool) -> Storage {
    let Ok(root) = crate::settings::data_root() else {
        return Storage::Unavailable;
    };
    let folder = root.join("RecordingTracks");
    // RecordingTracks is created lazily. Query the parent in a fresh setup
    // without creating folders or probe files during recording.
    let path = match folder.try_exists() {
        Ok(true) => &folder,
        Ok(false) => &root,
        Err(_) => return Storage::Unavailable,
    };
    if !active()
        || !path.is_dir()
        || fs::OpenOptions::new()
            .access_mode(FILE_LIST_DIRECTORY | FILE_ADD_SUBDIRECTORY)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)
            .is_err()
    {
        return Storage::Unavailable;
    }
    let Some(available) = available(path) else {
        return Storage::Unavailable;
    };
    if !active() {
        return Storage::Unknown;
    }
    match (volume(output), volume(path)) {
        (Some(a), Some(b)) if a == b => Storage::SameVolume { available },
        (Some(_), Some(_)) => Storage::OtherVolume { available },
        _ => Storage::Unknown,
    }
}

fn sample(rec: &Recorder, dir: &Path, requested: u8, active: impl Fn() -> bool) -> Option<Sample> {
    let (running, failed) = {
        let state = rec.status.lock().ok()?;
        if state.phase != PHASE_RECORDING {
            return None;
        }
        (state.audio_tracks, state.capture_failed)
    };
    if (running | failed) & requested != requested {
        return None;
    }
    let video = fs::File::open(dir.join(VIDEO_PART_NAME))
        .ok()?
        .metadata()
        .ok()?
        .len();
    let elapsed = rec.clock.elapsed();
    let mut audio = Audio::default();
    for i in 0..2 {
        if !active() {
            return None;
        }
        let path = dir.join(partials::SPOOL[i]);
        if running & (1 << i) != 0 {
            let mut file = fs::File::open(path).ok()?;
            let bytes = file.metadata().ok()?.len();
            // Our provisional header starts with RIFF, WAVE, fmt and this
            // endpoint's actual nAvgBytesPerSec, including when muted.
            let mut header = [0u8; 32];
            file.read_exact(&mut header).ok()?;
            let rate = u64::from(u32::from_le_bytes(header[28..32].try_into().ok()?));
            if rate == 0 || &header[..4] != b"RIFF" || &header[8..16] != b"WAVEfmt " {
                return None;
            }
            audio.add(bytes, rate);
        } else if failed & (1 << i) != 0 && path.try_exists().ok()? {
            audio.salvage = audio.salvage.saturating_add(fs::metadata(path).ok()?.len());
        }
    }
    if !active() {
        return None;
    }
    let free = available(dir)?;
    let tracks = if audio.rate == 0 {
        Storage::OutputOnly
    } else {
        if !active() {
            return None;
        }
        track_storage(dir, active)
    };
    Some(Sample {
        video,
        elapsed,
        audio,
        free,
        tracks,
    })
}
