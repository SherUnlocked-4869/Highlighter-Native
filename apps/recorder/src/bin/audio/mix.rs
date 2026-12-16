//! Two bounded, clock-aligned test tracks. WASAPI negotiates stereo PCM16 at
//! 48 kHz. Only synthetic inputs may be exported from this test module.
use std::io;
pub const RATE: u32 = 48000;
const LIMIT: usize = RATE as usize * 3;
const TICKS: u64 = 10_000_000;
type Stereo = [i16; 2];

#[derive(Default)]
pub struct Track {
    first: Option<u64>,
    start_position: Option<u64>,
    pub max_clock_error: u64,
    pcm: Vec<Stereo>,
    // WASAPI silence is a valid packet. A hole filled with zeroes isn't.
    valid: Vec<bool>,
    pub gaps: usize,
    pub overlaps: usize,
}
fn frames(ticks: u64) -> io::Result<usize> {
    let value = (ticks as u128 * RATE as u128 + (TICKS / 2) as u128) / TICKS as u128;
    usize::try_from(value).map_err(io::Error::other)
}
impl Track {
    pub fn origin(&self) -> io::Result<u64> {
        self.first.ok_or(io::Error::other("empty audio track"))
    }
    pub fn covers(&self, origin: u64, range: std::ops::Range<usize>) -> io::Result<bool> {
        let offset = frames(
            self.origin()?
                .checked_sub(origin)
                .ok_or(io::Error::other("origin after stream"))?,
        )?;
        Ok(range.start <= range.end
            && range.start >= offset
            && self
                .valid
                .get(range.start - offset..range.end - offset)
                .is_some_and(|v| v.iter().all(|b| *b)))
    }
    // Anchor each endpoint once to the shared QPC. Packet timestamp jitter
    // must not turn into silence or truncated audio on a continuous device clock.
    pub fn packet(
        &mut self,
        qpc: u64,
        position: u64,
        count: usize,
        pcm: Option<&[Stereo]>,
    ) -> io::Result<()> {
        let start = *self.start_position.get_or_insert(position);
        let ticks = position
            .checked_sub(start)
            .and_then(|v| v.checked_mul(TICKS))
            .map(|v| v / RATE as u64)
            .and_then(|v| self.first.unwrap_or(qpc).checked_add(v))
            .ok_or(io::Error::other("device clock reset"))?;
        self.max_clock_error = self.max_clock_error.max(ticks.abs_diff(qpc));
        self.insert(ticks, count, pcm)
    }
    pub fn insert(&mut self, stamp: u64, count: usize, pcm: Option<&[Stereo]>) -> io::Result<()> {
        let first = *self.first.get_or_insert(stamp);
        let start = frames(
            stamp
                .checked_sub(first)
                .ok_or(io::Error::other("regressing timestamp"))?,
        )?;
        let end = start
            .checked_add(count)
            .filter(|&n| n <= LIMIT)
            .ok_or(io::Error::other("audio probe duration exceeded"))?;
        if pcm.is_some_and(|p| p.len() != count) {
            return Err(io::Error::other("truncated PCM packet"));
        }
        if start > self.pcm.len() {
            self.gaps += start - self.pcm.len();
            self.pcm.resize(start, [0; 2]);
            self.valid.resize(start, false);
        }
        let skip = (self.pcm.len() - start).min(count);
        self.overlaps += skip;
        if skip < count {
            self.valid.resize(end, true);
            if let Some(p) = pcm {
                self.pcm.extend_from_slice(&p[skip..]);
            } else {
                self.pcm.resize(end, [0; 2]);
            }
        }
        Ok(())
    }
}
impl Drop for Track {
    fn drop(&mut self) {
        self.pcm.fill([0, 0]);
    }
}

#[derive(Default, Debug, PartialEq)]
pub struct Summary {
    pub total: usize,
    pub paired: usize,
    pub limited: usize,
    pub offset: i64,
}
pub fn mix(
    system: &Track,
    mic: &Track,
    gains: [f32; 2],
    mut sink: impl FnMut(Stereo),
) -> io::Result<Summary> {
    let a = system
        .first
        .ok_or(io::Error::other("no valid loopback timestamps"))?;
    let b = mic
        .first
        .ok_or(io::Error::other("no valid mic timestamps"))?;
    let offsets = [frames(a - a.min(b))?, frames(b - a.min(b))?];
    let total = (system.pcm.len() + offsets[0]).max(mic.pcm.len() + offsets[1]);
    if total > LIMIT
        || !gains
            .iter()
            .all(|g| g.is_finite() && (0.0..=4.0).contains(g))
    {
        return Err(io::Error::other(format!(
            "invalid gain or device clocks too far apart, total={total} offsets={offsets:?} gains={gains:?}"
        )));
    }
    let mut stats = Summary {
        total,
        offset: offsets[1] as i64 - offsets[0] as i64,
        ..Default::default()
    };
    for n in 0..total {
        let a = n.checked_sub(offsets[0]).and_then(|i| system.pcm.get(i));
        let b = n.checked_sub(offsets[1]).and_then(|i| mic.pcm.get(i));
        stats.paired += usize::from(
            n.checked_sub(offsets[0]).and_then(|i| system.valid.get(i)) == Some(&true)
                && n.checked_sub(offsets[1]).and_then(|i| mic.valid.get(i)) == Some(&true),
        );
        let a = a.copied().unwrap_or_default();
        let b = b.copied().unwrap_or_default();
        let mut stereo = [0; 2];
        let mut clipped = false;
        for i in 0..2 {
            let v = (a[i] as f32 * gains[0] + b[i] as f32 * gains[1]).round();
            clipped |= v > 32767. || v < -32768.;
            stereo[i] = v.clamp(-32768., 32767.) as i16;
        }
        stats.limited += usize::from(clipped);
        sink(stereo);
    }
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn jitter_does_not_trim_continuous_input() {
        let mut t = Track::default();
        t.packet(10000, 100, 480, None).unwrap();
        t.packet(110810, 580, 480, None).unwrap();
        t.packet(209930, 1060, 480, None).unwrap();
        assert_eq!(t.max_clock_error, 810);
        assert_eq!((t.gaps, t.overlaps, t.pcm.len()), (0, 0, 1440));
        t.packet(320000, 1588, 480, None).unwrap();
        assert_eq!(t.gaps, 48);
        assert!(t.packet(410000, 0, 480, None).is_err());
    }
    #[test]
    fn align_and_limit_without_channel_swap() {
        let mut a = Track::default();
        let mut b = Track::default();
        a.insert(20000, 960, Some(&[[22000, -22000]; 960])).unwrap();
        b.insert(120000, 960, Some(&[[16000, -16000]; 960]))
            .unwrap();
        let mut out = vec![];
        let stats = mix(&a, &b, [1., 1.], |s| out.push(s)).unwrap();
        assert_eq!(
            stats,
            Summary {
                total: 1440,
                paired: 480,
                limited: 480,
                offset: 480
            }
        );
        assert_eq!(out[479], [22000, -22000]);
        assert_eq!(out[480], [32767, -32768]);
        assert_eq!(out[960], [16000, -16000]);
        for (gains, expect) in [
            ([0., 0.], [0, 0]),
            ([0.5, 0.], [11000, -11000]),
            ([0., 1.], [16000, -16000]),
            ([0.5, 0.5], [19000, -19000]),
        ] {
            let mut out = vec![];
            mix(&a, &b, gains, |p| out.push(p)).unwrap();
            assert_eq!(out[500], expect);
        }
    }
    #[test]
    fn gaps_are_silent_and_overlaps_never_replayed() {
        let mut t = Track::default();
        t.insert(10, 480, None).unwrap();
        t.insert(200010, 480, Some(&[[9, 1]; 480])).unwrap();
        t.insert(250010, 480, Some(&[[4, 6]; 480])).unwrap();
        assert_eq!(t.gaps, 480);
        assert_eq!(t.overlaps, 240);
        assert_eq!(t.pcm[959], [0, 0]);
        assert_eq!(t.pcm[1439], [9, 1]);
        assert_eq!(t.pcm[1440], [4, 6]);
        assert_eq!(mix(&t, &t, [1., 0.], |_| {}).unwrap().paired, 1200);
        assert!(!t.covers(10, 0..960).unwrap());
        assert!(t.covers(10, 960..1440).unwrap());
        assert!(t.insert(0, 480, None).is_err());
        assert!(t.insert(u64::MAX, 480, None).is_err());
        assert!(t.insert(300010, 480, Some(&[[0; 2]])).is_err());
        assert!(mix(&t, &Track::default(), [1., 0.], |_| {}).is_err());
    }
}
