//! Source-time cuts. The editor, player and encoder use half-open intervals.
use serde::{Deserialize, Serialize};

pub const MAX_CLIPS: usize = 20;
pub const MIN_CLIP_MS: u64 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clip {
    pub start: u64,
    pub end: u64,
}

impl Clip {
    pub fn duration(self) -> u64 {
        self.end.saturating_sub(self.start)
    }
    pub fn contains(self, time: u64) -> bool {
        self.start <= time && time < self.end
    }
}

pub fn valid_clips(clips: &[Clip], duration: u64) -> bool {
    clips.len() <= MAX_CLIPS
        && duration > 0
        && clips
            .iter()
            .all(|c| c.end <= duration && c.duration() >= MIN_CLIP_MS.min(duration))
        && clips.windows(2).all(|w| w[0].end <= w[1].start)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportOptions {
    pub format: String,
    pub edge: u32,
    pub quality: usize,
    pub fps: u32,
    pub gif_edge: u32,
    pub gif_fps: u32,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            format: "mp4".into(),
            edge: 0,
            quality: 0,
            fps: 0,
            gif_edge: 960,
            gif_fps: 15,
        }
    }
}

impl ExportOptions {
    pub fn valid(&self) -> bool {
        matches!(self.format.as_str(), "mp4" | "webm" | "gif")
            && matches!(self.edge, 0 | 1920 | 1280 | 854)
            && self.quality <= 2
            && matches!(self.fps, 0 | 30 | 60)
            && matches!(self.gif_fps, 10 | 15 | 20)
            && matches!(self.gif_edge, 480 | 640 | 960 | 1280)
    }

    pub fn check(&self, duration: u64) -> Result<(), &'static str> {
        if duration == 0 {
            return Err("请先恢复至少一个片段");
        }
        if !self.valid() {
            return Err("导出参数无效");
        }
        if self.format == "gif" && duration > 60_000 {
            return Err("GIF 最多保留 60 秒，请缩短选区");
        }
        Ok(())
    }

    pub fn dimensions(&self, width: u32, height: u32) -> Option<(u32, u32)> {
        if width == 0 || height == 0 {
            return None;
        }
        let edge = if self.format == "gif" {
            self.gif_edge
        } else {
            self.edge
        };
        let longest = width.max(height);
        let size = |v: u32| {
            let cap = if edge == 0 {
                longest
            } else {
                edge.min(longest)
            };
            ((u64::from(v) * u64::from(cap) / u64::from(longest)) as u32 / 2 * 2).max(2)
        };
        Some((size(width), size(height)))
    }

    pub(super) fn crf(&self) -> &'static str {
        if self.format == "mp4" {
            ["28", "23", "18"][self.quality]
        } else {
            ["34", "28", "22"][self.quality]
        }
    }

    pub(super) fn video_filter(&self) -> String {
        let gif = self.format == "gif";
        let edge = if gif { self.gif_edge } else { self.edge };
        let fps = if gif { self.gif_fps } else { self.fps };
        let mut chain = String::new();
        if fps > 0 {
            chain.push_str(&format!("fps={fps},"));
        }
        let factor = if edge == 0 {
            "1".to_owned()
        } else {
            format!("min(1,{edge}/max(iw,ih))")
        };
        chain.push_str(&format!("scale='max(2,trunc(iw*{factor}/2)*2)':'max(2,trunc(ih*{factor}/2)*2)':flags=lanczos,setsar=1"));
        if gif {
            // Per-frame palettes avoid buffering an entire minute at 1280px.
            chain.push_str(",split[frames][colors];[colors]palettegen=stats_mode=single[pal];[frames][pal]paletteuse=new=1");
        }
        chain
    }
}

/// Seek once, cut in timestamp space, and subtract only gaps already crossed.
/// Do not fan full-resolution frames out to one queue per retained segment.
pub(super) fn cut_filters(clips: &[Clip]) -> (String, String) {
    let mut keep = Vec::new();
    let mut shift = String::new();
    let mut prev = clips[0].start;
    let t = |at: u64| (at - clips[0].start) as f64 / 1000.;
    for clip in clips {
        let (start, end) = (t(clip.start), t(clip.end));
        keep.push(format!("gte(t,{start:.3})*lt(t,{end:.3})"));
        if clip.start > prev {
            let gap = (clip.start - prev) as f64 / 1000.;
            shift.push_str(&format!("-gte(PTS*TB,{start:.3})*{gap:.3}/TB"));
        }
        prev = clip.end;
    }
    if shift.is_empty() {
        return Default::default();
    }
    let keep = keep.join("+");
    // 48 samples at 48kHz per decision. Repack immediately after the cut.
    (
        format!("select='{keep}',setpts='PTS-STARTPTS{shift}',"),
        format!(",asetnsamples=n=48:p=0,aselect='{keep}',asetpts=N/SR/TB,asetnsamples=n=1024:p=0"),
    )
}
