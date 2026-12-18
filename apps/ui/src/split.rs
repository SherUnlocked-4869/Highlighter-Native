//! Standalone editor. GPUI owns the preview, workers own image processing.
//! No transfer reads or replaces the system clipboard.
mod geometry;
mod output;
mod view;
use super::*;
use geometry::{Mode, Plan, Profile};
use gpui::{
    Div, EntityInputHandler, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels,
    Point, RenderImage, ScrollEvent,
};
use home::{control, note, title};
use image::{ImageDecoder, RgbaImage};
use platform_win::{locale::tr, tr_format};
use std::{
    cell::Cell,
    io::Write,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

struct Source {
    full: Arc<RgbaImage>,
    dim: [u32; 2],
    thumbnail: Arc<RenderImage>,
    thumb_size: [u32; 2],
}
impl Source {
    fn new(full: RgbaImage) -> Self {
        let dim = [full.width(), full.height()];
        let ratio = (2048. / dim[0].max(dim[1]) as f64).min(1.);
        let thumb_size = dim.map(|n| (n as f64 * ratio).round().max(1.) as u32);
        let mut preview = if thumb_size == dim {
            full.clone()
        } else {
            image::imageops::thumbnail(&full, thumb_size[0], thumb_size[1])
        };
        for p in preview.pixels_mut() {
            p.0.swap(0, 2)
        }
        let thumbnail = Arc::new(RenderImage::new([image::Frame::new(preview)]));
        Self {
            full: Arc::new(full),
            dim,
            thumbnail,
            thumb_size,
        }
    }
    fn open(path: PathBuf) -> Result<Self, &'static str> {
        let err = "无法读取图片，请选择 PNG、JPEG、WebP 或 BMP";
        let mut reader = image::ImageReader::open(path)
            .map_err(|_| err)?
            .with_guessed_format()
            .map_err(|_| err)?;
        if !matches!(
            reader.format(),
            Some(
                image::ImageFormat::Png
                    | image::ImageFormat::Jpeg
                    | image::ImageFormat::WebP
                    | image::ImageFormat::Bmp
            )
        ) {
            return Err(err);
        }
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(65535);
        limits.max_image_height = Some(65535);
        limits.max_alloc = Some(160 * 1024 * 1024);
        reader.limits(limits);
        let decoder = reader.into_decoder().map_err(|_| err)?;
        let (w, h) = decoder.dimensions();
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 33_554_432 {
            return Err("图片太大，无法载入");
        }
        let full = image::DynamicImage::from_decoder(decoder)
            .map_err(|_| err)?
            .into_rgba8();
        Ok(Self::new(full))
    }
}

// Keep progress separate from its caption. Changing the language midway
// through an export must not restart the job or invalidate its retry list.
enum Status {
    Message(&'static str),
    Writing(usize, usize),
    Exported(usize, PathBuf),
    Interrupted(&'static str, usize, usize),
}

impl From<&'static str> for Status {
    fn from(key: &'static str) -> Self {
        Self::Message(key)
    }
}

impl Status {
    fn caption(&self) -> String {
        match self {
            Self::Message(key) => tr(key).to_owned(),
            Self::Writing(written, total) => tr_format!(
                "正在导出 {written}/{total}", "Exporting {written}/{total}", "正在匯出 {written}/{total}"
            ),
            Self::Exported(written, folder) => tr_format!(
                "已导出 {written} 张 PNG 到 {}", "Exported {written} PNG to {}",
                "已匯出 {written} 張 PNG 到 {}", folder.display()
            ),
            Self::Interrupted(reason, written, remaining) => tr_format!(
                "{}，已写 {written} 张，待补 {remaining} 张",
                "{} · {written} written, {remaining} remaining",
                "{}，已寫入 {written} 張，待補 {remaining} 張", platform_win::locale::tr_error(reason)
            ),
        }
    }
}

struct Editor {
    source: Source,
    focus: FocusHandle,
    picker: crate::home::Picker,
    plan: Plan,
    past: Vec<Plan>,
    future: Vec<Plan>,
    picked: Option<(usize, usize)>,
    drag: Option<(f32, bool)>,
    fit: bool,
    zoom: f32,
    pan: [f32; 2],
    origin: Rc<Cell<Point<Pixels>>>,
    profile: Option<Profile>,
    boxes: bool,
    analyzing: bool,
    stop_analysis: Arc<AtomicBool>,
    version: u64,
    status: Status,
    amount: Entity<input::TextInput>,
    coordinate: Entity<input::TextInput>,
    pending: bool,
    export: Option<Arc<AtomicBool>>,
    retry: Option<(PathBuf, Vec<usize>)>,
}

impl Drop for Editor {
    fn drop(&mut self) {
        self.stop_analysis.store(true, Ordering::Release);
    }
}

pub(super) fn launch() {
    let Ok((w, h, mut bytes, mut ack)) = platform_win::session::split_source() else {
        return;
    };
    for pixel in bytes.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    let Some(mut rgba) = RgbaImage::from_raw(w, h, bytes) else {
        return;
    };
    image::imageops::flip_vertical_in_place(&mut rgba);
    gpui_platform::application().run(move |cx: &mut App| {
        input::bind(cx);
        let Some(display) = home::display(cx) else {
            cx.quit();
            return;
        };
        let area = display.visible_bounds().size;
        let display_id = Some(display.id());
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let window = cx.open_window(
            WindowOptions {
                display_id,
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    display_id,
                    size(px(1180.).min(area.width), px(820.).min(area.height)),
                    cx,
                ))),
                window_min_size: Some(size(px(720.).min(area.width), px(560.).min(area.height))),
                titlebar: window_frame::custom_titlebar("Highlighter 智能拆图"),
                ..Default::default()
            },
            move |w, cx| cx.new(|cx| Editor::new(Source::new(rgba), w, cx)),
        );
        cx.spawn(async move |cx| {
            if window.await.is_ok() {
                cx.update(|cx| cx.activate(true));
                let _ = ack.write_all(&[1]);
            } else {
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}

fn set_input(input: &Entity<input::TextInput>, value: String, w: &mut Window, cx: &mut App) {
    input.update(cx, |f, cx| {
        let n = f.query().encode_utf16().count();
        if f.query() != value {
            f.replace_text_in_range(Some(0..n), &value, w, cx);
        }
    });
}
impl Editor {
    fn new(source: Source, w: &mut Window, cx: &mut Context<Self>) -> Self {
        window_frame::install(w, cx, Some("Highlighter 智能拆图"));
        let focus = cx.focus_handle();
        let picker = crate::home::Picker::new(w, cx);
        let amount = input::field(cx, w, "份数或步长", "", 1, String::new());
        let coordinate = input::field(cx, w, "切线坐标", "源图像素", 2, String::new());
        for f in [&amount, &coordinate] {
            f.update(cx, |input, _| input.compact = true);
        }
        w.focus(&focus, cx);
        let mut editor = Self {
            plan: Plan::new(source.dim, Mode::Smart),
            source,
            focus,
            picker,
            amount,
            coordinate,
            past: vec![],
            future: vec![],
            picked: None,
            drag: None,
            fit: true,
            zoom: 1.,
            pan: [0.; 2],
            origin: Rc::default(),
            profile: None,
            boxes: false,
            analyzing: false,
            stop_analysis: Arc::default(),
            version: 0,
            status: "".into(),
            pending: false,
            export: None,
            retry: None,
        };
        editor.sync(w, cx);
        editor.analyze(cx);
        editor
    }
    fn analyze(&mut self, cx: &mut Context<Self>) {
        self.stop_analysis.store(true, Ordering::Release);
        self.stop_analysis = Arc::default();
        let stop = self.stop_analysis.clone();
        let version = self.version;
        let source = self.source.thumbnail.clone();
        let [w, h] = self.source.thumb_size;
        let dim = self.source.dim;
        self.analyzing = true;
        self.status = "正在分析文字与空白…".into();
        cx.spawn(async move |editor, cx| {
            let result = cx
                .background_spawn(async move {
                    let pixels = RgbaImage::from_raw(w, h, source.as_bytes(0)?.to_owned())?;
                    Profile::analyze(&pixels, dim, &stop)
                })
                .await;
            let _ = editor.update(cx, |this, cx| {
                if version != this.version {
                    return;
                }
                this.analyzing = false;
                this.profile = result;
                if this.plan.mode == Mode::Smart
                    && !this.plan.manual
                    && !this.pending
                    && this.export.is_none()
                {
                    let selected = this.plan.chosen.clone();
                    let _ = this.plan.compute(dim, this.profile.as_ref());
                    this.plan.chosen = selected;
                    this.picked = None;
                    this.drag = None;
                } else if this.plan.mode == Mode::Smart
                    && this.plan.manual
                    && let Some(profile) = &this.profile
                {
                    for (d, cuts) in this.plan.cuts.iter_mut().enumerate() {
                        for cut in cuts {
                            cut.pending |= profile.unsafe_at(d, cut.pos);
                        }
                    }
                }
                if matches!(this.status, Status::Message("正在分析文字与空白…")) {
                    this.status = if this.profile.as_ref().is_some_and(|p| p.ocr) {
                        "准备就绪"
                    } else {
                        "文字识别不可用，智能模式按图像空白建议切线"
                    }
                    .into();
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn locked(&self) -> bool {
        self.pending || self.export.is_some()
    }
    fn axis(&self) -> usize {
        self.picked.map(|p| p.0).unwrap_or(self.plan.axis.min(1))
    }
    fn sync(&self, w: &mut Window, cx: &mut Context<Self>) {
        let d = self.axis();
        let value = if self.plan.mode == Mode::Precise {
            self.plan.step[d].to_string()
        } else {
            self.plan.count[d].to_string()
        };
        set_input(&self.amount, value, w, cx);
        let position = self
            .picked
            .map(|(d, i)| self.plan.cuts[d][i].pos.to_string())
            .unwrap_or_default();
        set_input(&self.coordinate, position, w, cx);
        cx.notify();
    }
    fn remember(&mut self) {
        if self.past.len() == 50 {
            self.past.remove(0);
        }
        self.past.push(self.plan.clone());
        self.future.clear();
        self.retry = None;
    }
    fn undo(&mut self, redo: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        let Some(next) = (if redo {
            self.future.pop()
        } else {
            self.past.pop()
        }) else {
            return;
        };
        let old = std::mem::replace(&mut self.plan, next);
        if redo {
            self.past.push(old)
        } else {
            self.future.push(old)
        }
        self.picked = None;
        self.drag = None;
        self.retry = None;
        self.status = if redo { "已重做" } else { "已撤销" }.into();
        self.sync(w, cx);
    }
    fn recompute(&mut self, mut next: Plan, w: &mut Window, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        if let Err(err) = next.compute(self.source.dim, self.profile.as_ref()) {
            self.status = err.into();
            cx.notify();
            return;
        }
        if self.plan.manual {
            let question = w.prompt(
                gpui::PromptLevel::Warning,
                tr("切换模式会重算切线，当前手动调整的切线将丢失。"),
                None,
                &[tr("保留当前布局"), tr("用新参数重算")],
                cx,
            );
            self.pending = true;
            cx.spawn_in(w, async move |editor, cx| {
                let yes = matches!(question.await, Ok(1));
                let _ = editor.update_in(cx, |this, w, cx| {
                    this.pending = false;
                    if yes {
                        let _ = next.compute(this.source.dim, this.profile.as_ref());
                        this.replace(next, w, cx)
                    } else {
                        this.sync(w, cx)
                    }
                });
            })
            .detach();
        } else {
            self.replace(next, w, cx)
        }
    }
    fn replace(&mut self, next: Plan, w: &mut Window, cx: &mut Context<Self>) {
        self.remember();
        self.plan = next;
        self.picked = None;
        self.drag = None;
        self.status = if self.analyzing && self.plan.mode == Mode::Smart {
            "正在分析文字与空白…"
        } else {
            "准备就绪"
        }
        .into();
        self.sync(w, cx);
    }
    fn apply_amount(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let mut next = self.plan.clone();
        let value = self.amount.read(cx).query().trim();
        for d in 0..2 {
            if d != next.axis && next.axis != 2 {
                continue;
            }
            if next.mode == Mode::Precise {
                next.step[d] = value.parse().unwrap_or(0.);
            } else {
                next.count[d] = value.parse().unwrap_or(0);
            }
        }
        self.recompute(next, w, cx);
    }
    fn change(
        &mut self,
        d: usize,
        index: Option<usize>,
        pos: u32,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.locked() {
            return;
        }
        if index.is_some_and(|i| self.plan.cuts[d][i].pos == pos) {
            return;
        }
        let mut next = self.plan.clone();
        match next.change(d, index, pos, self.source.dim, self.profile.as_ref()) {
            Err(e) => self.status = e.into(),
            Ok(i) => {
                if !self.drag.is_some_and(|(_, moved)| moved) {
                    self.remember();
                    if let Some((_, moved)) = &mut self.drag {
                        *moved = true;
                    }
                }
                self.plan = next;
                self.picked = Some((d, i));
                self.status = "已手调".into();
                self.sync(w, cx);
            }
        }
        cx.notify();
    }
    fn apply_position(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some((d, i)) = self.picked {
            let pos = self.coordinate.read(cx).query().trim().parse().unwrap_or(0);
            self.change(d, Some(i), pos, w, cx);
        }
    }
    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.picker.is_open() || self.locked() {
            return;
        }
        let k = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        if self.amount.focus_handle(cx).is_focused(w)
            || self.coordinate.focus_handle(cx).is_focused(w)
        {
            if k != "enter"
                || self.amount.read(cx).composing()
                || self.coordinate.read(cx).composing()
            {
                return;
            }
            if self.amount.focus_handle(cx).is_focused(w) {
                self.apply_amount(w, cx)
            } else {
                self.apply_position(w, cx)
            }
            w.focus(&self.focus, cx);
        } else if m.control && matches!(k, "z" | "y") {
            self.undo(k == "y" || m.shift, w, cx)
        } else if k == "escape" {
            self.picked = None;
            self.drag = None;
            self.sync(w, cx)
        } else if let Some((d, i)) = self.picked {
            match k {
                "delete" | "backspace" => {
                    self.remember();
                    self.plan.cuts[d].remove(i);
                    self.plan.chosen =
                        vec![true; (1 + self.plan.cuts[0].len()) * (1 + self.plan.cuts[1].len())];
                    self.plan.manual = true;
                    self.picked = None;
                    self.drag = None;
                    self.sync(w, cx);
                }
                "up" | "down" | "left" | "right" => {
                    let step = if m.shift { 10 } else { 1 };
                    let pos = self.plan.cuts[d][i].pos;
                    let pos = if matches!(k, "left" | "up") {
                        pos.saturating_sub(step)
                    } else {
                        pos + step
                    };
                    self.change(d, Some(i), pos, w, cx)
                }
                _ => return,
            }
        } else {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }
}
