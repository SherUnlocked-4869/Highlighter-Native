//! One request in flight per scroll session. The worker owns its GDI surface,
//! previous samples and strip store. Pausing drops the desktop-sized DIB.
use super::*;
use matcher::Frame;
use std::{
    path::PathBuf,
    sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, channel, sync_channel},
    time::{Duration, Instant},
};
use store::Roll;

use std::sync::atomic::{AtomicUsize, Ordering};

static SAVES: AtomicUsize = AtomicUsize::new(0);

pub(in crate::surface) fn saving() -> bool {
    SAVES.load(Ordering::Acquire) != 0
}

pub(super) struct Saving(export::status::Ticket);
impl Saving {
    pub(super) fn start() -> Self {
        SAVES.fetch_add(1, Ordering::Release);
        Self(export::status::Ticket::start())
    }
}
impl Drop for Saving {
    fn drop(&mut self) {
        SAVES.fetch_sub(1, Ordering::Release);
    }
}

pub(super) enum Request {
    Capture(Arc<source::Permit>, bool),
    Release,
    Undo,
    Trim([usize; 2]),
    Export(Button, [usize; 2], Option<PathBuf>, bool, Option<Saving>),
}
pub(super) enum Reply {
    Update {
        count: usize,
        width: usize,
        height: usize,
        preview: Option<Preview>,
        seam: Option<usize>,
        restored_trim: Option<[usize; 2]>,
        status: &'static str,
        confidence: u8,
        delay: Option<u32>,
    },
    Output(Button, usize, usize, Vec<u8>, bool),
    Saved(Option<&'static str>),
    TrimError(&'static str),
    Blocked(&'static str),
    Error(&'static str),
}

struct Undo {
    previous: Frame,
    prepend: bool,
    seam: usize,
    trim: [usize; 2],
    position: i64,
    first: i64,
}

#[derive(Default)]
struct Session {
    canvas: Option<Canvas>,
    previous: Option<Frame>,
    undo: Option<Undo>,
    roll: Roll,
    // Coordinates in an unbounded document. Only extend beyond either
    // recorded edge when scrolling back across an already captured section.
    position: i64,
    first: i64,
    cost: f64,
}
impl Session {
    fn read(&mut self, area: Area) -> Result<(), &'static str> {
        let error = "无法读取选区，请检查显示器和截图范围";
        if !placement::on_display(area) || area.w < 80 || area.h < 80 {
            return Err(error);
        }
        if let Some(c) = self.canvas.as_ref().filter(|c| c.screen == area) {
            unsafe {
                let dc = GetDC(null_mut());
                if dc.is_null() {
                    return Err(error);
                }
                let ok = BitBlt(
                    c.dc,
                    0,
                    0,
                    area.w,
                    area.h,
                    dc,
                    area.x,
                    area.y,
                    SRCCOPY | CAPTUREBLT,
                );
                ReleaseDC(null_mut(), dc);
                if ok == 0 || GdiFlush() == 0 {
                    return Err(error);
                }
            }
        } else {
            self.canvas = Some(Canvas::allocate(area, None).ok_or(error)?);
        }
        Ok(())
    }

    fn tick(&mut self, permit: &source::Permit, horizontal: bool) -> Result<Reply, &'static str> {
        let since = Instant::now();
        let area = permit.area();
        let error = "无法读取选区，请检查显示器和截图范围";
        // Let the compositor retire the source prompt or an obstruction
        // before the first read of a run. Never stall the window thread.
        if self.canvas.is_none() && unsafe { windows_sys::Win32::Graphics::Dwm::DwmFlush() } < 0 {
            return Ok(Reply::Blocked(error));
        }
        if let Err(e) = source::checked(|| permit.current(), || self.read(area)) {
            self.canvas = None;
            return Ok(Reply::Blocked(e));
        }
        let (w, h) = (area.w as usize, area.h as usize);
        let canvas = self.canvas.as_ref().ok_or(error)?;
        let mut dib = DIBSECTION::default();
        let pixels = unsafe {
            if GetObjectW(
                canvas.bmp,
                size_of::<DIBSECTION>() as _,
                (&raw mut dib).cast(),
            ) != size_of::<DIBSECTION>() as i32
                || dib.dsBm.bmBits.is_null()
                || dib.dsBm.bmWidthBytes != area.w * 4
                || dib.dsBmih.biBitCount != 32
            {
                return Err(error);
            }
            // Canvas::allocate creates top-down 32-bit BI_RGB. No other thread
            // has access to this selected bitmap or its memory DC.
            std::slice::from_raw_parts(dib.dsBm.bmBits.cast::<u8>(), w * h * 4)
        };
        self.append_frame(w, h, pixels, horizontal, since)
    }

    fn seam(&self) -> Option<usize> {
        let [start, end] = self.roll.margins();
        self.undo
            .as_ref()
            .map(|last| last.seam.min(self.roll.len() - end).saturating_sub(start))
    }

    fn append_frame(
        &mut self,
        w: usize,
        h: usize,
        pixels: &[u8],
        horizontal: bool,
        since: Instant,
    ) -> Result<Reply, &'static str> {
        let length = if horizontal { w } else { h };
        let frame = Frame::new(w, h, pixels, horizontal);
        let old = self.roll.count();
        let (status, confidence) = if let Some(previous) = &self.previous {
            match previous.compare(&frame) {
                None => ("未能匹配，请放慢滚动速度", 0),
                Some((0, ..)) => ("等待画面滚动", 100),
                Some((shift, head, tail, confidence)) => {
                    let next = self.position + i64::from(shift);
                    let prepend = next < self.first;
                    let extra = if prepend {
                        self.first - next
                    } else {
                        (next + length as i64 - self.first - self.roll.len() as i64).max(0)
                    } as usize;
                    if extra != 0 {
                        if extra >= length {
                            return Err("位移过大，请放慢滚动速度");
                        }
                        let (head, tail) = if extra + head + tail < length {
                            (head, tail)
                        } else {
                            (0, 0)
                        };
                        let start = if prepend { head } else { length - tail - extra };
                        self.roll.extend(
                            w,
                            h,
                            pixels,
                            horizontal,
                            start..start + extra,
                            prepend,
                        )?;
                        // Do not replace this checkpoint when the user scrolls
                        // inside already recorded content or matching fails.
                        self.undo = self.previous.take().map(|previous| Undo {
                            previous,
                            prepend,
                            seam: if prepend {
                                extra
                            } else {
                                self.roll.len() - extra
                            },
                            trim: self.roll.margins(),
                            first: self.first,
                            position: self.position,
                        });
                    }
                    self.first = self.first.min(next);
                    self.position = next;
                    self.previous = Some(frame);
                    (
                        if extra == 0 {
                            "已在截图范围内，继续滚动可添加新内容"
                        } else {
                            "匹配成功"
                        },
                        confidence,
                    )
                }
            }
        } else {
            self.roll
                .extend(w, h, pixels, horizontal, 0..length, false)?;
            self.previous = Some(frame);
            ("已记录起始画面，等待滚动", 100)
        };
        let preview = (old != self.roll.count()).then(|| self.roll.preview());
        let (width, height) = self.roll.size();
        let cost = since.elapsed().as_secs_f64() * 1000.;
        self.cost = if self.cost == 0. {
            cost
        } else {
            self.cost * 0.75 + cost * 0.25
        };
        let period = (1.25 * cost.max(self.cost)).clamp(84., 1000.);
        Ok(Reply::Update {
            count: self.roll.count(),
            width,
            height,
            preview,
            seam: self.seam(),
            restored_trim: None,
            status,
            confidence,
            delay: Some((period - cost).max(10.) as u32),
        })
    }

    fn apply(&mut self, r: Request) -> Result<Reply, &'static str> {
        match r {
            Request::Capture(permit, horizontal) => self.tick(&permit, horizontal),
            Request::Release => unreachable!(),
            Request::Undo => {
                let Some(last) = &self.undo else {
                    return Err("没有可撤回的拼接");
                };
                self.roll.undo(last.prepend, last.trim)?;
                let checkpoint = self.undo.take().unwrap();
                self.first = checkpoint.first;
                self.position = checkpoint.position;
                self.previous = Some(checkpoint.previous);
                let (width, height) = self.roll.size();
                Ok(Reply::Update {
                    count: self.roll.count(),
                    width,
                    height,
                    preview: Some(self.roll.preview()),
                    seam: None,
                    restored_trim: Some(checkpoint.trim),
                    status: "已撤回，请滚回上一段附近再继续",
                    confidence: 0,
                    delay: None,
                })
            }
            Request::Trim(values) => {
                if let Err(error) = self.roll.trim(values) {
                    return Ok(Reply::TrimError(error));
                }
                let (width, height) = self.roll.size();
                Ok(Reply::Update {
                    count: self.roll.count(),
                    width,
                    height,
                    preview: Some(self.roll.preview()),
                    seam: self.seam(),
                    restored_trim: None,
                    status: "裁剪范围已更新",
                    confidence: 0,
                    delay: None,
                })
            }
            Request::Export(action, values, path, skip_history, ticket) => {
                if let Some(mut ticket) = ticket {
                    let result = self
                        .roll
                        .trim(values)
                        .and_then(|_| self.roll.save(path, skip_history));
                    ticket.0.finish(match result {
                        Ok(None) => "PNG 已保存",
                        Ok(Some(reason)) | Err(reason) => reason,
                    });
                    return result.map(Reply::Saved);
                }
                self.roll.trim(values)?;
                let (w, h) = self.roll.size();
                if action == Button::Pin && w * h > 33_554_432 {
                    return Err("图片过大，无法贴图，请保存为文件");
                }
                Ok(Reply::Output(
                    action,
                    w,
                    h,
                    self.roll.pixels()?,
                    skip_history,
                ))
            }
        }
    }
}

pub(super) struct Link {
    pub tx: SyncSender<Request>,
    pub rx: Receiver<Reply>,
    // Disconnect wakes a worker waiting for the panel's queue to recover.
    _open: Sender<()>,
}

struct Worker {
    commands: Receiver<Request>,
    answers: Sender<Reply>,
    closed: Receiver<()>,
}

fn pair() -> (Link, Worker) {
    let (tx, commands) = sync_channel(4);
    let (answers, rx) = channel();
    let (open, closed) = channel();
    (
        Link {
            tx,
            rx,
            _open: open,
        },
        Worker {
            commands,
            answers,
            closed,
        },
    )
}

impl Worker {
    fn wake(&self, post: &mut impl FnMut() -> bool) -> bool {
        // A full Win32 queue can reject PostMessage even when the reply
        // and the panel are still live. Retry the wake-up only, never the job.
        let mut delay = 16;
        while !post() {
            if !matches!(
                self.closed.recv_timeout(Duration::from_millis(delay)),
                Err(RecvTimeoutError::Timeout)
            ) {
                return false;
            }
            delay = (delay * 2).min(250);
        }
        true
    }

    fn run(self, mut state: Session, mut post: impl FnMut() -> bool) {
        let mut attached = true;
        while let Ok(r) = self.commands.recv() {
            // Closing during a preceding capture or trim must not cancel an
            // already accepted save. Only a file export owns a saving ticket.
            if !attached && !matches!(r, Request::Export(_, _, _, _, Some(_))) {
                continue;
            }
            if matches!(r, Request::Release) {
                state.canvas = None;
                state.cost = 0.;
                continue;
            }
            let response = state.apply(r).unwrap_or_else(Reply::Error);
            if attached {
                attached = self.answers.send(response).is_ok() && self.wake(&mut post);
            }
        }
    }
}

#[cfg(test)]
pub(super) fn disconnected() -> Link {
    // A closed channel, no worker, window, events or sampling.
    pair().0
}

pub(super) fn start(hwnd: HWND) -> Option<Link> {
    let (link, worker) = pair();
    let window = hwnd as usize;
    std::thread::Builder::new()
        .name("long-capture".into())
        .spawn(move || {
            worker.run(Session::default(), || unsafe {
                PostMessageW(window as HWND, READY, 0, 0) != 0
            });
        })
        .ok()?;
    Some(link)
}

#[cfg(test)]
mod tests {
    use super::*;
    const W: usize = 196;
    const H: usize = 224;
    fn page(horizontal: bool, pos: i32) -> Vec<u8> {
        // Non-periodic text-like strips. The same document point must have
        // exactly the same pixels after scrolling in either direction.
        let mut pixels = Vec::new();
        for y in 0..H {
            for x in 0..W {
                let (at, cross) = if horizontal { (x, y) } else { (y, x) };
                let rank = (1000 + at as i32 + pos) as u32;
                let seed = rank.wrapping_mul(2654435761).rotate_left(rank % 13);
                let value = (seed >> 25) as u8 + ((cross * 41 + rank as usize * 7) % 101) as u8;
                pixels.extend_from_slice(&[value, value, value, 255]);
            }
        }
        pixels
    }

    #[test]
    fn queue_pressure_retries_the_signal_without_repeating_undo_or_losing_the_roll() {
        let (link, worker) = pair();
        let mut state = Session::default();
        for pos in [0, 50] {
            state
                .append_frame(W, H, &page(false, pos), false, Instant::now())
                .unwrap();
        }
        link.tx.try_send(Request::Undo).unwrap();
        link.tx.try_send(Request::Trim([2, 4])).unwrap();
        drop(link.tx);
        let mut posts = 0;
        worker.run(state, || {
            posts += 1;
            posts > 2
        });
        assert_eq!(posts, 4);
        assert!(matches!(
            link.rx.recv(),
            Ok(Reply::Update {
                count: 1,
                restored_trim: Some([0, 0]),
                ..
            })
        ));
        assert!(matches!(
            link.rx.recv(),
            Ok(Reply::Update { count: 1, height, .. }) if height == H - 6
        ));
        assert!(link.rx.recv().is_err());
    }

    #[test]
    fn closing_with_a_queued_save_finishes_only_the_accepted_file() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(format!(".tmp-long-wakeup-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        for close_during_post in [false, true] {
            let (link, worker) = pair();
            let mut state = Session::default();
            state
                .append_frame(W, H, &page(false, 0), false, Instant::now())
                .unwrap();
            let path = root.join("confirmed.png");
            link.tx.try_send(Request::Trim([2, 3])).unwrap();
            link.tx
                .try_send(Request::Export(
                    Button::Save,
                    [4, 7],
                    Some(path.clone()),
                    true,
                    Some(Saving::start()),
                ))
                .unwrap();
            let mut open = close_during_post.then_some(link);
            let mut posts = 0;
            worker.run(state, || {
                posts += 1;
                assert!(open.take().is_some());
                false
            });
            assert_eq!(posts, usize::from(close_during_post));
            let bytes = std::fs::read(&path).unwrap();
            std::fs::remove_file(&path).unwrap();
            let image = png::Decoder::new(std::io::Cursor::new(bytes))
                .read_info()
                .unwrap();
            assert_eq!(image.info().size(), (W as u32, (H - 11) as u32));
        }
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn undo_restores_pixels_matcher_position_and_crop_on_both_edges() {
        for horizontal in [false, true] {
            for sign in [-1, 1] {
                let mut state = Session::default();
                let read = |s: &mut Session, pos| {
                    s.append_frame(W, H, &page(horizontal, pos), horizontal, Instant::now())
                        .unwrap()
                };
                read(&mut state, 0);
                assert!(state.apply(Request::Undo).is_err());
                state.roll.trim([7, 11]).unwrap();
                let before = state.roll.pixels().unwrap();
                let length = state.roll.len();
                read(&mut state, sign * 50);
                assert_eq!(state.roll.len(), length + 50);
                assert_eq!(state.seam(), Some(if sign < 0 { 43 } else { length - 7 }));
                let enlarged = state.roll.pixels().unwrap();
                read(&mut state, sign * 25);
                read(&mut state, sign * 25);
                assert_eq!(state.position, i64::from(sign * 25));
                assert_eq!(state.roll.count(), 2);
                state.roll.trim([2, 5]).unwrap();
                let Reply::Update {
                    seam: None,
                    restored_trim: Some([7, 11]),
                    count: 1,
                    ..
                } = state.apply(Request::Undo).unwrap()
                else {
                    panic!("wrong reset")
                };
                assert_eq!((state.first, state.position), (0, 0));
                assert_eq!(state.roll.pixels().unwrap(), before);
                assert!(state.apply(Request::Undo).is_err());
                read(&mut state, sign * 50);
                assert_eq!(state.roll.pixels().unwrap(), enlarged);
                read(&mut state, sign * 80);
                assert_eq!(state.roll.count(), 3);
                state.apply(Request::Undo).unwrap();
                assert_eq!(state.position, i64::from(sign * 50));
                assert_eq!(state.roll.pixels().unwrap(), enlarged);
                assert!(state.apply(Request::Undo).is_err());
            }
        }
    }

    #[test]
    fn guard_rejects_a_new_edge_occluder_before_matching_in_all_four_directions() {
        let mut seed = 350_u32;
        let rows: Vec<_> = (0..450)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            })
            .collect();
        for horizontal in [true, false] {
            let (w, h) = if horizontal { (360, 240) } else { (240, 360) };
            for reverse in [true, false] {
                let mut session = Session::default();
                let image = |n: usize, cover: bool| {
                    let mut pixels = Vec::with_capacity(w * h * 4);
                    for y in 0..h {
                        for x in 0..w {
                            let line = if horizontal { x } else { y };
                            let band = if reverse { 20..50 } else { 310..340 };
                            let v = if cover && band.contains(&line) {
                                238
                            } else {
                                rows[line + n]
                            };
                            pixels.extend_from_slice(&[v, v, v, 255]);
                        }
                    }
                    pixels
                };
                let (start, next) = if reverse { (90, 0) } else { (0, 90) };
                let base = image(start, false);
                let clean = image(next, false);
                let covered = image(next, true);
                let sample = |pixels: &[u8]| Frame::new(w, h, pixels, horizontal);
                assert_eq!(sample(&base).compare(&sample(&covered)).unwrap().3, 100);
                assert_eq!(
                    covered
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .zip(clean.as_chunks::<4>().0)
                        .filter(|(a, b)| a != b)
                        .count(),
                    7200
                );
                let feed = |s: &mut Session, input: &[u8], after| {
                    let mut checks = [true, after].into_iter();
                    let bytes = source::checked(|| checks.next().unwrap(), || Ok(input))?;
                    s.append_frame(w, h, bytes, horizontal, Instant::now())
                };
                feed(&mut session, &base, true).unwrap();
                session.roll.trim([4, 8]).unwrap();
                let before = session.roll.pixels().unwrap();
                assert!(feed(&mut session, &covered, false).is_err());
                assert_eq!(session.roll.pixels().unwrap(), before);
                assert_eq!(
                    (session.position, session.first, session.seam()),
                    (0, 0, None)
                );
                feed(&mut session, &clean, true).unwrap();
                assert_eq!(session.roll.len(), 450);
                let seam = session.seam();
                assert!(feed(&mut session, &covered, false).is_err());
                assert_eq!(session.seam(), seam);
                session.apply(Request::Undo).unwrap();
                assert_eq!(session.roll.margins(), [4, 8]);
                assert_eq!(session.roll.pixels().unwrap(), before);
            }
        }
    }

    #[test]
    fn rejected_trim_or_unmatched_frame_keeps_the_checkpoint() {
        let mut s = Session::default();
        for pos in [0, 44] {
            s.append_frame(W, H, &page(false, pos), false, Instant::now())
                .unwrap();
        }
        assert!(matches!(
            s.apply(Request::Trim([500, 0])),
            Ok(Reply::TrimError(_))
        ));
        s.append_frame(W, H, &vec![0; W * H * 4], false, Instant::now())
            .unwrap();
        assert_eq!(s.roll.count(), 2);
        s.apply(Request::Undo).unwrap();
        assert_eq!(s.roll.pixels().unwrap(), page(false, 0));
    }
}
