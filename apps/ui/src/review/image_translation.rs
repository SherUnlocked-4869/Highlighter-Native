//! One masked selection and one response. This tool never writes screenshot
//! history, conversation archives or temporary images.
use super::*;
use crate::answer::Reading;
use gpui::{Div, MouseButton, MouseMoveEvent, MouseUpEvent, RenderImage};
use highlighter_host::ai::image_translate as api;
use picture::{Viewport, Zoom};
use std::{
    cell::RefCell,
    fs::File,
    io::Write,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

mod view;

const TITLE: &str = "Highlighter 图片翻译";
const EDGE: u32 = 2048;

struct Source {
    original: [u32; 2],
    size: [u32; 2],
    preview: Arc<RenderImage>,
}

impl Source {
    fn new(width: u32, height: u32, bytes: Vec<u8>) -> Option<Self> {
        let mut image = image::RgbaImage::from_raw(width, height, bytes)?;
        let longest = width.max(height);
        if longest > EDGE {
            let fit = |v| {
                ((u64::from(v) * u64::from(EDGE) + u64::from(longest / 2)) / u64::from(longest))
                    .max(1) as u32
            };
            image = image::imageops::thumbnail(&image, fit(width), fit(height));
        }
        // GPUI and our encoder both consume the same top-down BGRA bytes.
        image::imageops::flip_vertical_in_place(&mut image);
        for pixel in image.pixels_mut() {
            pixel[3] = 255;
        }
        Some(Self {
            original: [width, height],
            size: [image.width(), image.height()],
            preview: Arc::new(RenderImage::new([image::Frame::new(image)])),
        })
    }
}

pub(crate) fn launch() {
    let Ok((width, height, bytes, ack)) = platform_win::session::image_translation_source() else {
        return;
    };
    let Some(source) = Source::new(width, height, bytes) else {
        return;
    };
    let (ready, signal) = async_channel::bounded(1);
    window_frame::run_tool(
        TITLE,
        [1080., 700.],
        [470., 500.],
        input::bind,
        move |w, cx| Translation::new(source, signal, w, cx),
        move || {
            ready
                .try_send(ack)
                .map_err(|_| std::io::ErrorKind::BrokenPipe.into())
        },
    );
}

enum Update {
    Delta(String),
    Done(Result<String, String>),
}

#[derive(Default)]
struct Output {
    text: String,
    complete: String,
    showing_previous: bool,
}
impl Output {
    fn visible(&self) -> &str {
        if self.showing_previous {
            &self.complete
        } else {
            &self.text
        }
    }
    fn begin(&mut self) {
        self.text.clear();
        self.showing_previous = !self.complete.is_empty();
    }
    fn append(&mut self, chunk: &str) {
        if !chunk.is_empty() {
            self.text.push_str(chunk);
            self.showing_previous = false;
        }
    }
    fn finish(&mut self, result: Result<String, String>) -> Result<(), String> {
        match result {
            Ok(text) => {
                self.complete = text;
                self.text.clear();
                self.showing_previous = true;
                Ok(())
            }
            Err(e) => {
                self.showing_previous = !self.complete.is_empty();
                if self.showing_previous {
                    self.text.clear();
                }
                Err(e)
            }
        }
    }
}

enum Opening<W = File> {
    Waiting,
    Ready(W),
    Open,
    Failed,
}

impl<W: Write> Opening<W> {
    fn acknowledge(&mut self, painted: Option<bool>) -> std::io::Result<bool> {
        let (Self::Ready(ack), Some(ok)) = (&mut *self, painted) else {
            return Ok(false);
        };
        let sent = ack.write_all(&[u8::from(ok)]);
        if !ok || sent.is_err() {
            *self = Self::Failed;
            sent?;
            return Err(std::io::Error::other("preview unavailable"));
        }
        *self = Self::Open;
        Ok(true)
    }
}

struct Translation {
    source: Source,
    port: Rc<RefCell<Viewport>>,
    painted: Option<bool>,
    opening: Opening,
    pan: Option<([f32; 2], [f32; 2])>,
    split: f32,
    split_drag: Option<layout::DividerDrag>,
    pinned: bool,
    focus: FocusHandle,
    picker: home::Picker,
    language: usize,
    destination: Option<api::Destination>,
    confirm: bool,
    remember: bool,
    remembered_target: Option<usize>,
    busy: Option<Arc<AtomicBool>>,
    reader: Entity<Reading>,
    output: Output,
    status: String,
    error: bool,
}

impl Drop for Translation {
    fn drop(&mut self) {
        if let Some(flag) = &self.busy {
            flag.store(true, Ordering::Release);
        }
    }
}

impl Translation {
    fn new(
        source: Source,
        ready: async_channel::Receiver<File>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        window_frame::install(w, cx, Some(TITLE));
        let focus = cx.focus_handle();
        w.focus(&focus, cx);
        let port = Viewport::restored(source.size, -1, [0.; 2]);
        cx.spawn(async move |view, cx| {
            if let Ok(ack) = ready.recv().await {
                let _ = view.update(cx, |this, cx| {
                    this.opening = Opening::Ready(ack);
                    this.open(cx);
                });
            }
        })
        .detach();
        Self {
            source,
            port: Rc::new(RefCell::new(port)),
            painted: None,
            opening: Opening::Waiting,
            pan: None,
            split: 0.5,
            split_drag: None,
            pinned: false,
            focus,
            picker: home::Picker::new(w, cx),
            language: 0,
            destination: None,
            confirm: true,
            remember: false,
            remembered_target: None,
            busy: None,
            reader: cx.new(Reading::new),
            output: Output::default(),
            status: String::new(),
            error: false,
        }
    }
    fn report(&mut self, status: impl Into<String>, error: bool, cx: &mut Context<Self>) {
        self.status = status.into();
        self.error = error;
        cx.notify();
    }
    // Do not start automatically until the exact upload has painted and
    // we have acknowledged the window. Never re-run on a DPI change.
    fn open(&mut self, cx: &mut Context<Self>) {
        match self.opening.acknowledge(self.painted) {
            Ok(false) => return,
            Ok(true) => {}
            Err(_) => return cx.quit(),
        }
        match api::destination() {
            Ok(dest) => {
                self.remembered_target = api::trusted_language(&dest);
                self.destination = Some(dest);
                if let Some(target) = self.remembered_target {
                    self.language = target;
                    self.remember = true;
                    self.start(cx);
                } else {
                    self.report("请确认发送范围和模型", false, cx);
                }
            }
            Err(reason) => self.report(reason, true, cx),
        }
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if self.busy.is_some()
            || self.painted != Some(true)
            || !matches!(self.opening, Opening::Open)
        {
            return;
        }
        let dest = match api::destination() {
            Ok(next) => next,
            Err(e) => {
                self.destination = None;
                self.confirm = true;
                self.remember = false;
                self.remembered_target = None;
                return self.report(e, true, cx);
            }
        };
        if self.destination.as_ref() != Some(&dest) {
            self.destination = Some(dest);
            self.remember = false;
            self.remembered_target = None;
            self.confirm = true;
            return self.report("图片翻译模型已更改，请重新确认", false, cx);
        }
        if self.remember && self.remembered_target != Some(self.language) {
            if let Err(e) = api::remember(&dest, self.language) {
                self.remember = self.remembered_target.is_some();
                return self.report(e, true, cx);
            }
            self.remembered_target = Some(self.language);
        }
        self.confirm = false;
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let (sender, receiver) = async_channel::bounded(32);
        let preview = self.source.preview.clone();
        let [width, height] = self.source.size;
        let language = self.language;
        let job = std::thread::Builder::new()
            .name("image-translation".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let pixels = preview.as_bytes(0).ok_or("原图显示失败")?;
                    api::translate(&dest, (width, height, pixels), language, &flag, |delta| {
                        if !flag.load(Ordering::Acquire)
                            && sender
                                .send_blocking(Update::Delta(delta.to_owned()))
                                .is_err()
                        {
                            flag.store(true, Ordering::Release);
                        }
                    })
                }))
                .unwrap_or_else(|_| Err("图片翻译失败".into()));
                let _ = sender.send_blocking(Update::Done(result));
            });
        if job.is_err() {
            return self.report("无法启动图片翻译", true, cx);
        }
        self.output.begin();
        self.busy = Some(cancel);
        self.report("正在翻译图片…", false, cx);
        self.refresh_text(cx);
        // Bound both queued tokens and UI relayouts. Idle windows do no work.
        let executor = cx.background_executor().clone();
        cx.spawn(async move |view, cx| {
            while let Ok(first) = receiver.recv().await {
                let mut chunk = String::new();
                let mut end = None;
                for update in std::iter::once(first)
                    .chain(std::iter::from_fn(|| receiver.try_recv().ok()))
                    .take(32)
                {
                    match update {
                        Update::Delta(delta) => chunk.push_str(&delta),
                        Update::Done(result) => {
                            end = Some(result);
                            break;
                        }
                    }
                }
                let finished = end.is_some();
                if view
                    .update(cx, |this, cx| this.receive(&chunk, end, cx))
                    .is_err()
                    || finished
                {
                    return;
                }
                executor.timer(Duration::from_millis(32)).await;
            }
            let _ = view.update(cx, |this, cx| {
                this.receive("", Some(Err("图片翻译失败".into())), cx)
            });
        })
        .detach();
    }
    fn refresh_text(&self, cx: &mut Context<Self>) {
        let streaming = self.busy.is_some() && !self.output.showing_previous;
        self.reader.update(cx, |reader, cx| {
            reader.set(self.output.visible(), streaming, cx)
        });
    }
    fn receive(
        &mut self,
        chunk: &str,
        end: Option<Result<String, String>>,
        cx: &mut Context<Self>,
    ) {
        let Some(cancel) = &self.busy else { return };
        let stopped = cancel.load(Ordering::Acquire);
        if !stopped {
            self.output.append(chunk);
        }
        if let Some(result) = end {
            self.busy = None;
            let result = if stopped {
                Err("已停止生成".into())
            } else {
                result
            };
            match self.output.finish(result) {
                Ok(()) => self.report("翻译完成", false, cx),
                Err(reason) => self.report(reason, !stopped, cx),
            }
        }
        self.refresh_text(cx);
        cx.notify();
    }
    fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(flag) = &self.busy {
            flag.store(true, Ordering::Release);
            self.report("正在停止…", false, cx);
        }
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let text = self.output.visible();
        if text.is_empty() {
            return;
        }
        let before = unsafe { GetClipboardSequenceNumber() };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_owned()));
        let copied = unsafe { GetClipboardSequenceNumber() } != before;
        self.report(
            if copied {
                "已复制"
            } else {
                "操作未完成"
            },
            !copied,
            cx,
        );
    }

    fn ocr(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        use highlighter_host::{
            image_pin::ImagePin,
            settings::{self, enabled},
        };
        if self.busy.is_some() || !matches!(self.opening, Opening::Open) {
            return;
        }
        if !enabled(settings::OCR) || !enabled(settings::TRANSLATION) {
            return self.report("请先启用文字识别和翻译", true, cx);
        }
        let [width, height] = self.source.size;
        let sent = home::handle(w).is_some_and(|hwnd| {
            self.source
                .preview
                .as_bytes(0)
                .and_then(|bytes| ImagePin::prepare(width, height, bytes))
                .is_some_and(|pin| pin.translate_ocr(hwnd))
        });
        if sent {
            w.remove_window();
        } else {
            self.report("无法打开截图 OCR 翻译", true, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_successful_first_frame_acknowledgement_enables_sending() {
        let mut reply = Vec::new();
        let mut startup = Opening::Waiting;
        assert!(!startup.acknowledge(Some(true)).unwrap());
        startup = Opening::Ready(&mut reply);
        assert!(!startup.acknowledge(None).unwrap());
        assert!(startup.acknowledge(Some(true)).unwrap());
        assert!(!startup.acknowledge(Some(true)).unwrap());
        assert_eq!(reply, vec![1]);
        let mut reply = Vec::new();
        let mut startup = Opening::Ready(&mut reply);
        assert!(startup.acknowledge(Some(false)).is_err());
        assert!(!startup.acknowledge(Some(true)).unwrap());
        assert_eq!(reply, vec![0]);
        let mut closed_pipe = Opening::Ready(&mut [0u8; 0][..]);
        assert!(closed_pipe.acknowledge(Some(true)).is_err());
        assert!(matches!(closed_pipe, Opening::Failed));
    }

    #[test]
    fn preview_is_top_down_and_opaque_with_no_change_in_color() {
        let src = Source::new(1, 2, vec![255, 0, 0, 0, 0, 0, 255, 22]).unwrap();
        assert_eq!(
            src.preview.as_bytes(0).unwrap(),
            &[0, 0, 255, 255, 255, 0, 0, 255]
        );
        let large = Source::new(4096, 18, vec![127; 4096 * 18 * 4]).unwrap();
        assert_eq!(large.size, [2048, 9]);
        assert_eq!(large.preview.as_bytes(0).unwrap().len(), 2048 * 9 * 4);
    }

    #[test]
    fn failed_or_cancelled_retry_keeps_prior_success() {
        let mut output = Output::default();
        output.begin();
        output.append("半段");
        assert!(output.finish(Err("截断".into())).is_err());
        assert_eq!(output.visible(), "半段");
        output.begin();
        output.finish(Ok("第一版".into())).unwrap();
        output.begin();
        assert_eq!(output.visible(), "第一版");
        output.append("第");
        output.append("二");
        assert_eq!(output.visible(), "第二");
        assert!(output.finish(Err("取消".into())).is_err());
        assert_eq!(output.visible(), "第一版");
        assert!(output.text.is_empty());
        output.begin();
        output.finish(Ok("第三版".into())).unwrap();
        assert_eq!(output.visible(), "第三版");
    }
}
