//! One review session with ordered crops. Keep originals in bottom-up BGRA
//! and share them with the current operation. Only confirmation sends crops.
mod changes;
#[cfg(all(test, todo_view_tests))]
mod fixture;
mod export;
mod formula;
mod local;
mod regions;
mod results;
mod sources;
mod stage;
use super::*;
use crate::home::panel_color as rgb;
use gpui::{
    Div, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    RenderImage, ScrollHandle, Stateful,
};
use highlighter_host::ai::vision::{self, Block, Destination, Kind};
use home::note;
use platform_win::{locale::tr, session::document as transfer, tr_format};
use sources::{Region, Source};
use std::{
    cell::Cell,
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

type Rect = [u32; 4];
const MAX_REGIONS: usize = 12;
const LINE: u32 = 0xdbe2ea;
const PRIMARY: u32 = 0x165fa9;
const PAPER: u32 = 0xf3f5f8;

pub(super) fn launch() {
    let Ok((
        transfer::Page {
            width,
            height,
            pixels,
        },
        inbox,
    )) = transfer::open()
    else {
        return;
    };
    let (send, requests) = async_channel::bounded::<sources::Request>(1);
    window_frame::run_tool(
        "Highlighter 文档识别", [1120., 780.], [480., 440.], input::bind,
        move |w, cx| {
            sources::listen(requests, w, cx);
            Document::new(width, height, pixels, w, cx)
        },
        move || sources::receive(inbox, send),
    );
}

struct Row {
    id: usize,
    region: usize,
    kind: Kind,
    level: u8,
    inline: bool,
    rect: Option<Rect>,
    text: String,
    // Keep the editor text when toggling a block's type, but never put
    // hidden paragraph or formula text into an exported image caption.
    figure_caption: bool,
    locations: Option<local::Mapping>,
    editor: Option<Entity<input::TextInput>>,
    picture: Option<Arc<RenderImage>>,
    picture_bounds: Option<Rect>,
    picture_scroll: Option<ScrollHandle>,
    expanded: bool,
}
struct Document {
    focus: FocusHandle,
    picker: crate::home::Picker,
    divider: FocusHandle,
    sources: Vec<Source>,
    source: usize,
    display: Arc<RenderImage>,
    displayed: Rect,
    image_bounds: Rc<Cell<Bounds<Pixels>>>,
    split: f32,
    show_result: bool,
    scroll: ScrollHandle,
    list: ListState,
    picture_cache: VecDeque<(usize, usize)>,
    review: bool,
    regions: Vec<Region>,
    region: usize,
    selected: Option<usize>,
    draw: Option<stage::Draw>,
    drag: Option<stage::Drag>,
    draft: Option<Rect>,
    adjusting: Option<usize>,
    destination: Option<Destination>,
    rows: Vec<Row>,
    next_id: usize,
    queue: VecDeque<usize>,
    active: Option<usize>,
    failed: Vec<Option<String>>,
    cancel: Arc<AtomicBool>,
    exporting: bool,
    changes: changes::Changes,
    status: String,
}
impl Drop for Document {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

fn button(id: impl Into<gpui::ElementId>, label: &'static str, enabled: bool) -> Stateful<Div> {
    home::action_button(id, tr(label).into(), false, enabled)
        .flex_none()
        .h(px(28.))
        .px(px(8.))
        .rounded(home::general::edge(6.))
        .text_size(px(12.))
}
fn horizontal() -> Div {
    div().flex().items_center().gap(px(6.))
}
fn narrow_layout(w: &Window) -> bool {
    window_frame::breakpoint_width(w) < px(720.)
}
fn pane_head() -> Div {
    horizontal()
        .flex_none()
        .h(px(36.))
        .px(px(14.))
        .bg(rgb(0xffffff))
        .border_b_1()
        .border_color(rgb(LINE))
        .text_color(rgb(0x647487))
        .text_size(px(11.))
}
fn dimensions([x, y, r, b]: Rect) -> (u32, u32) {
    (r - x, b - y)
}

impl Document {
    fn new(
        width: u32,
        height: u32,
        pixels: Vec<u8>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        window_frame::install(w, cx, Some("Highlighter 文档识别"));
        let view = cx.weak_entity();
        w.on_window_should_close(cx, move |w, cx| {
            view.update(cx, |this, cx| {
                this.request_close(w, cx);
                false
            }).unwrap_or(true)
        });
        Self::panel(
            width,
            height,
            pixels,
            vision::destination().ok(),
            changes::Changes::new(w),
            w,
            cx,
        )
    }

    fn panel(
        width: u32,
        height: u32,
        pixels: Vec<u8>,
        destination: Option<Destination>,
        changes: changes::Changes,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        w.focus(&focus, cx);
        let picker = crate::home::Picker::new(w, cx);
        let full = [0, 0, width, height];
        let pixels = Arc::new(pixels);
        let display = stage::thumbnail(width, height, &pixels, full, 1600);
        Self {
            focus,
            picker,
            divider: cx.focus_handle().tab_stop(true),
            sources: vec![Source {
                number: 1,
                width,
                height,
                pixels,
            }],
            source: 0,
            display,
            displayed: full,
            image_bounds: Rc::default(),
            split: 0.45,
            show_result: false,
            scroll: ScrollHandle::new(),
            list: ListState::new(0, ListAlignment::Top, px(140.)),
            picture_cache: VecDeque::new(),
            review: true,
            regions: vec![Region::full(0, full)],
            region: 0,
            selected: None,
            draw: None,
            drag: None,
            draft: None,
            adjusting: None,
            destination,
            rows: vec![],
            next_id: 0,
            queue: VecDeque::new(),
            active: None,
            failed: vec![],
            cancel: Arc::new(AtomicBool::new(false)),
            exporting: false,
            changes,
            status: String::new(),
        }
    }
    fn busy(&self) -> bool {
        self.active.is_some() || self.exporting
    }
    fn full(&self) -> Rect {
        self.sources[self.source].full()
    }
    fn summary(&self) -> String {
        let figures = self
            .rows
            .iter()
            .filter(|row| row.kind == Kind::Figure)
            .count();
        tr_format!(
            "{} 个块 · {figures} 张插图",
            "Blocks {} · Figures {figures}",
            "{} 個區塊 · {figures} 張插圖",
            self.rows.len()
        )
    }
    fn start(&mut self, single: Option<usize>, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.regions.is_empty() {
            return;
        }
        if let Some(index) = single {
            if !self.failed.get(index).is_some_and(Option::is_some) {
                return;
            }
            self.failed[index] = None;
            self.queue.push_back(index);
        } else {
            if !self.review {
                return;
            }
            self.review = false;
            self.failed = vec![None; self.regions.len()];
            self.queue = (0..self.regions.len()).collect();
            self.scroll = ScrollHandle::new();
            self.set_region(0, cx);
            self.keep_confirmed_sources();
        }
        self.stop_draw();
        self.show_result = true;
        self.cancel = Arc::new(AtomicBool::new(false));
        self.next(w, cx);
    }
    fn cancel_run(&mut self, cx: &mut Context<Self>) {
        self.cancel.store(true, Ordering::Release);
        for index in self.queue.drain(..) {
            self.failed[index] = Some("已取消".into());
        }
        self.status = "已取消".into();
        cx.notify();
    }
    fn next(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.queue.pop_front() else {
            self.active = None;
            self.status = if self.cancel.load(Ordering::Acquire) {
                "已取消".into()
            } else if self.failed.iter().any(Option::is_some) {
                "部分选区失败".into()
            } else {
                String::new()
            };
            cx.notify();
            return;
        };
        self.active = Some(index);
        self.status.clear();
        cx.notify();
        let Region { source, rect, .. } = self.regions[index];
        let Source {
            width,
            height,
            pixels: buffer,
            ..
        } = self.sources[source].clone();
        let dest = self.destination.clone();
        let cancel = self.cancel.clone();
        cx.spawn_in(w, async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    if cancel.load(Ordering::Acquire) {
                        return Err("已取消".to_owned());
                    }
                    if let Some(destination) = dest {
                        vision::recognize(&destination, width, height, &buffer, rect, &cancel)
                            .map(|blocks| (blocks, None))
                    } else {
                        local::read(width, height, &buffer, rect, &cancel)
                            .map(local::Mapping::paragraph)
                            .map_err(str::to_owned)
                    }
                })
                .await;
            let _ = this.update_in(cx, |this, w, cx| {
                if this.active != Some(index) {
                    return;
                }
                if this.cancel.load(Ordering::Acquire) {
                    this.failed[index] = Some("已取消".into());
                } else {
                    match result {
                        Ok((blocks, locations)) if !blocks.is_empty() => {
                            let at = this
                                .rows
                                .iter()
                                .position(|r| r.region > index)
                                .unwrap_or(this.rows.len());
                            let count = blocks.len();
                            for (offset, block) in blocks.into_iter().enumerate() {
                                this.insert_block(at + offset, index, block);
                            }
                            this.rows[at].locations = locations;
                            this.list.splice(at..at, count);
                        }
                        Ok(_) => this.failed[index] = Some("没有可显示的块".into()),
                        Err(error) => this.failed[index] = Some(error),
                    }
                }
                this.next(w, cx);
            });
        })
        .detach();
    }
    fn export(&mut self, action: export::Action, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.review || self.rows.is_empty() {
            return;
        }
        let Some(owner) = home::handle(w).map(|handle| handle as usize) else {
            return;
        };
        let blocks = self
            .rows
            .iter()
            .map(|row| {
                (
                    self.regions[row.region].source,
                    Block {
                        kind: row.kind,
                        level: row.level,
                        inline: row.inline,
                        text: if row.kind == Kind::Figure && !row.figure_caption {
                            String::new()
                        } else {
                            row.value(cx).to_owned()
                        },
                        rect: row.rect,
                    },
                )
            })
            .collect::<Vec<_>>();
        let sources = self.sources.clone();
        let generation = self.changes.begin_export();
        self.exporting = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { export::run(action, owner, &sources, &blocks) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.exporting = false;
                this.changes.complete(generation, matches!(action, export::Action::ExportMarkdown)
                    && result.as_ref().is_ok_and(|message| !message.is_empty()));
                this.status = result.unwrap_or_else(|reason| reason);
                cx.notify();
            });
        })
        .detach();
    }

    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        match key {
            "escape" if self.drag.is_some() || self.draw.is_some() || self.adjusting.is_some() => {
                self.stop_draw()
            }
            "escape" if self.active.is_some() => self.cancel_run(cx),
            "escape" if !self.exporting => self.request_close(w, cx),
            "enter" if self.adjusting.is_some() => self.commit_adjustment(cx),
            "left" | "right" if self.divider.is_focused(w) => {
                self.split =
                    (self.split + if key == "left" { -0.02 } else { 0.02 }).clamp(0.30, 0.70);
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn scope(&self) -> String {
        let whole = self.regions.iter()
            .filter(|r| r.rect == self.sources[r.source].full()).count();
        let local = self.regions.len() - whole;
        tr_format!(
            "整图 {whole} 张 · 局部 {local} 块",
            "{whole} full images · {local} crops",
            "整圖 {whole} 張 · 局部 {local} 塊"
        )
    }

    fn crop_button(&self, keep: bool, label: &'static str, enabled: bool, cx: &Context<Self>) -> Stateful<Div> {
        let source = self.source;
        button(if keep { "doc-append" } else { "doc-add" }, label, enabled)
            .when(enabled, |b| b.on_click(cx.listener(move |this, _, w, cx| {
                let auto = regions::automatic(&this.regions, source).is_some();
                if !this.review || this.source != source || (keep && !auto)
                    || (this.regions.len() >= MAX_REGIONS && (keep || !auto))
                {
                    return;
                }
                this.stop_draw();
                this.status.clear();
                this.draw = Some(stage::Draw::Region(if keep {
                    regions::Crop::KeepFull
                } else {
                    regions::Crop::Local
                }));
                this.show_result = false;
                w.focus(&this.focus, cx);
                cx.notify();
            })))
    }

    fn review_panel(&self, cx: &Context<Self>) -> Stateful<Div> {
        let destination = self
            .destination
            .as_ref()
            .map(|d| {
                tr_format!(
                    "将发送选区图片和识别指令至 {} · {}，可能产生费用。",
                    "Selected images and recognition instructions will be sent to {} · {}. Charges may apply.",
                    "將傳送選區圖片與辨識指令至 {} · {}，可能產生費用。",
                    d.name,
                    d.model
                )
            })
            .unwrap_or_else(|| tr("本机识字和编辑，不发送图片").to_owned());
        let mut rows = div()
            .id("review-rows")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .p(px(14.))
            .child(div().mb_2().child(destination))
            .when_some(self.destination.as_ref(), |d, target| {
                d.child(note(target.document_address()).mb_2())
            })
            .child(note("确认前，再次截图并选择「文档识别」可追加源图。").mb_3());
        let count = self.regions.len();
        if self.regions.iter().any(|r| {
            r.rect == self.sources[r.source].full()
                && self
                    .regions
                    .iter()
                    .any(|other| other.source == r.source && other.rect != r.rect)
        }) {
            rows = rows.child(
                note("列表同时包含整图和局部选区。只需局部时请移除整图。")
                    .text_color(rgb(0x9c580c))
                    .mb_2(),
            );
        }
        for index in 0..count {
            let region = self.regions[index];
            let (width, height) = dimensions(region.rect);
            let size = if region.rect == self.sources[region.source].full() {
                format!("{} · {width} × {height}", tr("整图"))
            } else {
                format!("{width} × {height} px")
            };
            let mut row = horizontal()
                .mb_2()
                .flex_wrap()
                .child(home::note(format!("{}.", index + 1)))
                .child(
                    div()
                        .id(("doc-area", index))
                        .cursor_pointer()
                        .px_2()
                        .py_1()
                        .rounded(home::general::edge(6.))
                        .bg(rgb(if index == self.region {
                            0xdcecff
                        } else {
                            PAPER
                        }))
                        .when(index == self.region, |d| d.text_color(home::selected_text()))
                        .child(self.region_label(index))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.review {
                                return;
                            }
                            this.set_region(index, cx);
                            this.show_result = false;
                        })),
                )
                .child(note(size).text_size(px(11.)));
            for (key, label, delta) in [("review-up", "上移", -1isize), ("review-down", "下移", 1)]
            {
                let other = index.wrapping_add_signed(delta);
                row = row.child(button((key, index), label, other < count).when(
                    other < count,
                    |b| {
                        b.on_click(cx.listener(move |this, _, _, cx| {
                            if !this.review
                                || index >= this.regions.len()
                                || other >= this.regions.len()
                            {
                                return;
                            }
                            this.regions.swap(index, other);
                            if this.region == index {
                                this.region = other;
                            } else if this.region == other {
                                this.region = index;
                            }
                            this.stop_draw();
                            cx.notify();
                        }))
                    },
                ));
            }
            rows =
                rows.child(
                    row.child(button(("review-remove", index), "移除", true).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if index >= this.regions.len() {
                                return;
                            }
                            this.remove_region(index, cx);
                        }),
                    )),
                );
        }
        let auto = regions::automatic(&self.regions, self.source).is_some();
        let add = count < MAX_REGIONS;
        let reviewed_destination = self.destination.clone();
        // An incoming capture cannot ride along on a click rendered for an
        // older set of regions. The user must see the revised list first.
        let reviewed = self.regions.clone();
        let can_submit = count != 0 && self.draw.is_none() && self.drag.is_none();
        let submit = if self.destination.is_some() {
            "确认发送并识别"
        } else {
            "在本地编辑"
        };
        rows.child(div().mt_2().mb_2().child(self.scope())).child(
            horizontal()
                .flex_wrap()
                .mt_2()
                .child(self.crop_button(false,
                    if auto { "框选局部并替换整图" } else { "在源图上再框选" },
                    add || auto, cx))
                .when(auto, |d| d.child(self.crop_button(true, "保留整图并追加", add, cx)))
                .child(
                    button("doc-reset", "恢复预览选区", true).on_click(cx.listener(
                        |this, _, _, cx| {
                            if !this.review {
                                return;
                            }
                            this.regions = this
                                .sources
                                .iter()
                                .enumerate()
                                .map(|(source, image)| Region::full(source, image.full()))
                                .collect();
                            this.set_region(0, cx);
                        },
                    )),
                )
                .child(
                    home::action_button(("doc-start", self.sources.len()), tr(submit).into(), true, can_submit)
                        .h(px(28.))
                        .when(can_submit, |v| {
                            v.on_click(cx.listener(move |this, _, w, cx| {
                                if this.review
                                    && this.draw.is_none()
                                    && this.drag.is_none()
                                    && this.regions == reviewed
                                    && this.destination == reviewed_destination
                                {
                                    if this.destination.is_some() {
                                        let current = vision::destination().ok();
                                        if current != this.destination {
                                            this.destination = current;
                                            this.status = "视觉模型配置已变化，请重新确认".into();
                                            cx.notify();
                                            return;
                                        }
                                    }
                                    this.start(None, w, cx);
                                }
                            }))
                        }),
                ),
        )
    }
    fn result_pane(&self, cx: &Context<Self>) -> Div {
        let mut pane = div()
            .flex_1()
            .h_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(PAPER))
            .child(
                pane_head()
                    .child(tr("识别结果"))
                    .child(div().flex_1())
                    .when(!self.review, |d| d.child(self.summary())),
            );
        if self.review {
            return pane.child(self.review_panel(cx));
        }
        let mut notices = div()
            .id("doc-notices")
            .max_h(px(120.))
            .overflow_y_scroll()
            .flex_none();
        for (index, reason) in self.failed.iter().enumerate() {
            let Some(reason) = reason else { continue };
            notices = notices.child(
                horizontal()
                    .px_3()
                    .py_1()
                    .bg(rgb(0xfff6ee))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_ellipsis()
                            .text_size(px(12.))
                            .child(tr_format!(
                                "选区 {} · 该选区识别失败  {}",
                                "Region {} · Recognition failed  {}",
                                "選區 {} · 該選區辨識失敗  {}",
                                index + 1,
                                platform_win::locale::tr_error(reason)
                            )),
                    )
                    .when(self.destination.is_none(), |row| {
                        row.child(
                            button(("manual-ocr", index), "手动输入", !self.busy()).when(!self.busy(), |b| b.on_click(
                                cx.listener(move |this, _, w, cx| this.manual_text(index, w, cx)),
                            )),
                        )
                    })
                    .child(
                        button(("retry", index), "重试该选区", !self.busy()).when(!self.busy(), |b| b.on_click(
                            cx.listener(move |this, _, w, cx| this.start(Some(index), w, cx)),
                        )),
                    ),
            );
        }
        let owner = cx.entity().downgrade();
        pane = pane.child(notices);
        if self.rows.is_empty() {
            pane.child(
                note(if self.active.is_some() {
                    "正在分析版面…"
                } else {
                    "没有可显示的块"
                })
                .p_4(),
            )
        } else {
            pane.child(
                div().flex_1().min_h_0().child(
                    list(self.list.clone(), move |index, w, cx| {
                        owner
                            .update(cx, |this, cx| {
                                this.render_row(index, w, cx).into_any_element()
                            })
                            .unwrap_or_else(|_| div().into_any_element())
                    })
                    .size_full(),
                ),
            )
        }
    }
}

impl Render for Document {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = crate::palette::Palette::current(w);
        let area = w.viewport_size();
        let width = f32::from(area.width);
        let narrow = narrow_layout(w);
        let height = f32::from(area.height) - 122.;
        let summary = if !self.status.is_empty() {
            platform_win::locale::tr_error(&self.status)
        } else if let Some(index) = self.active {
            tr_format!(
                "正在分析版面… 选区 {} / {}",
                "Analyzing layout… Region {} / {}",
                "正在分析版面… 選區 {} / {}",
                index + 1,
                self.regions.len()
            )
        } else if self.review {
            self.scope()
        } else {
            self.summary()
        };
        let badge = if self.cancel.load(Ordering::Acquire) {
            "已取消"
        } else if self.failed.iter().any(Option::is_some) {
            "部分选区失败"
        } else if self.destination.is_none() {
            "本机识字"
        } else {
            "视觉模型"
        };
        let head = window_frame::title_region()
            .flex()
            .items_center()
            .gap(px(6.))
            .h(px(64.))
            .flex_none()
            .px_4()
            .border_b_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_size(px(16.))
                            .child(tr("文档识别")),
                    )
                    .child(note(summary).text_ellipsis()),
            )
            .when(narrow, |d| {
                let mut views = home::segments().flex_none().flex_nowrap();
                for (id, name, result) in
                    [("doc-before", "原图", false), ("doc-after", "结果", true)]
                {
                    views = views.child(
                        home::segment(id, tr(name), self.show_result == result)
                            .occlude()
                            .px(px(8.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.show_result = result;
                                cx.notify();
                            })),
                    );
                }
                d.child(views)
            })
            .child(
                div()
                    .occlude()
                    .rounded_full()
                    .px_3()
                    .py_1()
                    .text_size(px(11.))
                    .bg(rgb(0xe9f2fb))
                    .text_color(theme.on_soft)
                    .child(tr(badge)),
            )
            .child(
                crate::panel_chrome::close("doc-close").tab_index(0)
                    .on_click(cx.listener(|this, _, w, cx| this.request_close(w, cx))),
            );
        let mut panes = div().flex_1().min_h_0().flex();
        if !narrow || !self.show_result {
            panes = panes.child(self.source_pane(
                if narrow { width } else { width * self.split },
                height,
                cx,
            ));
        }
        if !narrow {
            panes = panes.child(self.splitter(cx));
        }
        if !narrow || self.show_result {
            panes = panes.child(self.result_pane(cx));
        }
        let enabled = !self.busy()
            && !self.review
            && !self.rows.is_empty()
            && self.adjusting.is_none()
            && self.draw.is_none();
        let mut actions = horizontal()
            .flex_none()
            .h(px(58.))
            .px_4()
            .border_t_1()
            .border_color(rgb(LINE));
        if self.active.is_some() {
            actions = actions.child(
                button("doc-cancel", "取消", !self.cancel.load(Ordering::Acquire))
                    .when(!self.cancel.load(Ordering::Acquire), |d| d.on_click(cx.listener(|this, _, _, cx| this.cancel_run(cx)))),
            );
        }
        actions = actions.child(div().flex_1());
        for (key, label, action, primary) in [
            (
                "doc-copy",
                "复制 Markdown",
                export::Action::CopyMarkdown,
                false,
            ),
            (
                "doc-save",
                "导出 Markdown",
                export::Action::ExportMarkdown,
                true,
            ),
        ] {
            actions = actions.child(
                home::action_button(key, tr(label).into(), primary, enabled)
                    .h(px(36.))
                    .when(enabled, |v| {
                        v.on_click(cx.listener(move |this, _, w, cx| this.export(action, w, cx)))
                    }),
            );
        }
        div()
            .id("document")
            .font_family("Segoe UI Variable Text")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0xffffff))
            .text_size(px(13.5))
            .text_color(rgb(0x243445))
            .on_key_down(cx.listener(Self::key))
            .on_key_down(home::tab_navigation)
            .on_mouse_move(cx.listener(Self::moved))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::up))
            .child(head)
            .child(panes)
            .child(actions)
    }
}
