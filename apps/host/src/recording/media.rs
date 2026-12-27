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

/// End points are measured on the original file, focus in thousandths of
/// the unpadded image. Do not serialize FFmpeg expressions into project data.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Zoom {
    pub start: u64,
    pub end: u64,
    pub percent: u32,
    pub x: u32,
    pub y: u32,
    pub smooth: bool,
}

impl Zoom {
    pub const LIMIT: usize = 8;
    pub const MIN_MS: u64 = 600;

    pub fn valid(&self) -> bool {
        self.end.saturating_sub(self.start) >= Self::MIN_MS
            && (125..=300).contains(&self.percent)
            && self.x <= 1000
            && self.y <= 1000
    }
}

fn kept_before(clips: &[Clip], time: u64) -> u64 {
    clips
        .iter()
        .map(|c| time.min(c.end).saturating_sub(c.start))
        .sum()
}

/// Only retained source positions have an output time. In particular, a
/// marker at an exclusive end does not become a chapter at the next cut.
pub fn chapter_time(clips: &[Clip], source_ms: u64) -> Option<u64> {
    clips
        .iter()
        .any(|c| c.contains(source_ms))
        .then(|| kept_before(clips, source_ms))
}

#[test]
fn chapter_time_rejects_deleted_points_and_keeps_adjacent_start() {
    let clips = [
        Clip {
            start: 2000,
            end: 6000,
        },
        Clip {
            start: 9000,
            end: 13000,
        },
    ];
    let chapters = [2, 5, 6, 8, 9, 11, 13].map(|t| chapter_time(&clips, t * 1000));
    assert_eq!(
        chapters,
        [
            Some(0),
            Some(3000),
            None,
            None,
            Some(4000),
            Some(6000),
            None
        ]
    );
    assert_eq!(
        chapter_time(
            &[
                Clip {
                    start: 900,
                    end: 1300
                },
                Clip {
                    start: 1300,
                    end: 2700
                }
            ],
            1300
        ),
        Some(400)
    );
    assert_eq!(chapter_time(&[], 5000), None);
}

// Zoom and focus are evaluated on the retained timeline. The preview starts
// at a source seek position, while export starts at the first retained frame.
pub(super) fn zoom_filter(
    zooms: &[Zoom],
    clips: &[Clip],
    start: u64,
    fps: u32,
    (width, height): (u32, u32),
) -> String {
    if zooms.is_empty() || width < 2 || height < 2 || fps == 0 {
        return String::new();
    }
    let mut scale = "1".to_owned();
    let mut x = "0.5".to_owned();
    let mut y = x.clone();
    let at = kept_before(clips, start);
    let clock = format!("(on/{fps}+{:.3})", at as f64 / 1000.0);
    let mut used = false;
    for zoom in zooms {
        let begin = kept_before(clips, zoom.start);
        let end = kept_before(clips, zoom.end);
        if end <= at || end.saturating_sub(begin) < Zoom::MIN_MS {
            continue;
        }
        let from = begin as f64 / 1000.;
        let to = end as f64 / 1000.;
        let active = format!("gte({clock},{from:.3})*lt({clock},{to:.3})");
        let progress = format!("clip(min({clock}-{from:.3},{to:.3}-{clock})/0.3,0,1)");
        let ramp = if zoom.smooth {
            format!("(1-cos(PI*{progress}))/2")
        } else {
            progress
        };
        scale = format!(
            "if({active},1+{:.3}*{ramp},{scale})",
            (zoom.percent - 100) as f64 / 100.
        );
        x = format!("if({active},{:.3},{x})", zoom.x as f64 / 1000.);
        y = format!("if({active},{:.3},{y})", zoom.y as f64 / 1000.);
        used = true;
    }
    if !used {
        return String::new();
    }
    format!(
        "zoompan=z='{scale}':x='clip(({x})*iw-iw/zoom/2,0,iw-iw/zoom)':y='clip(({y})*ih-ih/zoom/2,0,ih-ih/zoom)':d=1:s={width}x{height}:fps={fps},"
    )
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportOptions {
    pub zooms: Vec<Zoom>,
    pub canvas: Presentation,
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
            zooms: Vec::new(),
            canvas: Presentation::default(),
            format: "mp4".into(),
            edge: 0,
            quality: 0,
            fps: 0,
            gif_edge: 960,
            gif_fps: 15,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Presentation {
    pub enabled: bool,
    pub background: usize,
    pub custom_color: Option<u32>,
    pub padding: u32,
    pub radius: u32,
    pub shadow: bool,
}

impl Default for Presentation {
    fn default() -> Self {
        Self {
            enabled: false,
            background: 0,
            custom_color: None,
            padding: 8,
            radius: 12,
            shadow: true,
        }
    }
}

impl Presentation {
    pub const COLORS: [u32; 4] = [0x0f1115, 0x1e1e1e, 0xf5f2ea, 0x0a2540];
    pub fn valid(self) -> bool {
        self.padding <= 20
            && self.radius <= 24
            && self.background < Self::COLORS.len()
            && self.custom_color.is_none_or(|c| c <= 0xffffff)
    }
    fn content_percent(self) -> u32 {
        if self.enabled {
            100 - self.padding.min(20) * 2
        } else {
            100
        }
    }
    fn expand(self, v: u32) -> u32 {
        let k = u64::from(self.content_percent());
        ((u64::from(v) * 50 + k / 2) / k * 2).min(u64::from(u32::MAX)) as u32
    }

    // Use exactly the same frame treatment on the scaled preview and export.
    // Compute the corner mask and soft shadow once on the first frame. Overlay
    // repeats the matte; it does not re-evaluate per-pixel math for every frame.
    pub(super) fn filter(self) -> String {
        if !self.enabled || !self.valid() {
            return String::new();
        }
        let k = self.content_percent();
        let color = self.custom_color.unwrap_or(Self::COLORS[self.background]);
        let pad = format!(
            ",format=rgba,pad='round(iw*50/{k})*2':'round(ih*50/{k})*2':(ow-iw)/2:(oh-ih)/2:color=0x{color:06x}"
        );
        if self.radius == 0 && (!self.shadow || self.padding == 0) {
            return pad;
        }
        let radius = self.radius;
        let distance = format!(
            "st(0,min(min(W,H)*{k}/200,W*{k}*{radius}/128000));st(1,abs(X+0.5-W/2)-W*{k}/200+ld(0));st(2,abs(Y+0.5-H/2)-H*{k}/200+ld(0));st(3,hypot(max(ld(1),0),max(ld(2),0))+min(max(ld(1),ld(2)),0)-ld(0))"
        );
        let channel = |v: u32| {
            if self.shadow && self.padding > 0 {
                format!("'{distance};{v}*(1-0.34*exp(-max(0,ld(3))/max(1,W/100)))'")
            } else {
                v.to_string()
            }
        };
        let red = channel(color >> 16);
        let green = channel((color >> 8) & 255);
        let blue = channel(color & 255);
        format!(
            "{pad},split[base][seed];[seed]trim=end_frame=1,format=gbrap,geq=r={red}:g={green}:b={blue}:a='{distance};255*clip(ld(3)+0.5,0,1)'[rim];[base][rim]overlay=eof_action=repeat:format=auto"
        )
    }
}

impl ExportOptions {
    pub fn valid(&self) -> bool {
        matches!(self.format.as_str(), "mp4" | "webm" | "gif")
            && matches!(self.edge, 0 | 1920 | 1280 | 854)
            && self.canvas.valid()
            && self.zooms.len() <= Zoom::LIMIT
            && self.zooms.iter().all(Zoom::valid)
            && self.zooms.windows(2).all(|w| w[0].end <= w[1].start)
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
        self.content_size(width, height)
            .map(|(w, h)| (self.canvas.expand(w), self.canvas.expand(h)))
    }

    fn content_size(&self, width: u32, height: u32) -> Option<(u32, u32)> {
        if width == 0 || height == 0 {
            return None;
        }
        let edge = if self.format == "gif" {
            self.gif_edge * self.canvas.content_percent() / 100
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

    pub(super) fn video_filter(
        &self,
        clips: &[Clip],
        dimensions: (u32, u32),
        source_fps: u32,
    ) -> String {
        let gif = self.format == "gif";
        let edge = if gif {
            self.gif_edge * self.canvas.content_percent() / 100
        } else {
            self.edge
        };
        let fps = if gif {
            self.gif_fps
        } else if self.fps == 0 && !self.zooms.is_empty() {
            source_fps
        } else {
            self.fps
        };
        let mut chain = String::new();
        if fps > 0 {
            chain.push_str(&format!("fps={fps},"));
        }
        if let Some(size) = self.content_size(dimensions.0, dimensions.1) {
            chain.push_str(&zoom_filter(&self.zooms, clips, 0, fps, size));
        }
        let factor = if edge == 0 {
            "1".to_owned()
        } else {
            format!("min(1,{edge}/max(iw,ih))")
        };
        chain.push_str(&format!("scale='max(2,trunc(iw*{factor}/2)*2)':'max(2,trunc(ih*{factor}/2)*2)':flags=lanczos,setsar=1"));
        chain.push_str(&self.canvas.filter());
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
