//! Source timestamps share the audio/video active clock. Keep the in-memory
//! list authoritative for a live save, plus a small crash-recovery journal.
//! No writer is started until a user actually marks a recording.
use super::*;
use std::sync::mpsc::{self, SyncSender};

const JOURNAL: &str = "markers-v1.json";
pub(super) const LIMIT: usize = 256;
const MAX_BYTES: u64 = 8 * 1024;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Summary {
    pub count: usize,
    pub volatile: bool,
}

pub(super) struct Track {
    path: PathBuf,
    times: Vec<u64>,
    writer: Option<(SyncSender<u64>, thread::JoinHandle<()>)>,
    volatile: Arc<AtomicBool>,
}

impl Track {
    pub fn new(session: &Path) -> Self {
        Self {
            path: session.join(JOURNAL),
            times: Vec::new(),
            writer: None,
            volatile: Arc::new(AtomicBool::new(false)),
        }
    }

    fn schedule(&mut self, at: u64) -> io::Result<()> {
        if self.writer.is_none() {
            let (tx, rx) = mpsc::sync_channel::<u64>(LIMIT);
            let path = self.path.clone();
            let mut times = self.times.clone();
            let failed = self.volatile.clone();
            let task = thread::Builder::new()
                .name("recording-markers".into())
                .spawn(move || {
                    let mut written = false;
                    while let Ok(time) = rx.recv() {
                        times.push(time);
                        times.extend(rx.try_iter());
                        let success = serde_json::to_vec(&times).is_ok_and(|data| {
                            publication::atomic_write(&path, &data, written).is_ok()
                        });
                        written |= success;
                        failed.store(!success, Ordering::Release);
                    }
                })?;
            self.writer = Some((tx, task));
        }
        // Both the whole recording and the channel are bounded by LIMIT.
        self.writer
            .as_ref()
            .unwrap()
            .0
            .try_send(at)
            .map_err(io::Error::other)
    }

    fn add(&mut self, at: u64) {
        if self.times.len() >= LIMIT || self.times.last().is_some_and(|&last| last >= at) {
            return;
        }
        if self.schedule(at).is_err() {
            self.volatile.store(true, Ordering::Release);
        }
        self.times.push(at);
    }

    fn summary(&self) -> Summary {
        Summary {
            count: self.times.len(),
            volatile: self.volatile.load(Ordering::Acquire),
        }
    }

    // Only the recording worker joins, outside both the status and track locks.
    pub fn finish(mut self, elapsed: Duration) -> Vec<u64> {
        if let Some((tx, task)) = self.writer.take() {
            drop(tx);
            let _ = task.join();
        }
        bound(&mut self.times, millis(elapsed));
        self.times
    }
}

fn millis(elapsed: Duration) -> u64 {
    elapsed.as_millis().min(u128::from(u64::MAX)) as u64
}

fn time(phase: u8, stopped: bool, paused: bool, clock: &ActiveClock) -> Option<u64> {
    if phase != PHASE_RECORDING || stopped || paused {
        return None;
    }
    let state = clock.state.lock().ok()?;
    state.active_at(Instant::now()).map(millis)
}

pub(super) fn mark() {
    let rec = recorder();
    let Ok(status) = rec.status.lock() else {
        return;
    };
    if let Some(at) = time(
        status.phase,
        rec.stop.load(Ordering::Acquire),
        rec.paused.load(Ordering::Acquire),
        &rec.clock,
    ) && let Ok(mut active) = rec.markers.lock()
        && let Some(track) = active.as_mut()
    {
        track.add(at);
    }
}

pub(super) fn summary() -> Summary {
    recorder()
        .markers
        .lock()
        .ok()
        .and_then(|active| active.as_ref().map(Track::summary))
        .unwrap_or_default()
}

pub(super) fn valid(times: &[u64]) -> bool {
    times.len() <= LIMIT && times.windows(2).all(|w| w[0] < w[1])
}

/// A late click can outlive the last complete encoded frame. Never move it
/// onto an earlier, unrelated frame. A recovered file is bounded after probe.
pub(super) fn bound(times: &mut Vec<u64>, duration_ms: u64) {
    times.truncate(times.partition_point(|&t| t < duration_ms));
}

pub(super) fn recover(session: &Path) -> Vec<u64> {
    let path = session.join(JOURNAL);
    let read = || -> Option<Vec<u64>> {
        let meta = fs::symlink_metadata(&path).ok()?;
        if !meta.is_file() || meta.len() > MAX_BYTES {
            return None;
        }
        let mut bytes = Vec::new();
        fs::File::open(path)
            .ok()?
            .take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() as u64 > MAX_BYTES {
            return None;
        }
        let times: Vec<u64> = serde_json::from_slice(&bytes).ok()?;
        valid(&times).then_some(times)
    };
    read().unwrap_or_default()
}

pub(super) fn remove_completed(session: &Path, saved: &[u64], duration: u64) {
    let mut times = recover(session);
    if !times.is_empty() {
        bound(&mut times, duration);
        if times == saved {
            let _ = fs::remove_file(session.join(JOURNAL));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Sample(PathBuf);

    impl Sample {
        fn new() -> Self {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .canonicalize()
                .unwrap()
                .join(format!(".tmp-markers-{}", projects::unique_id(&[])));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Sample {
        fn drop(&mut self) {
            let _ = fs::remove_file(self.0.join(JOURNAL));
            let _ = fs::remove_dir(&self.0);
        }
    }

    #[test]
    fn journal_is_lazy_ordered_bounded_and_recoverable_before_publication() {
        let dir = Sample::new();
        let mut track = Track::new(&dir.0);
        assert!(!track.path.exists() && track.writer.is_none());
        for i in 0..LIMIT + 5 {
            track.add(i as u64 * 10);
            track.add(i as u64 * 10);
            track.add(0);
        }
        assert_eq!(track.summary().count, LIMIT);
        let saved = track.finish(Duration::from_millis(31));
        assert_eq!(saved, [0, 10, 20, 30]);
        let recovered = recover(&dir.0);
        assert_eq!(recovered.len(), LIMIT);
        assert_eq!(recovered.last(), Some(&2550));
        remove_completed(&dir.0, &[1], 31);
        assert_eq!(recover(&dir.0), recovered);
        remove_completed(&dir.0, &saved, 31);
        assert!(!dir.0.join(JOURNAL).exists());
    }

    #[test]
    fn failed_or_invalid_checkpoint_does_not_overwrite_foreign_data_or_lose_live_markers() {
        let dir = Sample::new();
        let file = dir.0.join(JOURNAL);
        fs::write(&file, b"foreign").unwrap();
        let mut track = Track::new(&dir.0);
        let failed = track.volatile.clone();
        track.add(100);
        track.add(260);
        assert_eq!(track.finish(Duration::from_millis(260)), [100]);
        assert!(failed.load(Ordering::Acquire));
        assert_eq!(fs::read(&file).unwrap(), b"foreign");
        for invalid in [
            b"[5,4]".to_vec(),
            b"[1,1]".to_vec(),
            vec![0; MAX_BYTES as usize + 1],
            serde_json::to_vec(&(0..=LIMIT).collect::<Vec<_>>()).unwrap(),
        ] {
            fs::write(&file, invalid).unwrap();
            assert!(recover(&dir.0).is_empty());
        }
        let old: Project = serde_json::from_str(r#"{"id":"a","path":"b","name":"c"}"#).unwrap();
        assert!(old.markers_ms.is_empty());
        assert!(!serde_json::to_string(&old).unwrap().contains("markers_ms"));
    }

    #[test]
    fn paused_wall_time_is_excluded_and_only_recording_accepts_markers() {
        let clock = ActiveClock::new();
        for phase in [
            PHASE_IDLE,
            PHASE_STARTING,
            PHASE_PAUSED,
            PHASE_STOPPING,
            PHASE_SAVED,
            PHASE_ERROR,
        ] {
            assert_eq!(time(phase, false, false, &clock), None);
        }
        assert_eq!(time(PHASE_RECORDING, true, false, &clock), None);
        assert_eq!(time(PHASE_RECORDING, false, true, &clock), None);
        clock.pause();
        assert_eq!(time(PHASE_RECORDING, false, false, &clock), None);
        clock.resume();
        assert!(time(PHASE_RECORDING, false, false, &clock).is_some());

        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut state = ClockState {
            accumulated: Duration::ZERO,
            active_since: Some(start),
        };
        assert_eq!(state.active_at(at(123)).map(millis), Some(123));
        state.pause_at(at(150));
        state.pause_at(at(205));
        assert_eq!(state.active_at(at(711)), None);
        state.resume_at(at(1000));
        state.resume_at(at(1400));
        assert_eq!(state.active_at(at(1603)).map(millis), Some(753));
        state.pause_at(at(1700));
        state.resume_at(at(3200));
        assert_eq!(state.active_at(at(3402)).map(millis), Some(1052));
    }
}
