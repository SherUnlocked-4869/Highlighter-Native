//! One worker per selected audio source. A normal stop returns the original
//! open file. Only the coordinator may promote it to a mixable stem, after
//! checking whether any video actually survived. Failures reach the HUD at
//! once, even while video output is blocked or paused.
use super::{
    audio::{MixTrack, Source},
    *,
};
mod start;
pub(super) use start::WorkerStart;

type Worker = (Source, u32, thread::JoinHandle<Option<partials::Input>>);

fn changed(status: &mut Status, source: Source, started: bool) {
    if !matches!(
        status.phase,
        PHASE_RECORDING | PHASE_PAUSED | PHASE_STOPPING
    ) {
        return;
    }
    if started {
        status.audio_tracks |= source.bit();
    } else {
        if source == Source::Application
            && status.audio_tracks & source.bit() != 0
            && status.audio_warning == 0
        {
            status.audio_warning = AUDIO_WARNING_APPLICATION_INTERRUPTED;
        }
        status.capture_failed |= source.bit();
        status.audio_tracks &= !source.bit();
    }
}

pub(super) fn report(source: Source, started: bool) {
    if let Ok(mut status) = recorder().status.lock() {
        changed(&mut status, source, started);
    }
}

struct WorkerGuard<'a> {
    source: Source,
    status: &'a Mutex<Status>,
    completed: bool,
}
impl Drop for WorkerGuard<'_> {
    fn drop(&mut self) {
        if !self.completed
            && let Ok(mut status) = self.status.lock()
        {
            changed(&mut status, self.source, false);
        }
    }
}

pub(super) fn capture_one(
    session: &Path,
    source: Source,
    status: &Mutex<Status>,
    capture: impl FnOnce(&mut fs::File) -> Result<(), String>,
) -> Option<partials::Input> {
    let mut guard = WorkerGuard {
        source,
        status,
        completed: false,
    };
    let mut input = partials::Input::start(session, source).ok()?;
    if let Err(error) = capture(&mut input.file) {
        if error == audio::WAVE_LIMIT
            && let Ok(mut status) = status.lock()
        {
            status.audio_warning = AUDIO_WARNING_WAVE_LIMIT;
        }
        return None;
    }
    guard.completed = true;
    Some(input)
}

#[derive(Default)]
pub(super) struct Group {
    workers: Vec<Worker>,
    failed: u8,
    startup: Arc<start::Gate>,
}

impl Group {
    pub fn start(
        session: &Path,
        requests: Vec<(audio::Route, u32)>,
        rec: &'static Recorder,
    ) -> Self {
        let mut group = Self::default();
        for (route, gain) in requests {
            let source = route.source();
            if rec.stop.load(Ordering::Acquire) {
                break;
            }
            let session = session.to_owned();
            let name = match source {
                Source::System => "highlighter-wasapi-system",
                Source::Application => "highlighter-wasapi-application",
                Source::Microphone => "highlighter-wasapi-mic",
            };
            let startup = group.startup.worker(source);
            let result = thread::Builder::new().name(name.into()).spawn(move || {
                capture_one(&session, source, &rec.status, |file| {
                    audio::capture(
                        file,
                        &route,
                        rec.stop.clone(),
                        rec.paused.clone(),
                        rec.clock.clone(),
                        &startup,
                    )
                })
            });
            match result {
                Ok(handle) => group.workers.push((source, gain, handle)),
                Err(_) => {
                    group.failed |= source.bit();
                    report(source, false);
                }
            }
        }
        group
    }

    pub fn prepare(&self, requested: u8, stop: &AtomicBool) -> u8 {
        self.startup.synchronize(requested & !self.failed, stop)
    }

    pub fn release(&self, active: u8, stamp: i64) -> u8 {
        self.startup.release(active, stamp)
    }

    #[cfg(test)]
    pub fn synthetic(inputs: Vec<(Source, Option<partials::Input>)>) -> Self {
        Self {
            workers: inputs
                .into_iter()
                .map(|(s, input)| (s, 100, thread::spawn(move || input)))
                .collect(),
            ..Self::default()
        }
    }

    pub fn join(mut self, has_video: bool) -> (Vec<MixTrack>, u8) {
        let mut complete = Vec::new();
        for (source, gain, worker) in self.workers {
            match worker.join() {
                Ok(Some(input)) if has_video => match input.complete() {
                    Ok(path) => complete.push(MixTrack { source, gain, path }),
                    Err(_) => self.failed |= source.bit(),
                },
                Ok(Some(input)) => drop(input),
                _ => self.failed |= source.bit(),
            }
        }
        (complete, self.failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_while_paused_preserves_the_other_live_input_and_does_not_unpause() {
        let mut s = Status {
            phase: PHASE_RECORDING,
            ..Default::default()
        };
        changed(&mut s, Source::System, true);
        changed(&mut s, Source::Microphone, true);
        assert_eq!((s.audio_tracks, s.capture_failed), (3, 0));
        s.phase = PHASE_PAUSED;
        changed(&mut s, Source::Microphone, false);
        assert_eq!(
            (s.phase, s.audio_tracks, s.capture_failed),
            (PHASE_PAUSED, 1, 2)
        );
        assert!(!s.audio_known);
        assert_eq!(unpack(pack(&s)), s);
        s.phase = PHASE_SAVED;
        changed(&mut s, Source::System, false);
        assert_eq!((s.audio_tracks, s.capture_failed), (1, 2));
    }
}
