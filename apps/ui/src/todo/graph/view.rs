use super::*;
use gpui::MouseDownEvent;
use map::{HEIGHT, WIDTH};
use paint::Link;

impl Page {
    pub(in crate::todo) fn graph_view(
        &self,
        g: &Graph,
        l: Layout,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let c = colors();
        let id = g.id();
        let node = &g.map.nodes[g.current];
        let title = self
            .rows
            .task(&self.board, id)
            .map(|t| t.title.clone())
            .unwrap_or_default();
        let info = platform_win::tr_format!(
            "{} 个前置 · {} 个后续",
            "{} before · {} after",
            "{} 個前置 · {} 個後續",
            node.parents.len(),
            node.children.len()
        );
        let scale = g.scale;
        let counts = platform_win::tr_format!(
            "{} 项任务 · {} 条关系",
            "{} tasks · {} links",
            "{} 項任務 · {} 條關係",
            g.map.total,
            g.map.links
        );
        let graph_height = (f32::from(w.viewport_size().height) - 236.).max(146.);
        let body = row()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .relative()
            .justify_center()
            .bg(rgb(c.canvas))
            .rounded(edge(10.))
            .border_1()
            .border_color(rgb(c.divider))
            .id("graph-plane")
            .debug_selector(|| "graph-plane".into())
            .cursor(if g.drag.is_some() {
                gpui::CursorStyle::ClosedHand
            } else {
                gpui::CursorStyle::OpenHand
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, w, cx| {
                    if let Some(g) = &mut this.graph {
                        g.drag = Some([e.position.x.into(), e.position.y.into()]);
                        w.focus(&this.focus, cx);
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(Self::graph_move))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if let Some(g) = &mut this.graph {
                        g.drag = None;
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if let Some(g) = &mut this.graph {
                        g.drag = None;
                        cx.notify();
                    }
                }),
            )
            .on_scroll(cx.listener(Self::graph_scroll));
        // Center nodes in the exact same box as the canvas. Neither the
        // workspace rail nor window frame offsets affect wire endpoints.
        let mut nodes = div().relative().flex_none().size(px(0.));
        let r = [
            (l.width + 20.) / (2. * scale),
            f32::from(w.viewport_size().height) / (2. * scale),
        ];
        let visible = g.map.visible(g.center, r);
        let included = visible.iter().copied().collect::<HashSet<_>>();
        let mut links = Vec::new();
        let location = |i: usize| {
            let [x, y] = g.map.nodes[i].point();
            [x - g.center[0], y - g.center[1]]
        };
        for i in visible {
            let n = &g.map.nodes[i];
            let Some(task) = self.rows.task(&self.board, n.id) else {
                continue;
            };
            let pos = location(i);
            for &from in n.parents.iter().filter(|p| included.contains(p)) {
                let source = &g.map.nodes[from];
                links.push(Link {
                    from: location(from),
                    to: pos,
                    skip: source.level + 1 < n.level,
                    selected: i == g.current || from == g.current,
                    done: self
                        .rows
                        .task(&self.board, source.id)
                        .is_some_and(|p| p.done.is_some()),
                });
            }
            let active = g.current == i;
            let (ink, mark, label) = if task.done.is_some() {
                (
                    c.success,
                    "\u{e930}",
                    if task.skipped {
                        "已跳过"
                    } else {
                        "已完成"
                    },
                )
            } else if self.rows.status(n.id).ready {
                (c.link, "\u{ea3b}", "可立即做")
            } else {
                (c.warning, "\u{e72e}", "等待中")
            };
            let node_id = n.id;
            let glyph_size = (14. * scale).max(10.);
            let type_size = (13.5 * scale).max(10.);
            let icon = row()
                .gap(px(5. * scale))
                .child(glyph(mark, glyph_size, rgb(ink)))
                .child(
                    text(tr(label))
                        .text_size(px((12. * scale).max(9.)))
                        .text_color(rgb(ink)),
                )
                .child(fill())
                .when(scale >= 0.75, |d| {
                    d.child(
                        muted(format!("{} → {}", n.parents.len(), n.children.len()))
                            .text_size(px(11. * scale)),
                    )
                });
            let button = tap(("graph-node", node_id as usize), task.title.clone())
                .absolute()
                .left(px((pos[0] - WIDTH / 2.) * scale))
                .top(px((pos[1] - HEIGHT / 2.) * scale))
                .w(px(WIDTH * scale))
                .h(px(HEIGHT * scale))
                .px(px(10. * scale))
                .bg(rgb(if active { c.selected } else { c.surface }))
                .border_color(rgb(if active { c.link } else { c.outline }))
                .when(active, |d| d.border_2().shadow_sm())
                .child(
                    column()
                        .flex_1()
                        .gap(px(4. * scale))
                        .child(
                            bold(task.title.clone())
                                .text_size(px(type_size))
                                .line_height(px(type_size + 2.)),
                        )
                        .child(icon.line_height(px((14. * scale).max(10.)))),
                )
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, w, cx| {
                    if let Some(g) = &mut this.graph
                        && g.map.nodes.get(i).is_some_and(|n| n.id == node_id)
                    {
                        g.focus(i);
                        w.focus(&this.focus, cx);
                        cx.notify();
                    }
                }));
            nodes = nodes.child(button);
        }
        let body = body.child(paint::wires(links, scale)).child(nodes);
        let header = row()
            .w_full()
            .gap(px(6.))
            .h(px(44.))
            .flex_none()
            .child(
                small("graph-back", "返回待办", "\u{e72b}")
                    .on_click(cx.listener(|this, _, w, cx| this.close_graph(false, w, cx))),
            )
            .child(bold(tr("依赖关系图")).text_size(px(17.)))
            .child(
                button(
                    "graph-switch",
                    if g.all {
                        "只看当前关系"
                    } else {
                        "全部关系"
                    },
                    "",
                )
                .bg(rgb(c.raised))
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(g) = &mut this.graph {
                        g.all ^= true;
                    }
                    this.sync_graph(true, cx);
                    cx.notify();
                })),
            )
            .child(fill())
            .when(self.undo.is_some(), |d| {
                d.child(
                    small("graph-undo", "撤销上次操作", "\u{e7a7}")
                        .on_click(cx.listener(|this, _, w, cx| this.undo(w, cx))),
                )
            })
            .child(
                small("graph-minus", "缩小", "\u{e738}").on_click(cx.listener(|this, _, _, cx| {
                    if let Some(g) = &mut this.graph {
                        g.zoom(false);
                        cx.notify();
                    }
                })),
            )
            .child(
                muted(format!("{:.0}%", scale * 100.))
                    .w(px(38.))
                    .text_center(),
            )
            .child(
                small("graph-plus", "放大", "\u{e710}").on_click(cx.listener(|this, _, _, cx| {
                    if let Some(g) = &mut this.graph {
                        g.zoom(true);
                        cx.notify();
                    }
                })),
            )
            .child(
                small("graph-fit", "适应窗口", "\u{e9a6}").on_click(cx.listener(
                    move |this, _, _, cx| {
                        if let Some(g) = &mut this.graph {
                            let [width, height] = g.map.extent();
                            let fit = ((l.width - 40.) / width).min(graph_height / height);
                            g.scale = fit.clamp(0.5, 1.15);
                            g.center = if fit >= 0.5 {
                                g.map.midpoint()
                            } else {
                                g.map.nodes[g.current].point()
                            };
                            cx.notify();
                        }
                    },
                )),
            )
            .child(
                small("graph-center", "定位当前任务", "\u{e81d}").on_click(cx.listener(
                    |this, _, _, cx| {
                        if let Some(g) = &mut this.graph {
                            g.focus(g.current);
                            cx.notify();
                        }
                    },
                )),
            );
        let search = row()
            .w_full()
            .h(px(35.))
            .flex_none()
            .gap(px(5.))
            .child(
                div()
                    .w(px(if l.narrow { 144. } else { 188. }))
                    .border_1()
                    .border_color(rgb(c.divider))
                    .rounded(edge(6.))
                    .child(g.search.clone()),
            )
            .when(!g.search.read(cx).query().trim().is_empty(), |d| {
                d.child(muted(g.matches.len().to_string())).child(
                    small("graph-forward", "下一个匹配项", "\u{e70d}").on_click(cx.listener(
                        |this, _, _, cx| {
                            if let Some(g) = &mut this.graph {
                                g.next_match(false);
                                cx.notify();
                            }
                        },
                    )),
                )
            })
            .child(fill())
            .when(l.width >= 760., |d| {
                d.child(muted(tr("拖动平移 · Ctrl + 滚轮缩放")))
            })
            .child(muted(counts));
        let footer = row()
            .h(px(58.))
            .w_full()
            .gap(px(7.))
            .flex_none()
            .child(
                column()
                    .flex_1()
                    .gap(px(2.))
                    .child(bold(title))
                    .child(muted(if g.map.links == 0 {
                        tr("还没有关系，可在右侧设置前置任务。").to_owned()
                    } else {
                        info
                    })),
            )
            .child(
                button("graph-pre", "设置前置", "\u{e8f1}")
                    .border_color(rgb(c.divider))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.open_dialog(Dialog::Relation(id), w, cx)
                    })),
            )
            .child(
                primary("graph-view", "查看任务", "")
                    .on_click(cx.listener(|this, _, w, cx| this.close_graph(true, w, cx))),
            );
        column()
            .size_full()
            .gap(px(5.))
            .child(header)
            .child(search)
            .child(body)
            .child(footer)
    }
}
