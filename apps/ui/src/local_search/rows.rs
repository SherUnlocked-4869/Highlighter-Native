//! Build the virtual list from the last completed result. Row actions
//! require a matching query revision, including clicks after a drag.
use super::{
    Context, Icons, Palette, Rc, Search, SearchHint, SearchItem, format_size, format_time,
    general, icon, search, search_settings, tr,
};
use gpui::{
    AnyElement, Div, HighlightStyle, ImageFormat, MouseButton, Role, Stateful, StyledText, Window,
    div, prelude::*, px,
};
use std::{ops::Range, sync::Arc};

const ROW_HEIGHT: f32 = 54.;
const ICON_JOBS: usize = 3;

fn lower_with_map(text: &str) -> (String, Vec<usize>) {
    let mut lower = String::with_capacity(text.len());
    let mut map = Vec::with_capacity(text.len() + 1);
    for (offset, ch) in text.char_indices() {
        for lowered in ch.to_lowercase() {
            lower.push(lowered);
            for _ in 0..lowered.len_utf8() {
                map.push(offset);
            }
        }
    }
    map.push(text.len());
    (lower, map)
}
fn merge_ranges(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_by_key(|range| range.start);
    let mut merged: Vec<Range<usize>> = Vec::new();
    for range in ranges {
        if range.start >= range.end {
            continue;
        }
        if let Some(last) = merged.last_mut()
            && range.start <= last.end
        {
            last.end = last.end.max(range.end);
            continue;
        }
        merged.push(range);
    }
    merged
}
/// Use Everything's marker pairs when present, otherwise search the keyword
/// terms locally, matching the original renderer's fallback.
fn highlight_ranges(text: &str, highlighted: &str, keyword: &str) -> Vec<Range<usize>> {
    for marker in ['\x1f', '*'] {
        if !highlighted.contains(marker) {
            continue;
        }
        let parts: Vec<&str> = highlighted.split(marker).collect();
        if parts.len() >= 2 && (parts.len() - 1) % 2 == 0 {
            let mut ranges = Vec::new();
            let mut offset = 0usize;
            for (index, part) in parts.iter().enumerate() {
                if !part.is_empty() {
                    if index % 2 == 1 {
                        ranges.push(offset..offset + part.len());
                    }
                    offset += part.len();
                }
            }
            if !ranges.is_empty() {
                return ranges;
            }
        }
    }
    let mut terms: Vec<String> = keyword
        .split([' ', '|', '\t', '\r', '\n'])
        .map(|term| term.trim_matches(|c| c == '"' || c == '\'').trim().to_lowercase())
        .filter(|term| {
            !term.is_empty() && !term.contains(':') && !term.contains('*') && !term.chars().all(|c| c == '\\' || c == '/')
        })
        .collect();
    terms.sort_by_key(|term| std::cmp::Reverse(term.len()));
    terms.dedup();
    if terms.is_empty() || text.is_empty() {
        return Vec::new();
    }
    let (lower, map) = lower_with_map(text);
    let mut ranges = Vec::new();
    for term in terms {
        for (start, _) in lower.match_indices(&term) {
            let end = start + term.len();
            if let (Some(&a), Some(&b)) = (map.get(start), map.get(end)) {
                ranges.push(a..b);
            }
        }
    }
    merge_ranges(ranges)
}
fn highlighted_text(text: String, highlighted: &str, keyword: &str, tone: gpui::Rgba) -> StyledText {
    let ranges = highlight_ranges(&text, highlighted, keyword);
    let styled = StyledText::new(text);
    if ranges.is_empty() {
        return styled;
    }
    let style = HighlightStyle {
        color: Some(tone.into()),
        font_weight: Some(gpui::FontWeight::BOLD),
        ..Default::default()
    };
    styled.with_highlights(ranges.into_iter().map(|range| (range, style)))
}

fn icon_key(item: &SearchItem) -> String {
    if item.is_folder {
        return "dir".to_owned();
    }
    let extension = item.extension.to_lowercase();
    match extension.as_str() {
        "exe" | "lnk" | "ico" | "url" | "cur" | "cpl" | "scr" | "msi" => {
            format!("path:{}", item.full_path.to_lowercase())
        }
        "" => "file".to_owned(),
        _ => format!("ext:{extension}"),
    }
}

// The virtual list can measure rows while GPUI still owns the Search borrow.
// Use an immutable snapshot, never re-read the entity from a render callback.
struct Rows {
    compact: bool,
    staged: Arc<Vec<super::shelf::Entry>>,
    results: Rc<Vec<SearchItem>>,
    icons: Rc<Icons>,
    palette: Palette,
    keyword: String,
    active: Option<usize>,
}

// A click delivered across a filter change must never open or copy a
// different file that happens to occupy the same row in the new list.
#[derive(Clone)]
struct RowTarget {
    owner: gpui::WeakEntity<Search>,
    seq: Option<u64>,
    shelf_revision: u64,
}

impl RowTarget {
    fn update(&self, cx: &mut gpui::App, action: impl FnOnce(&mut Search, &mut Context<Search>)) {
        let Some(seq) = self.seq else { return };
        let _ = self.owner.update(cx, |this, cx| {
            if this.names.is_none()
                && this.preview.is_none()
                && !this.shelf.open()
                && this.reclaim_task.is_none()
                && !this.searching
                && this.queries.revision() == seq
            {
                action(this, cx);
            }
        });
    }

    fn button(
        &self,
        event: &gpui::ClickEvent,
        cx: &mut gpui::App,
        action: impl FnOnce(&mut Search, &mut Context<Search>),
    ) {
        cx.stop_propagation();
        self.update(cx, |this, cx| {
            this.queries.cancel_click();
            if this.basket_click(self.shelf_revision, event.click_count()) {
                action(this, cx);
            }
        });
    }
}

fn row_action(
    id: (&'static str, usize), label: &'static str, mark: &'static str, rows: &Rows,
) -> Stateful<Div> {
    let p = rows.palette;
    let stage = id.0 == "local-search-stage";
    let hint: gpui::SharedString = if stage {
        format!("{} · Ctrl+Shift+A", tr(label)).into()
    } else {
        tr(label).into()
    };
    let button = div()
        .debug_selector(|| format!("{}-{}", id.0, id.1))
        .id(id)
        .role(Role::Button)
        .aria_label(hint.clone())
        .cursor_pointer()
        .h(px(28.))
        .px(px(7.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(general::edge(6.))
        .text_size(px(11.))
        .text_color(p.muted)
        .hover(|d| d.bg(p.soft).text_color(p.accent))
        .when(rows.compact || stage, |d| {
            d.tooltip(move |_, cx| cx.new(|_| SearchHint(hint.to_string())).into())
        })
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
    if rows.compact {
        button
            .w(px(28.))
            .font_family("Segoe Fluent Icons")
            .text_size(px(14.))
            .child(mark)
    } else {
        button
            .border_1()
            .border_color(p.line)
            .bg(p.surface)
            .child(tr(label))
    }
}

fn render_row(search: &Rows, weak: &RowTarget, index: usize) -> AnyElement {
    let Some(item) = search.results.get(index) else {
        return div().into_any_element();
    };
    let p = search.palette;
    let selected = search.active == Some(index);
    let keyword = search.keyword.as_str();
    let name = highlighted_text(
        item.name.clone(),
        &item.highlighted_name,
        keyword,
        p.danger,
    );
    let path = highlighted_text(
        item.path.clone(),
        &item.highlighted_path,
        keyword,
        p.danger,
    );
    let ext = if item.extension.is_empty() {
        "FILE".to_owned()
    } else {
        item.extension.chars().take(4).collect::<String>().to_uppercase()
    };
    let shell_icon = search
        .icons
        .get(&icon_key(item))
        .and_then(|entry| entry.clone());
    let icon = if let Some(image) = shell_icon {
        div()
            .flex_none()
            .size(px(30.))
            .flex()
            .items_center()
            .justify_center()
            .child(
                gpui::img(image)
                    .size(px(24.))
                    .object_fit(gpui::ObjectFit::Contain),
            )
    } else if item.is_folder {
        div()
            .flex_none()
            .size(px(30.))
            .flex()
            .items_center()
            .justify_center()
            .font_family("Segoe Fluent Icons")
            .text_size(px(20.))
            .text_color(p.accent)
            .child("\u{e8b7}")
    } else {
        div()
            .flex_none()
            .w(px(30.))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(p.radius.min(px(7.)))
                    .bg(p.soft)
                    .text_color(p.on_soft)
                    .font_family("Cascadia Mono")
                    .text_size(px(8.5))
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(ext),
            )
    };
    let size = if item.is_folder {
        String::new()
    } else {
        format_size(item.size)
    };
    let date = format_time(item.modified_at);
    let weak_click = weak.clone();
    let weak_down = weak.clone();
    let weak_move = weak.clone();
    let weak_up = weak.clone();
    let weak_reveal = weak.clone();
    let weak_copy = weak.clone();
    let weak_copy_file = weak.clone();
    let weak_stage = weak.clone();
    let weak_names = weak.clone();
    let row = div()
        .id(("local-search-row", index))
        .role(Role::ListItem)
        .aria_label(format!("{} · {}", item.name, item.path))
        .aria_selected(selected)
        .aria_position_in_set(index + 1)
        .aria_size_of_set(search.results.len())
        .w_full()
        .h(px(ROW_HEIGHT))
        .px(px(9.))
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(p.radius.min(px(8.)))
        .when(selected, |d| d.border_l_2().border_color(p.accent).bg(p.hover))
        .when(!selected, |d| d.pl(px(11.)))
        .hover(|d| d.bg(p.hover))
        .active(|d| d.bg(p.pressed))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, move |event, w, cx| {
            w.prevent_default();
            weak_down.update(cx, |this, cx| {
                this.begin_press(index, event.position, cx);
            });
        })
        .on_mouse_move(move |event, _, cx| {
            if event.dragging() {
                weak_move.update(cx, |this, cx| this.drag_move(event.position, cx));
            }
        })
        .on_mouse_up(MouseButton::Left, move |_, _, cx| {
            weak_up.update(cx, |this, _| this.end_press());
        })
        .on_click(move |event, _, cx| {
            let double = event.click_count() >= 2;
            weak_click.update(cx, |this, cx| {
                if this.consume_click_suppress() {
                    return;
                }
                if this.queries.click_opens(index, this.active, double) {
                    this.activate(index, false, cx);
                } else {
                    this.set_active(Some(index), cx);
                }
            });
        })
        .child(icon)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(1.))
                .child(
                    div()
                        .h(px(19.))
                        .overflow_hidden()
                        .text_size(px(13.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(name),
                )
                .child(
                    div()
                        .h(px(17.))
                        .overflow_hidden()
                        .text_size(px(11.))
                        .text_color(p.muted)
                        .child(path),
                ),
        )
        .child(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .items_end()
                .gap(px(1.))
                .min_w(px(112.))
                .text_size(px(11.))
                .text_color(p.muted)
                .when(!size.is_empty(), |d| d.child(size))
                .when(!date.is_empty(), |d| d.child(date)),
        )
        .child(
            div()
                .id(("local-search-actions", weak.shelf_revision))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(
                    row_action(
                        ("local-search-reveal", index),
                        "打开所在目录",
                        "\u{e838}",
                        search,
                    )
                    .on_click(move |event, _, cx| {
                        weak_reveal.button(event, cx, |this, cx| this.activate(index, true, cx));
                    }),
                )
                .when(!item.is_folder, |actions| {
                    let staged = search.staged.iter().any(|e| e.path == item.full_path);
                    let (label, mark) = if staged {
                        ("移除暂存", "\u{e738}")
                    } else {
                        ("暂存", "\u{e710}")
                    };
                    actions
                        .child(
                            row_action(
                                ("local-search-names", index),
                                "检查名称",
                                "\u{e8ac}",
                                search,
                            )
                            .on_click(move |event, w, cx| {
                                weak_names.button(event, cx, |this, cx| {
                                    this.check_current_name(index, w, cx)
                                });
                            }),
                        )
                        .child(
                            row_action(("local-search-stage", index), label, mark, search)
                                .aria_selected(staged)
                                .when(staged, |d| d.bg(p.soft).text_color(p.on_soft))
                                .on_click(move |event, _, cx| {
                                    weak_stage.button(event, cx, |this, cx| this.stage(index, cx));
                                }),
                        )
                        .child(
                            row_action(
                                ("local-search-copy-file", index),
                                "复制文件",
                                "\u{e8c8}",
                                search,
                            )
                            .on_click(move |event, w, cx| {
                                weak_copy_file.button(event, cx, |this, cx| {
                                    this.copy_result(index, true, w, cx)
                                });
                            }),
                        )
                })
                .child(
                    row_action(("local-search-copy", index), "复制路径", "\u{e71b}", search)
                        .on_click(move |event, w, cx| {
                            weak_copy.button(event, cx, |this, cx| {
                                this.copy_result(index, false, w, cx)
                            });
                        }),
                ),
        );
    row.into_any_element()
}

impl Search {
    fn extend_results(&mut self, cx: &mut Context<Self>) -> bool {
        if self.searching || self.visible >= self.results.len() {
            return false;
        }
        self.visible = (self.visible + search_settings::PAGE_SIZE).min(self.results.len());
        cx.notify();
        true
    }

    fn begin_press(&mut self, index: usize, position: gpui::Point<gpui::Pixels>, _cx: &mut Context<Self>) {
        self.suppress_click = false;
        self.press = self.results.get(index).filter(|item| !item.is_folder).map(|_| (index, position));
    }

    fn end_press(&mut self) {
        self.press = None;
    }

    fn drag_move(&mut self, position: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        let Some((index, start)) = self.press.take() else { return };
        let dx = (position.x - start.x).as_f32();
        let dy = (position.y - start.y).as_f32();
        if dx * dx + dy * dy < 16.0 {
            self.press = Some((index, start));
            return;
        }
        let Some(item) = self.results.get(index).cloned() else { return };
        if item.is_folder {
            return;
        }
        self.suppress_click = true;
        if let Err(message) = crate::file_drag::drag_file(&item.full_path) {
            self.error = Some(tr(message).to_owned());
        }
        cx.notify();
    }

    fn consume_click_suppress(&mut self) -> bool {
        std::mem::take(&mut self.suppress_click)
    }

    fn ensure_icons(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        if self.reclaim_task.is_some() || self.icon_tasks.len() >= ICON_JOBS { return; }
        let mut jobs: Vec<(String, String)> = Vec::new();
        for index in range {
            let Some(item) = self.results.get(index) else { break };
            let key = icon_key(item);
            if self.icons.contains_key(&key)
                || self.icon_tasks.contains_key(&key)
                || jobs.iter().any(|(queued, _)| *queued == key)
            {
                continue;
            }
            jobs.push((key, item.full_path.clone()));
            if self.icon_tasks.len() + jobs.len() >= ICON_JOBS { break; }
        }
        for (key, path) in jobs {
            let task_key = key.clone();
            let cleanup_key = task_key.clone();
            let task = cx.spawn(async move |this, cx| {
                let bytes = cx.background_spawn(async move { search::shell_icon(&path) }).await;
                let image = bytes.map(|bytes| {
                    Arc::new(gpui::Image::from_bytes(ImageFormat::Png, bytes))
                });
                let _ = this.update(cx, |this, cx| {
                    this.icon_tasks.remove(&cleanup_key);
                    let icons = Rc::make_mut(&mut this.icons);
                    if icons.len() >= 256 { icons.clear(); }
                    icons.insert(key, image);
                    cx.notify();
                });
            });
            self.icon_tasks.insert(task_key, task);
        }
    }

    pub(super) fn render_results(
        &mut self,
        work_width: gpui::Pixels,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> (Div, bool) {
        let p = self.palette;
        let weak = RowTarget {
            owner: cx.entity().downgrade(),
            seq: (!self.searching).then_some(self.queries.revision()),
            shelf_revision: self.shelf.revision(),
        };
        let n = self.results.len();
        let loaded = self.visible.min(n);
        let scroll = self.scroll.0.borrow().base_handle.clone();
        let top = (-f32::from(scroll.offset().y) / ROW_HEIGHT).floor() as usize;
        let span = (f32::from(w.viewport_size().height) / ROW_HEIGHT).ceil() as usize + 2;
        let first = self.scroll.0.borrow().deferred_scroll_to_item
            .map_or(top, |item| item.item_index.saturating_sub(span / 2));
        if !self.searching {
            self.ensure_icons(first..(first + span).min(loaded), cx);
        }
        let rows = Rows {
            compact: work_width < px(platform_win::locale::pick(910., 1070., 910.)),
            staged: self.shelf.entries.clone(),
            results: self.results.clone(), icons: self.icons.clone(), palette: p,
            keyword: self.result_keyword.clone().unwrap_or_default(), active: self.active,
        };
        // GPUI keeps a pending mouse-down in element state. Scope the list
        // and its child buttons to one result, including during a refresh.
        let list_id = match weak.seq {
            Some(seq) => ("local-search-results", seq),
            None => ("local-search-pending", self.queries.revision()),
        };
        let list = gpui::uniform_list(list_id, loaded, move |range, _, _| {
            range.map(|index| render_row(&rows, &weak, index)).collect()
        })
        .size_full()
        .track_scroll(&self.scroll)
        .on_scroll(cx.listener(move |this, _: &gpui::ScrollEvent, _, cx| {
            if scroll.max_offset().y + scroll.offset().y <= px(120.) {
                this.extend_results(cx);
            }
        }));
        let waiting = self.waiting.visible(self.searching, cx);
        let empty_text = if self.keyword.trim().is_empty() {
            Some(tr("输入关键字开始搜索").to_owned())
        } else if waiting {
            Some(tr("正在搜索...").to_owned())
        } else if self.searching && self.result_keyword.is_none() {
            None
        } else if let Some(error) = &self.error {
            Some(error.clone())
        } else if self.results.is_empty() {
            Some(tr("没有找到结果").to_owned())
        } else {
            None
        };
        let mut area = div().relative().flex_1().min_h_0().w_full().overflow_hidden();
        if loaded > 0 {
            area = area.child(list);
            if self.searching {
                area = area.child(div().absolute().top_0().left_0().size_full().occlude());
            }
        } else if let Some(text) = empty_text {
            area = area.child(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .items_center()
                    .justify_center()
                    .px(px(24.))
                    .text_size(px(13.))
                    .text_color(if self.error.is_some() { p.danger } else { p.muted })
                    .when(!waiting && self.error.is_none(), |d| d.child(
                        div().size(px(42.)).rounded(general::edge(12.)).bg(p.soft)
                            .flex().items_center().justify_center()
                            .child(icon("\u{e721}").text_size(px(21.)).text_color(p.on_soft))))
                    .child(text),
            );
        }
        (area, waiting)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_highlights_prefer_everything_markers_then_match_utf8_terms() {
        let text = "报告Demo";
        assert_eq!(highlight_ranges(text, "\x1f报告\x1fDemo", "demo"), [0..6]);
        assert_eq!(highlight_ranges(text, "报告*Demo*", "报告"), [6..10]);
        assert_eq!(highlight_ranges(text, "", "告D | demo ext:pdf"), [3..10]);
        assert!(highlight_ranges(text, "", "ext:demo *报告").is_empty());
    }

    #[test]
    fn ordinary_extensions_share_icons_but_shortcuts_use_the_full_path() {
        let mut item = SearchItem {
            name: "demo.TXT".into(),
            path: "sample".into(),
            full_path: "sample/demo.TXT".into(),
            extension: "TXT".into(),
            size: 0,
            modified_at: 0,
            is_folder: false,
            highlighted_name: String::new(),
            highlighted_path: String::new(),
        };
        assert_eq!(icon_key(&item), "ext:txt");
        item.extension = "LNK".into();
        item.full_path = "sample/Demo.lnk".into();
        assert_eq!(icon_key(&item), "path:sample/demo.lnk");
        item.is_folder = true;
        assert_eq!(icon_key(&item), "dir");
    }
}
