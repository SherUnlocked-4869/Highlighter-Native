//! Cut coordinates are always boundaries between original source pixels.
//! The preview and the PNG writer use the same ordered half-open rectangles.
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) struct Profile {
    pub boxes: Vec<[u32; 4]>,
    pub ocr: bool,
    gaps: [Vec<u32>; 2],
    forbidden: [Vec<bool>; 2],
}

impl Profile {
    pub fn analyze(image: &image::RgbaImage, dim: [u32; 2], stop: &AtomicBool) -> Option<Self> {
        let preview = [image.width(), image.height()];
        // The GPUI preview is stored in top-down BGRA, even though the
        // image buffer type is RgbaImage.
        let words = highlighter_host::local_ocr::regions_bgra(
            preview[0],
            preview[1],
            image.as_raw(),
            false,
            stop,
        );
        if stop.load(Ordering::Acquire) {
            return None;
        }
        let ocr = words.is_ok();
        let boxes: Vec<[u32; 4]> = words
            .unwrap_or_default()
            .into_iter()
            .filter_map(|word| word.bounds)
            .map(|rect| {
                std::array::from_fn(|i| {
                    let d = i % 2;
                    let edge = rect[i] * dim[d];
                    if i < 2 {
                        edge / preview[d]
                    } else {
                        edge.div_ceil(preview[d])
                    }
                })
            })
            .collect();
        let mut gaps = preview.map(|length| vec![0u32; length as usize]);
        // A uniform background can be dark or tinted. Measure contrast across
        // the row or column, independent of the absolute background color.
        for d in 0..2 {
            let mut start = 0;
            for pos in 0..=preview[d] {
                if stop.load(Ordering::Relaxed) {
                    return None;
                }
                let flat = pos < preview[d] && {
                    let mut lo = [255u8; 3];
                    let mut hi = [0u8; 3];
                    let mut noise = 0;
                    for other in 0..preview[1 - d] {
                        let pixel = if d == 0 {
                            image.get_pixel(pos, other)
                        } else {
                            image.get_pixel(other, pos)
                        };
                        for c in 0..3 {
                            lo[c] = lo[c].min(pixel[c]);
                            hi[c] = hi[c].max(pixel[c]);
                        }
                        if (0..3).any(|c| hi[c] - lo[c] > 18) {
                            noise += 1;
                            break;
                        }
                    }
                    noise == 0
                };
                if !flat {
                    if pos > start {
                        let width = ((pos - start) as f32 * dim[d] as f32 / preview[d] as f32)
                            .round() as u32;
                        gaps[d][start as usize..pos as usize].fill(width);
                    }
                    start = pos + 1;
                }
            }
        }
        let forbidden = std::array::from_fn(|d| {
            let mut delta = vec![0i32; dim[d] as usize + 2];
            for rect in &boxes {
                delta[rect[d].saturating_sub(2) as usize] += 1;
                delta[(rect[d + 2] + 3).min(dim[d] + 1) as usize] -= 1;
            }
            let mut depth = 0;
            delta
                .into_iter()
                .map(|n| {
                    depth += n;
                    depth > 0
                })
                .collect()
        });
        Some(Self {
            boxes,
            ocr,
            gaps,
            forbidden,
        })
    }
    pub fn unsafe_at(&self, d: usize, pos: u32) -> bool {
        self.forbidden[d][pos as usize]
    }
    fn smart(&self, d: usize, position: u32, dim: u32, count: u32) -> Cut {
        let radius = ((dim as f32 / count as f32 * 0.20).round() as u32)
            .min((dim / count).saturating_sub(1) / 2);
        let near = position.saturating_sub(radius).max(1)..=(position + radius).min(dim - 1);
        let gaps = &self.gaps[d];
        let at = near.filter(|&x| !self.unsafe_at(d, x)).min_by_key(|&x| {
            let gap = gaps[x as usize * gaps.len() / dim as usize];
            let rank = if gap >= 8 {
                0
            } else if gap > 0 {
                1
            } else {
                2
            };
            (rank, x.abs_diff(position), x)
        });
        Cut {
            pos: at.unwrap_or(position),
            pending: at.is_none_or(|x| gaps[x as usize * gaps.len() / dim as usize] == 0),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Smart,
    Equal,
    Precise,
}
#[derive(Clone, Copy)]
pub(super) struct Cut {
    pub pos: u32,
    pub pending: bool,
}
#[derive(Clone)]
pub(super) struct Plan {
    pub mode: Mode,
    pub axis: usize,
    pub count: [u32; 2],
    pub step: [f64; 2],
    pub percent: [bool; 2],
    pub cuts: [Vec<Cut>; 2],
    pub chosen: Vec<bool>,
    pub manual: bool,
}
impl Plan {
    pub fn new(dim: [u32; 2], mode: Mode) -> Self {
        let axis = usize::from(dim[1] * 10 > dim[0] * 12);
        let mut plan = Self {
            mode,
            axis,
            count: [dim[0].min(2), dim[1].min(3)],
            step: [300.; 2],
            percent: [false; 2],
            cuts: Default::default(),
            chosen: vec![true],
            manual: false,
        };
        if plan.compute(dim, None).is_err() {
            plan.step = dim.map(|px| (px as f64 / 50.).ceil().max(300.));
            let _ = plan.compute(dim, None);
        }
        plan
    }
    pub fn compute(
        &mut self,
        dim: [u32; 2],
        analysis: Option<&Profile>,
    ) -> Result<(), &'static str> {
        let mut cuts: [Vec<Cut>; 2] = Default::default();
        for d in 0..2 {
            if d != self.axis && self.axis != 2 {
                continue;
            }
            let n = dim[d];
            if self.mode == Mode::Precise {
                let step = self.step[d];
                if !step.is_finite() || step <= 0. || self.percent[d] && step > 100. {
                    return Err("请输入有效步长");
                }
                for i in 1..=100 {
                    let x = if self.percent[d] {
                        (n as f64 * i as f64 * step / 100.).round() as u32
                    } else {
                        (i as f64 * step.round().max(1.)) as u32
                    };
                    if x >= n {
                        break;
                    }
                    if x == 0 || cuts[d].last().is_some_and(|c| c.pos >= x) {
                        return Err("取整后切线重合，请增大步长");
                    }
                    cuts[d].push(Cut {
                        pos: x,
                        pending: false,
                    });
                }
            } else {
                let count = self.count[d];
                if !(1..=100).contains(&count) || count > n {
                    return Err("份数应为 1 至 100，且不能超过像素数");
                }
                for i in 1..count {
                    let equal = i * (n / count) + i.min(n % count);
                    let target = (n * i + count / 2) / count;
                    let cut = match (self.mode, analysis) {
                        (Mode::Smart, Some(a)) => a.smart(d, target, n, count),
                        (Mode::Smart, None) => Cut {
                            pos: target,
                            pending: false,
                        },
                        _ => Cut {
                            pos: equal,
                            pending: false,
                        },
                    };
                    cuts[d].push(cut);
                }
            }
        }
        let blocks = (cuts[0].len() + 1) * (cuts[1].len() + 1);
        if blocks > 100 {
            return Err("块数超过上限 100");
        }
        self.cuts = cuts;
        self.chosen = vec![true; blocks];
        self.manual = false;
        Ok(())
    }
    pub fn blocks(&self, dim: [u32; 2]) -> Vec<[u32; 4]> {
        let mut blocks = Vec::with_capacity(self.chosen.len());
        let mut y = 0;
        for b in self.cuts[1].iter().map(|cut| cut.pos).chain([dim[1]]) {
            let mut x = 0;
            for r in self.cuts[0].iter().map(|cut| cut.pos).chain([dim[0]]) {
                blocks.push([x, y, r, b]);
                x = r;
            }
            y = b;
        }
        blocks
    }
    pub fn pending(&self) -> usize {
        self.cuts.iter().flatten().filter(|c| c.pending).count()
    }
    pub fn change(
        &mut self,
        d: usize,
        index: Option<usize>,
        x: u32,
        dim: [u32; 2],
        profile: Option<&Profile>,
    ) -> Result<usize, &'static str> {
        if x == 0 || x >= dim[d] {
            return Err("切线坐标超出图片");
        }
        let cut = Cut {
            pos: x,
            pending: profile.is_some_and(|a| a.unsafe_at(d, x)),
        };
        let i = if let Some(i) = index {
            let axis = &mut self.cuts[d];
            if (i > 0 && axis[i - 1].pos >= x) || axis.get(i + 1).is_some_and(|next| x >= next.pos)
            {
                return Err("切线不能越过相邻切线");
            }
            axis[i] = cut;
            i
        } else {
            let n = (self.cuts[d].len() + 2) * (self.cuts[1 - d].len() + 1);
            if n > 100 {
                return Err("块数超过上限 100");
            }
            let axis = &mut self.cuts[d];
            let i = axis.partition_point(|c| c.pos < x);
            if axis.get(i).is_some_and(|c| c.pos == x) {
                return Err("该位置已有切线");
            }
            axis.insert(i, cut);
            self.chosen = vec![true; n];
            if self.axis != d {
                self.axis = 2
            }
            i
        };
        self.manual = true;
        Ok(i)
    }
}
