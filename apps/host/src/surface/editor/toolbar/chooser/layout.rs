//! Build the visible cells once per page, filter or scroll change. Mouse
//! hits, keyboard navigation, IME positioning and paint reuse their bounds.
use super::*;
type List = Vec<(Key, &'static str)>;

impl Source {
    pub(super) fn scale(self, v: i32) -> i32 {
        px(v, self.dpi)
    }

    fn row(self) -> i32 {
        self.scale(if self.compact { 30 } else { 32 })
    }

    fn fixed(self, groups: bool) -> i32 {
        // Include one row of section labels and the separated pin footer
        // only for the grouped, customizable capture menu.
        let header = 2 * self.scale(8) + self.scale(32) + self.scale(4);
        if groups {
            header + self.scale(30) + self.scale(32) + self.scale(12)
        } else {
            header
        }
    }

    fn room(self, bar: Area) -> i32 {
        bar.y.max(self.screen.h - bar.y - bar.h) - 2 * self.scale(7)
    }

    // Keep the Win32 menu as a fallback on unusually small work areas.
    pub(super) fn fits(self, page: Page) -> bool {
        self.screen.w >= self.scale(250)
            && self.room(self.anchor) >= self.fixed(self.simple && page == Page::More) + self.row()
    }

    fn anchor_for(self, height: i32) -> Area {
        if self.room(self.strip) >= height {
            self.strip
        } else {
            self.anchor
        }
    }

    fn place(self, w: i32, h: i32) -> Area {
        let margin = self.scale(7);
        let r = self.anchor_for(h);
        let mut x =
            (self.anchor.x + (self.anchor.w - w) / 2).clamp(margin, self.screen.w - margin - w);
        let below = r.y + r.h + margin;
        let above = r.y - margin - h;
        let y =
            if below + h <= self.screen.h - margin && (above < margin || r.y < self.screen.h / 2) {
                below
            } else {
                above
            };
        // When a flyout must open towards the image, slide it past the
        // size and history chips if it can still touch its trigger.
        if let Some(info) = self.info
            && y < info.y + info.h
            && y + h > info.y
            && x < info.x + info.w
            && x + w > info.x
        {
            let at = self.anchor.x + self.anchor.w / 2;
            if let Some(clear) = [info.x + info.w + margin, info.x - margin - w]
                .into_iter()
                .filter(|&left| {
                    left >= margin
                        && left + w <= self.screen.w - margin
                        && (left..left + w).contains(&at)
                })
                .min_by_key(|left| (left - x).abs())
            {
                x = clear;
            }
        }
        Area { x, y, w, h }
    }
}

impl Panel {
    fn contents(&self, wide: bool) -> [List; 3] {
        let mut lanes: [List; 3] = Default::default();
        let mut add = |entries: &[(Action, &'static str)]| {
            for &(action, label) in entries {
                lanes[0].push((Key::Run(action), short(action, label)));
            }
        };
        match self.page {
            Page::More => {
                let query = self.query.trim().to_lowercase();
                let mut found = 0;
                for &(action, label) in &self.commands {
                    let lane = group(action);
                    if self.source.simple && !wide && query.is_empty() && lane != self.tab {
                        continue;
                    }
                    if matches_query(action, label, &query) {
                        let name = if !self.source.simple && action == Action::ConvertMenu {
                            tr(label)
                        } else {
                            short(action, label)
                        };
                        let column = match (wide, query.is_empty()) {
                            (false, _) => 0,
                            (true, true) => lane,
                            (true, false) => found % 3,
                        };
                        lanes[column].push((Key::Run(action), name));
                        found += 1;
                    }
                }
            }
            Page::Pins(slot) => {
                lanes[0].push((Key::Assign(None), pick("不固定", "None", "不固定")));
                for (extra, title) in Extra::CHOICES {
                    if self.source.slots.get(1 - slot) == Some(extra)
                        || (!self.source.picker && extra == Extra::Picker)
                    {
                        continue;
                    }
                    lanes[0].push((Key::Assign(Some(extra)), short(pins::action(extra), title)));
                }
                if wide {
                    let n = lanes[0].len().div_ceil(3);
                    lanes[2] = lanes[0].split_off(2 * n);
                    lanes[1] = lanes[0].split_off(n);
                }
            }
            Page::PinOutput => add(PIN_OUTPUT),
            Page::Document => add(document_actions(self.source.simple)),
            Page::Layers => add(LAYERS),
            Page::Options(kind) => add(&direct::options(kind, self.source.tool)),
            Page::Help => lanes[0].extend(help().map(|s| (Key::Label, s))),
        }
        lanes
    }

    fn push(&mut self, key: Key, rect: Area, label: impl Into<String>) {
        self.cells.push(Cell {
            key,
            rect,
            text: label.into(),
        });
    }

    pub(super) fn reflow(&mut self) {
        self.cells.clear();
        let s = self.source;
        let p = |v| s.scale(v);
        let more = self.page == Page::More;
        // The full bar already exposes the common commands. A single list
        // keeps the remaining items in strip order, without empty groups.
        let groups = more && s.simple;
        let margin = p(8);
        let gap = p(4);
        // Round each margin exactly as place() does at fractional DPI.
        let available = s.screen.w - 2 * p(7);
        let column = p(pick(212, 266, 216));
        let wide =
            (groups || matches!(self.page, Page::Pins(_))) && available >= 3 * column + 2 * margin;
        let lanes = self.contents(wide);
        let max = lanes.iter().map(Vec::len).max().unwrap_or(0).max(1);
        let cols = if wide { 3 } else { 1 };
        let w = if wide {
            3 * column + 2 * margin
        } else {
            p(match self.page {
                Page::Options(_) | Page::Layers | Page::PinOutput => pick(198, 236, 198),
                Page::Document => pick(270, 326, 270),
                Page::Help => pick(328, 386, 328),
                _ => 342,
            })
            .min(available)
        };
        let head = p(32);
        let tabs = groups && self.query.trim().is_empty();
        let headings = if groups { p(30) } else { 0 };
        let fixed = s.fixed(groups);
        // Prefer to clear both strips. If that leaves too little room,
        // anchor on the trigger itself and scroll the command rows.
        // The search field, tabs and pins stay put when the results
        // shrink, even when the flyout is positioned above its trigger.
        let reserved = if groups {
            let mut lengths = [0; 3];
            for &(a, _) in &self.commands {
                lengths[group(a)] += 1;
            }
            lengths.into_iter().max().unwrap_or(1).max(1)
        } else if more {
            self.commands.len().max(1)
        } else {
            max
        };
        let room = s.room(s.anchor_for(fixed + p(28)));
        // Avoid adding a second page for just the last row on short screens.
        // Derive the density from the unfiltered menu so typing cannot move it.
        let row = ((room - fixed) / reserved as i32).clamp(p(28), s.row());
        self.rows = (((room - fixed) / row).max(1) as usize).min(reserved);
        self.limit = max.saturating_sub(self.rows);
        self.offset = self.offset.min(self.limit);
        let h = fixed + row * self.rows as i32;
        self.area = s.place(w, h);
        let left = self.area.x + margin;
        let top = self.area.y + margin;
        let inner = w - 2 * margin;
        let mut right = left + inner;
        let back = self.parent.is_some();
        let close = Area {
            x: right - head,
            y: top,
            w: head,
            h: head,
        };
        self.push(
            if back { Key::Back } else { Key::Close },
            close,
            if back { "←" } else { "×" },
        );
        right = close.x - gap;
        if self.limit != 0 {
            for (key, arrow) in [(Key::Next, "↓"), (Key::Previous, "↑")] {
                right -= head;
                self.push(
                    key,
                    Area {
                        x: right,
                        y: top,
                        w: head,
                        h: head,
                    },
                    arrow,
                );
                right -= gap;
            }
        } else if (groups && !wide) || self.rows < reserved {
            // Narrow cross-group results may paginate even when a single
            // tab fits. Keep the edit field stationary, without dead arrows.
            let width = 2 * head + gap;
            let count: usize = lanes.iter().map(Vec::len).sum();
            right -= width;
            self.push(
                Key::Label,
                Area {
                    x: right,
                    y: top,
                    w: width,
                    h: head,
                },
                format!("{count}{}", pick(" 项", "", " 項")),
            );
            right -= gap;
        }
        let title = Area {
            x: left,
            y: top,
            w: right - left,
            h: head,
        };
        if more {
            self.push(
                Key::Search,
                title,
                if self.query.is_empty() {
                    pick("搜索工具", "Search tools", "搜尋工具").to_owned()
                } else {
                    self.query.clone()
                },
            );
        } else {
            let title_text = match self.page {
                Page::Pins(0) => pick("固定工具 1", "Pin tool 1", "固定工具 1"),
                Page::Pins(_) => pick("固定工具 2", "Pin tool 2", "固定工具 2"),
                Page::PinOutput => pick("贴图选项", "Pin options", "貼圖選項"),
                Page::Document => pick("文档", "Document", "文件"),
                Page::Layers => tr("层级"),
                Page::Help => pick("截图快捷键", "Capture shortcuts", "截圖快速鍵"),
                Page::Options(Choices::Drawing) => tr("标注"),
                Page::Options(Choices::Shape) if self.source.tool == Tool::Box => tr("填充与圆角"),
                Page::Options(Choices::Shape) => tr("填充"),
                Page::Options(Choices::Line) => tr("线型"),
                Page::Options(Choices::Ends) => tr("箭头端点"),
                Page::Options(Choices::Opacity) => tr("浓度"),
                _ => tr("工具属性"),
            };
            self.push(Key::Heading, title, title_text);
        }
        let table = top + head + gap;
        if tabs {
            let labels = if wide {
                pick(
                    ["标注与遮挡", "截图与识别", "分享与输出"],
                    ["Draw & redact", "Capture & recognize", "Share & export"],
                    ["標註與遮擋", "截圖與辨識", "分享與輸出"],
                )
            } else {
                pick(
                    ["标注", "识别", "输出"],
                    ["Draw", "Capture", "Output"],
                    ["標註", "辨識", "輸出"],
                )
            };
            for (col, label) in labels.into_iter().enumerate() {
                let x = left + inner * col as i32 / 3;
                let r = Area {
                    x: if wide { x } else { x + gap / 2 },
                    y: if wide { table } else { table + p(2) },
                    w: inner / 3 - gap,
                    h: headings - if wide { p(2) } else { p(6) },
                };
                self.push(if wide { Key::Heading } else { Key::Tab(col) }, r, label);
            }
        }
        if groups && !tabs {
            self.push(
                Key::Heading,
                Area {
                    x: left,
                    y: table,
                    w: inner,
                    h: headings,
                },
                pick("搜索结果", "Search results", "搜尋結果"),
            );
        }
        let y = table + headings;
        if lanes.iter().all(Vec::is_empty) {
            self.push(
                Key::Label,
                Area {
                    x: left,
                    y,
                    w: inner,
                    h: row * self.rows as i32,
                },
                pick(
                    "没有匹配的工具，按 Esc 清空搜索",
                    "No matches · Esc clears search",
                    "沒有符合的工具，按 Esc 清空搜尋",
                ),
            );
        }
        for (col, lane) in lanes.into_iter().enumerate() {
            let x = left + inner * col as i32 / cols;
            for (i, (key, label)) in lane
                .into_iter()
                .skip(self.offset)
                .take(self.rows)
                .enumerate()
            {
                let rect = Area {
                    x,
                    y: y + row * i as i32,
                    w: inner / cols - if wide { gap } else { 0 },
                    h: row - p(1),
                };
                self.push(key, rect, label);
            }
        }
        if groups {
            let y = self.area.y + h - margin - head;
            let small = inner < p(360);
            let button = if small { p(31) } else { p(82) };
            let slot_width = (inner - button * 2 - 3 * gap) / 2;
            for i in 0..2 {
                let title = self.source.slots.get(i).map(|v| tr(v.label()));
                let hint = title.unwrap_or_else(|| pick("固定", "Pin", "固定"));
                let label = if small {
                    format!("{} · {hint}", i + 1)
                } else {
                    format!(
                        "{} {}  ·  {}",
                        pick("固定", "Pin", "固定"),
                        i + 1,
                        title.unwrap_or_else(|| pick("未设置", "None", "未設定"))
                    )
                };
                self.push(
                    Key::Slot(i),
                    Area {
                        x: left + (slot_width + gap) * i as i32,
                        y,
                        w: slot_width,
                        h: head,
                    },
                    label,
                );
            }
            let x = left + inner - button;
            self.push(
                Key::Reset,
                Area {
                    x: x - button - gap,
                    y,
                    w: button,
                    h: head,
                },
                if small {
                    "↺"
                } else {
                    pick("清空固定", "Reset pins", "清空固定")
                },
            );
            self.push(
                Key::Help,
                Area {
                    x,
                    y,
                    w: button,
                    h: head,
                },
                if small {
                    "F1"
                } else {
                    pick("快捷键 F1", "Keys F1", "快速鍵 F1")
                },
            );
        }
        self.hover = None;
        if self.focus.is_some_and(|k| self.cell(k).is_none()) {
            self.focus = None;
        }
    }
}
