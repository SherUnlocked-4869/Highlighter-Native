//! Rendezvous before starting the active clock. A slow virtual audio
//! activation must not remove the beginning of a take or cause a microphone
//! to start early. The clients and their buffers stay on their own MTA.
use super::*;

const CHECK: Duration = Duration::from_millis(20);
// Includes the 5s process activation deadline. Other ready inputs can still
// start if one endpoint never finishes preparing.
const PREPARE: Duration = Duration::from_millis(5500);
const START: Duration = Duration::from_millis(500);

#[derive(Default)]
struct State {
    prepared: u8,
    started: u8,
    failed: u8,
    // Frozen decisions: no late worker may join a take already in progress.
    launch: Option<u8>,
    recording: Option<(u8, i64)>,
}

#[derive(Default)]
pub(super) struct Gate {
    state: Mutex<State>,
    changed: Condvar,
}

impl Gate {
    pub fn worker(self: &Arc<Self>, source: Source) -> WorkerStart {
        WorkerStart {
            gate: self.clone(),
            bit: source.bit(),
        }
    }

    fn wait<'a>(
        &self,
        mut state: std::sync::MutexGuard<'a, State>,
        stop: &AtomicBool,
        timeout: Duration,
        ready: impl Fn(&State) -> bool,
    ) -> std::sync::MutexGuard<'a, State> {
        let deadline = Instant::now() + timeout;
        while !ready(&state) && !stop.load(Ordering::Acquire) {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            state = self
                .changed
                .wait_timeout(state, remaining.min(CHECK))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        state
    }

    pub fn synchronize(&self, requested: u8, stop: &AtomicBool) -> u8 {
        self.collect(requested, stop, PREPARE, START)
    }

    fn collect(&self, requested: u8, stop: &AtomicBool, prepare: Duration, start: Duration) -> u8 {
        let lock = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut state = self.wait(lock, stop, prepare, |s| {
            requested & !(s.prepared | s.failed) == 0
        });
        let allowed = if stop.load(Ordering::Acquire) {
            0
        } else {
            requested & state.prepared & !state.failed
        };
        state.launch = Some(allowed);
        self.changed.notify_all();
        let state = self.wait(state, stop, start, |s| {
            allowed & !(s.started | s.failed) == 0
        });
        if stop.load(Ordering::Acquire) {
            0
        } else {
            allowed & state.started & !state.failed
        }
    }

    pub fn release(&self, active: u8, stamp: i64) -> u8 {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let active = if stamp > 0 {
            active & state.started & !state.failed
        } else {
            0
        };
        state.recording = Some((active, stamp));
        self.changed.notify_all();
        active
    }
}

pub(in crate::recording) struct WorkerStart {
    gate: Arc<Gate>,
    bit: u8,
}

impl WorkerStart {
    // No client starts capturing while another is waiting on COM activation.
    pub fn prepared(&self, stop: &AtomicBool) -> Result<(), String> {
        let mut state = self.gate.state.lock().unwrap_or_else(|e| e.into_inner());
        state.prepared |= self.bit;
        self.gate.changed.notify_all();
        let state = self
            .gate
            .wait(state, stop, PREPARE + START, |s| s.launch.is_some());
        if !stop.load(Ordering::Acquire)
            && state.launch.is_some_and(|mask| mask & self.bit != 0)
            && state.recording.is_none()
        {
            Ok(())
        } else {
            Err("audio preparation cancelled".to_owned())
        }
    }

    // The coordinator publishes the timestamp only after every live client
    // has started. Discard packets beginning before it, including straddlers.
    pub fn started(&self, stop: &AtomicBool) -> Result<i64, String> {
        let mut state = self.gate.state.lock().unwrap_or_else(|e| e.into_inner());
        state.started |= self.bit;
        self.gate.changed.notify_all();
        let mut state = self
            .gate
            .wait(state, stop, START + CHECK * 10, |s| s.recording.is_some());
        if let Some((mask, stamp)) = state.recording
            && mask & self.bit != 0
            && stamp > 0
            && !stop.load(Ordering::Acquire)
        {
            Ok(stamp)
        } else {
            state.failed |= self.bit;
            Err("audio start cancelled".to_owned())
        }
    }
}

impl Drop for WorkerStart {
    fn drop(&mut self) {
        let mut state = self.gate.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.recording.is_none() {
            state.failed |= self.bit;
            self.gate.changed.notify_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_activation_blocks_the_clock_and_neither_input_writes_before_release() {
        let gate = Arc::new(Gate::default());
        let stop = AtomicBool::new(false);
        let mic = gate.worker(Source::Microphone);
        let app = gate.worker(Source::Application);
        thread::scope(|threads| {
            let microphone = threads.spawn(|| {
                mic.prepared(&stop).unwrap();
                mic.started(&stop).unwrap()
            });
            let application = threads.spawn(|| {
                thread::sleep(Duration::from_millis(20));
                app.prepared(&stop).unwrap();
                app.started(&stop).unwrap()
            });
            let live = gate.synchronize(3, &stop);
            assert_eq!(live, 3);
            assert!(!microphone.is_finished() && !application.is_finished());
            assert_eq!(gate.release(live, 20_000_000), 3);
            assert_eq!(microphone.join().unwrap(), 20_000_000);
            assert_eq!(application.join().unwrap(), 20_000_000);
        });
    }

    #[test]
    fn rejected_app_lets_the_mic_start_without_permitting_another_playback_input() {
        let gate = Arc::new(Gate::default());
        let stop = AtomicBool::new(false);
        drop(gate.worker(Source::Application));
        let mic = gate.worker(Source::Microphone);
        thread::scope(|threads| {
            let microphone = threads.spawn(|| {
                mic.prepared(&stop).unwrap();
                mic.started(&stop).unwrap()
            });
            let live = gate.synchronize(3, &stop);
            assert_eq!(live, AUDIO_TRACK_MIC);
            assert_eq!(gate.release(live, 3), AUDIO_TRACK_MIC);
            assert_eq!(microphone.join().unwrap(), 3);
        });
        assert!(gate.worker(Source::Application).prepared(&stop).is_err());
    }

    #[test]
    fn silent_take_stop_and_late_workers_do_not_reopen_a_frozen_gate() {
        for (requested, cancelled) in [(0, false), (3, true), (1, false)] {
            let gate = Arc::new(Gate::default());
            let stop = AtomicBool::new(cancelled);
            let worker = gate.worker(Source::Application);
            let live = gate.collect(requested, &stop, Duration::ZERO, Duration::ZERO);
            assert_eq!(live, 0);
            assert_eq!(gate.release(live, 100), 0);
            assert!(worker.prepared(&stop).is_err());
            assert!(worker.started(&stop).is_err());
        }
    }
}
