//! Decide what is publishable after WGC and the encoder have stopped. An
//! encoder can fail in write_all on its very first frame, after audio has
//! already been captured. A user discard always wins over error recovery.
use super::*;

pub(super) const AUDIO_ONLY: &str = "no-complete-frame";

pub(super) struct End {
    pub discard: bool,
    pub user_stop: bool,
    pub frames: u64,
    pub encoded: bool,
    pub disk_failure: bool,
    pub failure: Option<u8>,
    pub interrupt: Option<u8>,
}

pub(super) enum Outcome {
    Cancelled,
    Failed {
        code: u8,
        project: Option<(PathBuf, u8)>,
    },
    Publish {
        tracks: Vec<audio::MixTrack>,
        failed: u8,
    },
}

impl End {
    pub fn settle(self, session: &Path, inputs: inputs::Group, status: &Mutex<Status>) -> Outcome {
        let cancelled = self.discard
            || (self.frames == 0
                && self.failure.is_none()
                && self.interrupt.is_none()
                && !self.disk_failure
                && (self.user_stop || self.encoded));
        if cancelled {
            inputs.join(false);
            discard_session(session);
            return Outcome::Cancelled;
        }
        let video = session.join(VIDEO_PART_NAME);
        let has_video =
            self.frames > 0 && fs::metadata(&video).is_ok_and(|m| m.is_file() && m.len() > 0);
        let (tracks, failed) = inputs.join(has_video);
        if failed != 0 || !has_video {
            // No video means no automatic mixing or project registration.
            // Even cleanly stopped inputs then keep the original capture
            // claim and are rescued as independent, validated copies.
            let report = partials::rescue(session);
            if let Ok(mut current) = status.lock() {
                current.capture_failed = failed;
                current.partial_audio = report.saved;
                current.partial_pending = report.pending;
            }
        }
        if has_video && self.encoded && self.failure.is_none() {
            return Outcome::Publish { tracks, failed };
        }
        let error = self
            .failure
            .or(self.interrupt.filter(|_| self.frames == 0))
            .unwrap_or(ERROR_ENCODER);
        let code = if error == ERROR_ENCODER && self.disk_failure {
            ERROR_DISK
        } else {
            error
        };
        let project = if has_video {
            let mask = tracks
                .iter()
                .fold(0u8, |bits, track| bits | track.source.bit());
            preserve_session(session).map(|path| (path, mask))
        } else {
            // A container header left by a broken pipe is not a video.
            // If actual frames were written and metadata is temporarily
            // unavailable, allow that file to be rediscovered on retry.
            if self.frames == 0
                && !partials::SPOOL
                    .iter()
                    .any(|name| session.join(name).try_exists().unwrap_or(true))
            {
                discard_session(session);
            } else {
                if self.frames == 0 {
                    let _ = fs::File::create_new(session.join(AUDIO_ONLY));
                }
                // If moving fails the recovery scanner also reads .recording.
                let _ = preserve_session(session);
            }
            None
        };
        Outcome::Failed { code, project }
    }
}
