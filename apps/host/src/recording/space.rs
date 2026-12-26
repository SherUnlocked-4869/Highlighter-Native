//! Low-frequency, advisory-only storage budget. Recording already occupies
//! space on the output volume. Reserve the final remux and track copies once,
//! then charge future growth to the actual volumes that need each copy.
use super::*;
mod sampling;
#[cfg(test)]
mod tests;
pub(super) use sampling::{Watch, view};

const AAC_BYTES_PER_SECOND: u64 = 160_000 / 8;
pub(super) const MAX_WAV_BYTES: u64 = u32::MAX as u64 + 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Limit {
    Output,
    Tracks,
    Wave,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum View {
    #[default]
    Waiting,
    Unknown,
    TrackUnavailable,
    Remaining(Limit, u64),
}

impl View {
    pub fn label(self) -> String {
        use platform_win::locale::tr;
        let Self::Remaining(limit, seconds) = self else {
            return tr(match self {
                Self::Waiting => "正在估算可录时长",
                Self::TrackUnavailable => "分轨目录不可用",
                _ => "可录时长未知",
            })
            .to_owned();
        };
        let kind = tr(match limit {
            Limit::Output => "录制盘余量",
            Limit::Tracks => "分轨盘余量",
            Limit::Wave => "WAV 时长余量",
        });
        let minutes = seconds / 60;
        let unit = tr("分钟");
        if minutes == 0 {
            format!("{kind} < 1 {unit}")
        } else {
            format!("{kind} ≈ {minutes} {unit}")
        }
    }

    pub fn warn(self) -> bool {
        matches!(self, Self::TrackUnavailable | Self::Remaining(_, 0..=300))
    }
}

#[derive(Clone, Copy, Default)]
struct Audio {
    /// File bytes to duplicate into RecordingTracks when publishing.
    bytes: u64,
    /// Actual decoded format of each live WAV, including muted silence.
    rate: u64,
    /// Failed capture spools may need independent copies on the output disk.
    salvage: u64,
    /// Time to the first RIFF size limit among the active tracks.
    wave_seconds: Option<u64>,
}

impl Audio {
    fn add(&mut self, bytes: u64, rate: u64) {
        self.bytes = self.bytes.saturating_add(bytes);
        self.rate = self.rate.saturating_add(rate);
        let remaining = MAX_WAV_BYTES.saturating_sub(bytes) / rate;
        self.wave_seconds = Some(remaining.min(self.wave_seconds.unwrap_or(u64::MAX)));
    }
}

#[derive(Clone, Copy)]
enum Storage {
    OutputOnly,
    SameVolume { available: u64 },
    OtherVolume { available: u64 },
    Unavailable,
    Unknown,
}

struct Sample {
    elapsed: Duration,
    video: u64,
    audio: Audio,
    free: u64,
    tracks: Storage,
}

#[derive(Default)]
struct Monitor {
    previous: Option<(Duration, u64, u64)>,
}

impl Monitor {
    fn update(&mut self, s: Sample) -> View {
        let initializing = self.previous.is_none();
        let rate = self.previous.and_then(|(elapsed, video, rate)| {
            let delta = s.elapsed.checked_sub(elapsed)?.as_millis() as u64;
            let bytes = s.video.checked_sub(video)?;
            if delta < 1_000 || bytes == 0 {
                return None;
            }
            let recent = bytes.saturating_mul(1000).div_ceil(delta);
            Some(recent.max((rate.saturating_add(recent)) / 2))
        });
        self.previous = Some((s.elapsed, s.video, rate.unwrap_or_default()));

        // The staged completed.mp4 becomes the final file by renaming. Reserve
        // one copy with 5% container overhead, not a second copy after rename.
        let padded = |n: u64| n.saturating_add(n.div_ceil(20));
        let aac = if s.audio.rate == 0 {
            0
        } else {
            AAC_BYTES_PER_SECOND
        };
        let mut reserve = padded(
            s.video
                .saturating_add(aac.saturating_mul(s.elapsed.as_secs())),
        )
        .saturating_add(s.audio.salvage);
        let mut free = s.free;
        let mut track_time = None;
        let mut wav_copies = 1;
        let mut missing = None;
        match s.tracks {
            Storage::OutputOnly => {}
            Storage::SameVolume { available } => {
                free = free.min(available);
                reserve = reserve.saturating_add(s.audio.bytes);
                wav_copies = 2;
            }
            Storage::OtherVolume { available } => {
                track_time = available
                    .saturating_sub(s.audio.bytes)
                    .checked_div(s.audio.rate);
            }
            Storage::Unavailable => missing = Some(View::TrackUnavailable),
            Storage::Unknown => missing = Some(View::Unknown),
        }
        if free <= reserve {
            return View::Remaining(Limit::Output, 0);
        }
        if track_time == Some(0) {
            return View::Remaining(Limit::Tracks, 0);
        }
        // Known imminent format limits still matter if the volume goes away.
        if let Some(seconds) = s.audio.wave_seconds.filter(|s| *s <= 300) {
            if rate.is_none() || missing.is_some() {
                return View::Remaining(Limit::Wave, seconds);
            }
        }
        if let Some(failure) = missing {
            return failure;
        }
        let Some(rate) = rate else {
            return if initializing { View::Waiting } else { View::Unknown };
        };
        let growth = rate
            .saturating_add(s.audio.rate.saturating_mul(wav_copies))
            .saturating_add(padded(rate.saturating_add(aac)));
        let mut first = (Limit::Output, (free - reserve) / growth);
        for (kind, time) in [
            (Limit::Tracks, track_time),
            (Limit::Wave, s.audio.wave_seconds),
        ] {
            if let Some(time) = time
                && time < first.1
            {
                first = (kind, time);
            }
        }
        View::Remaining(first.0, first.1)
    }
}
