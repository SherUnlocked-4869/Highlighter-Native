//! Keep the sampling position with the actual decoded preview. A UI clock
//! can be ahead of it and any number of decoded frames may be dropped.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameSource((u64, crate::file_identity::Identity));

const CHANGED: &str = "原片已变更或不可用，请重新打开录制项目";

impl FrameSource {
    pub(crate) fn reference_key(self, id: &str) -> Result<String, &'static str> {
        let (bytes, stamp) = self.0;
        stamp.anchor(id, bytes)
    }

    /// Resolving a task must never discover new videos or rewrite the
    /// recording history. A timestamp alone is not a marker identity.
    pub(crate) fn marker_preview(key: &str, at: u64) -> Result<Vec<u8>, &'static str> {
        const GONE: &str = "录屏标记已删除，或原片已变更、移动或无法访问";
        let (id, _) = key.split_once('|').ok_or(GONE)?;
        let project = {
            let _lock = lock_with_timeout(PROJECT_LOCK_MS)?;
            let index = crate::settings::data_root()
                .map_err(|_| GONE)?
                .join(STORE_FILE);
            read_store(&index)?
                .projects
                .into_iter()
                .find(|p| p.id == id && valid_marker(p, at))
                .ok_or(GONE)?
        };
        crate::todo::ingress::local_file(&project.path)?;
        let source = Self::read(&project.path).map_err(|_| GONE)?;
        if source.reference_key(id)? != key {
            return Err(GONE);
        }
        source.at(at).png(&project.path)
    }

    pub(super) fn locked(path: &Path) -> Result<(Self, fs::File), &'static str> {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        let file = fs::File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .map_err(|_| CHANGED)?;
        let id = crate::file_identity::Identity::read(&file, false).map_err(|_| CHANGED)?;
        Ok((Self(id), file))
    }

    pub fn read(target: &str) -> Result<Self, &'static str> {
        Self::locked(&valid_media_path(target)?).map(|(id, _)| id)
    }

    /// Keep the analyzed file stable until the preview has acquired its
    /// own guard, or until the proposed edits have been applied.
    pub fn hold_if_current(self, target: &str) -> Result<impl Send + use<>, &'static str> {
        let (actual, file) = Self::locked(&valid_media_path(target)?)?;
        if self != actual {
            return Err(CHANGED);
        }
        Ok(file)
    }

    pub fn at(self, time: u64) -> FramePoint {
        FramePoint {
            source: self,
            start: time,
            fps: 0,
            number: 0,
        }
    }
}

fn valid_marker(project: &Project, at: u64) -> bool {
    !project.removed
        && (project.duration_ms == 0 || at < project.duration_ms)
        && project.markers_ms.binary_search(&at).is_ok()
}

#[test]
fn task_marker_must_still_exist_on_the_same_recording() {
    let mut project = Project {
        duration_ms: 6_000,
        markers_ms: vec![0, 2_475, 6_000],
        ..Default::default()
    };
    assert!(valid_marker(&project, 0));
    assert!(valid_marker(&project, 2_475));
    assert!(!valid_marker(&project, 2_476));
    assert!(!valid_marker(&project, 6_000));
    project.removed = true;
    assert!(!valid_marker(&project, 2_475));
    let a = FrameSource((12, Default::default()));
    let b = FrameSource((13, Default::default()));
    let key = a.reference_key("rec-123").unwrap();
    assert_ne!(key, b.reference_key("rec-123").unwrap());
    assert_ne!(key, a.reference_key("rec-456").unwrap());
    assert!(a.reference_key(r"C:\private\video.mp4").is_err());
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FramePoint {
    pub source: FrameSource,
    pub(super) start: u64,
    pub(super) fps: u32,
    pub(super) number: u64,
}

pub(super) fn grid(fps: u32) -> String {
    format!("fps={fps}:start_time=0")
}

fn sample(start: u64, fps: u32, number: u64) -> (u64, Option<String>) {
    if fps == 0 {
        return (start, None);
    }
    // Seek by whole seconds so the grid stays aligned. Replay the last
    // second as pre-roll for the fps filter, never the whole recording.
    let seconds = (number / u64::from(fps)).saturating_sub(1);
    let skip = number - seconds * u64::from(fps);
    let seek = start.saturating_add(seconds.saturating_mul(1000));
    (
        seek,
        Some(format!(
            "{},trim=start_frame={skip},setpts=PTS-STARTPTS",
            grid(fps)
        )),
    )
}

impl FramePoint {
    pub fn time_ms(self) -> u64 {
        self.start
            .saturating_add(self.number.saturating_mul(1000) / u64::from(self.fps.max(1)))
    }

    pub fn png(self, target: &str) -> Result<Vec<u8>, &'static str> {
        let path = valid_media_path(target)?;
        let (current, _lock) = FrameSource::locked(&path)?;
        if self.source != current {
            return Err(CHANGED);
        }
        let (seek, filter) = sample(self.start, self.fps, self.number);
        extract(&path, seek, filter)
    }
}

#[test]
fn preview_grid_keeps_subsecond_origin_and_bounded_preroll() {
    assert_eq!(sample(480, 0, 0), (480, None));
    for fps in [1u32, 12, 24, 30] {
        for frame in [0u64, 1, 11, 12, 13, 125, 240_009] {
            let (seek, filter) = sample(483, fps, frame);
            let skip = frame - (seek - 483) / 1000 * u64::from(fps);
            assert!(skip < u64::from(fps) * 2);
            assert!(filter.unwrap().contains(&format!("start_frame={skip},")));
            assert_eq!(
                seek + skip * 1000 / u64::from(fps),
                483 + frame * 1000 / u64::from(fps)
            );
        }
    }
}

#[test]
#[ignore = "requires HIGHLIGHTER_TEST_FFMPEG and a generated 160x90 numbered testsrc clip"]
fn numbered_source_matches_paused_and_playing_preview() {
    let source = std::env::var("HN_NUMBERED_CLIP").unwrap();
    let effects = || PreviewEffects {
        cancelled: Arc::new(AtomicBool::new(false)),
        canvas: Presentation::default(),
        zooms: &[],
        clips: &[],
        dimensions: (160, 90),
    };
    for start in [480, 700, 1300, 2300, 483] {
        let playing = start == 483;
        let player = start_player(&source, start, 12, 160, playing, 3600, None, effects()).unwrap();
        let limit = Instant::now() + Duration::from_secs(9);
        let mut samples = Vec::new();
        loop {
            let done = player.finished();
            if let Some(frame) = player.take_latest() {
                samples.push(frame);
            }
            if done {
                break;
            }
            assert!(Instant::now() < limit);
            thread::sleep(Duration::from_millis(6));
        }
        if playing {
            assert!(samples.last().unwrap().point.number > 30);
        } else {
            assert_eq!(samples.len(), 1);
            assert_eq!(samples[0].point.time_ms(), start);
        }
        let mut checked = 0;
        for frame in samples.iter().step_by(5) {
            let png = frame.point.png(&source).unwrap();
            let parsed = read_preview_frame(&mut &png[..], frame.point).unwrap();
            assert!(
                parsed.bgra == frame.bgra,
                "sample at {} ms",
                frame.point.time_ms()
            );
            checked += 1;
        }
        eprintln!("source_ms={start} playing={playing} checked={checked}");
    }
}
