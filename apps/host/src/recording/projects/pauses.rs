//! Joint analysis always uses the original first audio/video streams. Keep
//! source milliseconds throughout, including after previous trims and splits.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PauseInput {
    pub duration: u64,
    pub kept: Vec<Clip>,
    /// A marker occupies one millisecond. Annotation and zoom ranges are
    /// protected without sending annotation content to the decoder.
    pub protected: Vec<Clip>,
}

#[derive(Debug)]
pub struct PauseCandidates {
    pub source: FrameSource,
    pub spans: Vec<IdleSuggestion>,
    pub protected: usize,
    pub unlisted_from: Option<u64>,
}

#[derive(Default)]
struct Joint {
    spans: Vec<IdleSuggestion>,
    protected: usize,
    unlisted_from: Option<u64>,
}

pub fn suggest_quiet_stills(
    target: &str,
    input: &PauseInput,
    cancel: &AtomicBool,
) -> Result<PauseCandidates, &'static str> {
    if cancel.load(Ordering::Acquire) {
        return Err("已取消分析");
    }
    if input.kept.is_empty() || !valid_clips(&input.kept, input.duration) {
        return Err("裁剪范围无效");
    }
    let (source, _file) = FrameSource::locked(&valid_media_path(target)?)?;
    // Running the filters sequentially bounds CPU and decoder memory. A
    // missing audio stream is an error, never an all-silent stream.
    let quiet = detect_intervals(target, input.duration, true, cancel)?;
    let still = detect_intervals(target, input.duration, false, cancel)?;
    let joint = intersect(&quiet, &still, input, cancel)?;
    if cancel.load(Ordering::Acquire) {
        return Err("已取消分析");
    }
    if FrameSource::read(target)? != source {
        return Err("原片已变更或不可用，请重新打开录制项目");
    }
    Ok(PauseCandidates {
        source,
        spans: joint.spans,
        protected: joint.protected,
        unlisted_from: joint.unlisted_from,
    })
}

fn intersect(
    quiet: &[IdleSuggestion],
    still: &[IdleSuggestion],
    input: &PauseInput,
    cancel: &AtomicBool,
) -> Result<Joint, &'static str> {
    const PADDING: u64 = 180;
    let mut result = Joint::default();
    for intervals in [quiet, still] {
        if intervals
            .windows(2)
            .any(|pair| pair[0].end_ms > pair[1].start_ms)
            || intervals
                .iter()
                .any(|i| i.start_ms >= i.end_ms || i.end_ms > input.duration)
        {
            return Err("空闲检测时间异常，未更改时间线");
        }
    }
    let (mut a, mut v, mut k) = (0, 0, 0);
    while let (Some(audio), Some(video), Some(kept)) =
        (quiet.get(a), still.get(v), input.kept.get(k))
    {
        if cancel.load(Ordering::Acquire) {
            return Err("已取消分析");
        }
        let start = audio.start_ms.max(video.start_ms).max(kept.start);
        let end = audio.end_ms.min(video.end_ms).min(kept.end);
        if end.saturating_sub(start) >= 2000 {
            if input
                .protected
                .iter()
                .any(|c| c.start < end && c.end > start)
            {
                result.protected += 1;
            } else if result.spans.len() >= 60 {
                result.unlisted_from = Some(start);
                break;
            } else {
                result.spans.push(IdleSuggestion {
                    start_ms: start + PADDING,
                    end_ms: end - PADDING,
                });
            }
        }
        if audio.end_ms == end {
            a += 1;
        }
        if video.end_ms == end {
            v += 1;
        }
        if kept.end == end {
            k += 1;
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests;
