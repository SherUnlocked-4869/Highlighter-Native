//! One request in flight per scroll session. The worker owns its GDI surface,
//! previous samples and strip store. Pausing drops the desktop-sized DIB.
use super::*;
use matcher::Frame;
use std::{
    path::PathBuf,
    sync::mpsc::{Receiver, SyncSender, channel, sync_channel},
    time::Instant,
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
    Capture(Area, bool),
    Release,
    Trim([usize; 2]),
    Export(Button, [usize; 2], Option<PathBuf>, bool, Option<Saving>),
}
pub(super) enum Reply {
    Update {
        count: usize,
        width: usize,
        height: usize,
        preview: Option<Preview>,
        status: &'static str,
        confidence: u8,
        delay: Option<u32>,
    },
    Output(Button, usize, usize, Vec<u8>, bool),
    Saved(Option<&'static str>),
    Error(&'static str),
}

#[derive(Default)]
struct Session {
    canvas: Option<Canvas>,
    previous: Option<Frame>,
    roll: Roll,
    // Coordinates in an unbounded document. Only extend beyond either
    // recorded edge when scrolling back across an already captured section.
    position: i64,
    first: i64,
    cost: f64,
}
impl Session {
    fn tick(&mut self, area: Area, horizontal: bool) -> Result<Reply, &'static str> {
        let since = Instant::now();
        let error = "无法读取选区，请检查显示器和截图范围";
        if !placement::on_display(area) || area.w < 80 || area.h < 80 {
            return Err(error);
        }
        let (w, h) = (area.w as usize, area.h as usize);
        let length = if horizontal { w } else { h };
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
            status,
            confidence,
            delay: Some((period - cost).max(10.) as u32),
        })
    }

    fn apply(&mut self, r: Request) -> Result<Reply, &'static str> {
        match r {
            Request::Capture(a, horizontal) => self.tick(a, horizontal),
            Request::Release => unreachable!(),
            Request::Trim(values) => {
                self.roll.trim(values)?;
                let (width, height) = self.roll.size();
                Ok(Reply::Update {
                    count: self.roll.count(),
                    width,
                    height,
                    preview: Some(self.roll.preview()),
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
}
pub(super) fn start(hwnd: HWND) -> Option<Link> {
    let (tx, commands) = sync_channel(4);
    let (answers, rx) = channel();
    let window = hwnd as usize;
    std::thread::Builder::new()
        .name("long-capture".into())
        .spawn(move || {
            let mut state = Session::default();
            while let Ok(r) = commands.recv() {
                if matches!(r, Request::Release) {
                    state.canvas = None;
                    state.cost = 0.;
                    continue;
                }
                let response = state.apply(r).unwrap_or_else(Reply::Error);
                if answers.send(response).is_err()
                    || unsafe { PostMessageW(window as HWND, READY, 0, 0) } == 0
                {
                    break;
                }
            }
        })
        .ok()?;
    Some(Link { tx, rx })
}
