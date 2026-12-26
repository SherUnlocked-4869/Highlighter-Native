//! One worker per selected audio source. Only its own completion promotes a
//! provisional WAV into a mixable stem. The HUD sees failures immediately,
//! including while video output is blocked or paused.
use super::{
    audio::{MixTrack, Source},
    *,
};

type Worker = (Source, thread::JoinHandle<Option<MixTrack>>);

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
    gain: u32,
    status: &Mutex<Status>,
    capture: impl FnOnce(&mut fs::File) -> Result<(), String>,
) -> Option<MixTrack> {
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
    let path = input.complete().ok()?;
    guard.completed = true;
    Some(MixTrack { source, gain, path })
}

#[derive(Default)]
pub(super) struct Group {
    workers: Vec<Worker>,
    failed: u8,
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
            let result = thread::Builder::new().name(name.into()).spawn(move || {
                capture_one(&session, source, gain, &rec.status, |file| {
                    audio::capture(
                        file,
                        &route,
                        rec.stop.clone(),
                        rec.paused.clone(),
                        rec.clock.clone(),
                    )
                })
            });
            match result {
                Ok(handle) => group.workers.push((source, handle)),
                Err(_) => {
                    group.failed |= source.bit();
                    report(source, false);
                }
            }
        }
        group
    }

    pub fn join(mut self) -> (Vec<MixTrack>, u8) {
        let mut complete = Vec::new();
        for (source, worker) in self.workers {
            match worker.join() {
                Ok(Some(track)) => complete.push(track),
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
