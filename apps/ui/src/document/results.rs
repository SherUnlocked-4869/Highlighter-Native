use super::*;
use stage::Draw;

const KINDS: [Kind; 5] = [
    Kind::Heading,
    Kind::Paragraph,
    Kind::Formula,
    Kind::Figure,
    Kind::Caption,
];
const LABELS: [&str; 5] = ["标题", "正文", "公式", "插图", "图注"];

impl Row {
    pub(super) fn positions(&self, cx: &App) -> Option<&local::Mapping> {
        self.locations.as_ref().filter(|map| {
            !matches!(self.kind, Kind::Figure | Kind::Formula)
                && self.value(cx) == map.original.as_str()
                && !self.editor.as_ref().is_some_and(|e| e.read(cx).composing())
        })
    }
    pub(super) fn value<'a>(&'a self, cx: &'a App) -> &'a str {
        self.editor
            .as_ref()
            .map_or(self.text.as_str(), |f| f.read(cx).query())
    }
    fn kind_index(&self) -> usize {
        KINDS.iter().position(|k| *k == self.kind).unwrap_or(1)
    }
}
impl Document {
    // Offline recognition errors stay retryable until the user explicitly
    // chooses to type. A late retry can never overwrite a manual paragraph.
    pub(super) fn manual_text(&mut self, region: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy()
            || self.destination.is_some()
            || !self.failed.get(region).is_some_and(Option::is_some)
        {
            return;
        }
        self.failed[region] = None;
        let at = self
            .rows
            .iter()
            .position(|r| r.region > region)
            .unwrap_or(self.rows.len());
        self.insert_block(
            at,
            region,
            Block {
                kind: Kind::Paragraph,
                level: 2,
                inline: false,
                text: String::new(),
                rect: None,
            },
        );
        self.list.splice(at..at, 1);
        self.edit(self.rows[at].id, w, cx);
        if self.failed.iter().all(Option::is_none) {
            self.status.clear();
        }
        cx.notify();
    }

    pub(super) fn insert_block(&mut self, at: usize, region: usize, mut block: Block) {
        self.next_id += 1;
        let [x, y, r, b] = self.regions[region].rect;
        block.rect = block.rect.filter(|[l, t, right, bottom]| {
            *l >= x && *t >= y && *right <= r && *bottom <= b && right > l && bottom > t
        });
        self.rows.insert(
            at,
            Row {
                id: self.next_id,
                region,
                kind: block.kind,
                level: block.level,
                inline: block.inline,
                rect: block.rect,
                text: block.text,
                figure_caption: block.kind == Kind::Figure,
                locations: None,
                editor: None,
                picture: None,
                picture_bounds: None,
                picture_scroll: None,
                expanded: false,
            },
        );
    }
    fn discard_picture(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(picture) = self.rows[index].picture.take() {
            cx.drop_image(picture, None);
        }
        self.rows[index].picture_bounds = None;
        self.rows[index].picture_scroll = None;
        self.picture_cache
            .retain(|(id, _)| *id != self.rows[index].id);
    }
    pub(super) fn change_figure(&mut self, id: usize, r: Rect, cx: &mut Context<Self>) {
        let Some(index) = self.rows.iter().position(|row| row.id == id) else {
            return;
        };
        self.discard_picture(index, cx);
        let row = &mut self.rows[index];
        row.kind = Kind::Figure;
        row.locations = None;
        row.rect = Some(r);
        row.expanded = false;
        self.list.remeasure_items(index..index + 1);
        cx.notify();
    }
    fn change_kind(&mut self, id: usize, kind: usize, cx: &mut Context<Self>) {
        let Some(index) = self.rows.iter().position(|row| row.id == id) else {
            return;
        };
        if kind >= KINDS.len() || self.rows[index].kind_index() == kind {
            return;
        }
        self.discard_picture(index, cx);
        self.stop_draw();
        let row = &mut self.rows[index];
        if let Some(editor) = row.editor.take() {
            row.text = editor.read(cx).query().to_owned();
        }
        row.kind = KINDS[kind];
        row.figure_caption = false;
        row.expanded = false;
        self.list.remeasure_items(index..index + 1);
        self.select(id, cx);
    }
    fn move_row(&mut self, id: usize, step: isize, cx: &mut Context<Self>) {
        let Some(i) = self.rows.iter().position(|r| r.id == id) else {
            return;
        };
        let other = i.wrapping_add_signed(step);
        if other >= self.rows.len() {
            return;
        }
        self.rows.swap(i, other);
        self.list.remeasure_items(i.min(other)..i.max(other) + 1);
        self.select(id, cx);
    }
    pub(super) fn ensure_editor(
        &mut self,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<input::TextInput> {
        let row = &mut self.rows[index];
        if let Some(editor) = &row.editor {
            return editor.clone();
        }
        let label = if row.kind == Kind::Formula {
            "公式源码"
        } else {
            LABELS[row.kind_index()]
        };
        let lines = row
            .text
            .lines()
            .count()
            .clamp(if row.kind == Kind::Formula { 3 } else { 1 }, 10);
        let editor = input::field(
            cx,
            w,
            label,
            "",
            row.id as isize,
            std::mem::take(&mut row.text),
        );
        editor.update(cx, |f, _| f.multiline(lines));
        let id = row.id;
        cx.observe(&editor, move |this, field, cx| {
            let Some(i) = this.rows.iter().position(|r| r.id == id) else {
                return;
            };
            let row = &mut this.rows[i];
            if row.kind == Kind::Formula
                && !field.read(cx).composing()
                && field.read(cx).query().len() <= 12_000
                && let (_, Some(inline)) = vision::formula_source(field.read(cx).query())
            {
                row.inline = inline;
            }
            let n = field
                .read(cx)
                .query()
                .split('\n')
                .take(10)
                .count()
                .clamp(if row.kind == Kind::Formula { 3 } else { 1 }, 10);
            field.update(cx, |f, _| f.set_rows(n));
            this.list.remeasure_items(i..i + 1);
            cx.notify();
        })
        .detach();
        row.editor = Some(editor.clone());
        editor
    }
    fn edit(&mut self, id: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.rows.iter().position(|r| r.id == id) else {
            return;
        };
        let field = self.ensure_editor(i, w, cx);
        self.select(id, cx);
        self.list.remeasure_items(i..i + 1);
        w.focus(&field.read(cx).focus_handle(cx), cx);
    }

    fn figure(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let row = &self.rows[index];
        let origin = self.regions[row.region].source;
        let id = row.id;
        let Some(rect) = row.rect else {
            return horizontal().child(note("插图区域待确认")).child(
                button(("manual", id), "手动框选", true).on_click(cx.listener(
                    move |this, _, w, cx| this.draw_figure(id, Some(Draw::Replace(id)), w, cx),
                )),
            );
        };
        let expanded = row.expanded;
        let (width, height) = dimensions(rect);
        let window_width = f32::from(w.viewport_size().width);
        let available = if narrow_layout(w) {
            window_width - 56.
        } else {
            window_width * (1. - self.split) - 62.
        };
        // Original-size viewing uses a scrolling window on the exact source
        // pixels. Quantize the leading edge so small scrolls reuse the tile.
        let scroll = row.picture_scroll.clone().unwrap_or_default();
        let tile = if expanded {
            let offset = scroll.offset();
            let left = rect[0] + (((f32::from(-offset.x) / 128.) as u32) * 128).min(width - 1);
            let top = rect[1] + (((f32::from(-offset.y) / 128.) as u32) * 128).min(height - 1);
            [
                left,
                top,
                (left + available.clamp(1., 3072.).ceil() as u32 + 160).min(rect[2]),
                (top + 512).min(rect[3]),
            ]
        } else {
            rect
        };
        if row.picture.is_none() || row.picture_bounds != Some(tile) {
            let edge = if expanded { 3328 } else { 640 };
            let thumb = self.sources[origin].thumbnail(tile, edge);
            let size = thumb.size(0);
            if let Some(previous) = self.rows[index].picture.take() {
                cx.drop_image(previous, Some(w));
                self.picture_cache.retain(|(cached, _)| *cached != id);
            }
            self.rows[index].picture = Some(thumb);
            self.rows[index].picture_bounds = Some(tile);
            self.rows[index].picture_scroll = Some(scroll.clone());
            self.picture_cache
                .push_back((id, usize::from(size.width) * usize::from(size.height)));
            while self.picture_cache.len() > 8
                || self.picture_cache.iter().map(|v| v.1).sum::<usize>() > 4_194_304
            {
                let Some((old, _)) = self.picture_cache.pop_front() else {
                    break;
                };
                if let Some(picture) = self
                    .rows
                    .iter_mut()
                    .find(|r| r.id == old)
                    .and_then(|r| r.picture.take())
                {
                    cx.drop_image(picture, Some(w));
                }
            }
        }
        let scale = if expanded {
            1.
        } else {
            (available / width as f32)
                .min(320. / height as f32)
                .clamp(0.001, 1.)
        };
        let (dw, dh) = (width as f32 * scale, height as f32 * scale);
        let (tw, th) = dimensions(tile);
        let preview = div().relative().flex_none().w(px(dw)).h(px(dh)).child(
            gpui::img(self.rows[index].picture.as_ref().unwrap().clone())
                .absolute()
                .left(px((tile[0] - rect[0]) as f32))
                .top(px((tile[1] - rect[1]) as f32))
                .w(px(tw as f32 * scale))
                .h(px(th as f32 * scale)),
        );
        let mut actions = horizontal()
            .flex_wrap()
            .child(
                button(
                    ("zoom", id),
                    if expanded {
                        "适应列宽"
                    } else {
                        "查看原尺寸"
                    },
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let Some(i) = this.rows.iter().position(|r| r.id == id) else {
                        return;
                    };
                    this.discard_picture(i, cx);
                    this.rows[i].expanded = !expanded;
                    this.list.remeasure_items(i..i + 1);
                    this.select(id, cx);
                })),
            )
            .child(
                button(("adjust", id), "调整范围", true)
                    .on_click(cx.listener(move |this, _, w, cx| this.draw_figure(id, None, w, cx))),
            );
        for (key, label, action) in [
            (
                "copy-picture",
                "复制图片",
                export::Action::CopyFigure(origin, rect),
            ),
            (
                "save-picture",
                "保存 PNG",
                export::Action::SaveFigure(origin, rect),
            ),
        ] {
            actions = actions.child(
                button((key, id), label, !self.busy())
                    .on_click(cx.listener(move |this, _, w, cx| this.export(action, w, cx))),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .id(("doc-figure", id))
                    .w_full()
                    .max_w(px(3072.))
                    .h(px(dh.min(360.)))
                    .overflow_scroll()
                    .track_scroll(&scroll)
                    .when(expanded, |d| {
                        d.on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
                    })
                    .child(preview),
            )
            .child(note(format!("{width} × {height} px")))
            .child(actions)
    }

    fn controls(&self, index: usize, cx: &mut Context<Self>) -> Div {
        let row = &self.rows[index];
        let id = row.id;
        let selected = self.selected == Some(id);
        let mut controls = horizontal()
            .flex_wrap()
            .min_w_0()
            .when(!selected, |d| {
                d.opacity(0.).group_hover("doc-block", |d| d.opacity(1.))
            })
            .child(self.picker.button(
                format!("block-kind-{id}"),
                tr("块类型").to_owned(),
                tr(LABELS[row.kind_index()]).to_owned(),
                platform_win::locale::pick(96., 112., 96.),
                true,
                Some(row.kind_index().to_string()),
                || {
                    LABELS
                        .iter()
                        .enumerate()
                        .map(|(index, label)| (Some(index.to_string()), tr(*label).to_owned()))
                        .collect()
                },
                move |this, key, _w, cx| {
                    let Some(kind) = key
                        .and_then(|key| key.parse::<usize>().ok())
                        .filter(|kind| *kind < KINDS.len())
                    else {
                        return;
                    };
                    this.change_kind(id, kind, cx);
                },
                cx,
            ));
        for (key, label, step) in [("block-up", "上移", -1isize), ("block-down", "下移", 1)] {
            let enabled = index.wrapping_add_signed(step) < self.rows.len();
            controls = controls.child(button((key, id), label, enabled).when(enabled, |d| {
                d.on_click(cx.listener(move |this, _, _, cx| this.move_row(id, step, cx)))
            }));
        }
        if row.kind != Kind::Figure {
            controls = controls.child(button(("replace", id), "替换为原图插图", true).on_click(
                cx.listener(move |this, _, w, cx| {
                    this.draw_figure(id, Some(Draw::Replace(id)), w, cx)
                }),
            ));
        }
        controls = controls.child(button(("insert", id), "插入插图", true).on_click(
            cx.listener(move |this, _, w, cx| this.draw_figure(id, Some(Draw::Insert(id)), w, cx)),
        ));
        horizontal()
            .flex_wrap()
            .mb_1()
            .child(
                div()
                    .rounded_full()
                    .bg(rgb(PAPER))
                    .px_2()
                    .py_1()
                    .text_size(px(10.))
                    .child(tr(LABELS[row.kind_index()])),
            )
            .child(note(format!("#{}", index + 1)).text_size(px(10.)))
            .when(self.regions.len() > 1, |d| {
                d.child(note(self.region_label(row.region)).text_size(px(10.)))
            })
            .child(div().flex_1())
            .child(controls)
    }

    pub(super) fn render_row(
        &mut self,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(row) = self.rows.get(index) else {
            return div();
        };
        let id = row.id;
        let selected = self.selected == Some(id);
        let body = match row.kind {
            Kind::Figure => self.figure(index, w, cx),
            Kind::Formula => {
                let editor = self.ensure_editor(index, w, cx);
                self.formula(id, editor, w, cx)
            }
            _ if selected && row.editor.is_some() => {
                div().child(row.editor.as_ref().unwrap().clone())
            }
            _ => div()
                .cursor_text()
                .min_h(px(26.))
                .w_full()
                .px_1()
                .py(px(2.))
                .line_height(px(21.))
                .child(row.value(cx).to_owned())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, w, cx| this.edit(id, w, cx)),
                ),
        };
        div().px(px(12.)).pt(px(8.)).pb(px(2.)).child(
            div()
                .id(("doc-block", id))
                .group("doc-block")
                .role(Role::ListItem)
                .p(px(10.))
                .rounded_sm()
                .bg(rgb(0xffffff))
                .border_1()
                .border_color(rgb(if selected { PRIMARY } else { 0xffffff }))
                .when(!selected, |d| d.hover(|d| d.border_color(rgb(LINE))))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        if this.selected != Some(id) {
                            this.select(id, cx);
                        }
                    }),
                )
                .child(self.controls(index, cx))
                .child(body),
        )
    }
}
