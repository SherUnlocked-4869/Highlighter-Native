//! Manual zooms stay anchored to source time across trims and undo.
use super::*;
use host_recording::Zoom;
use timeline::stamp;

fn line() -> Div {
    div().flex().flex_wrap().items_center().gap(px(6.))
}

impl Page {
    pub(super) fn zoom_panel(&self, p: &PlayerState, cx: &mut Context<Self>) -> Div {
        let mut panel = toolbar::group().py(px(14.)).gap(px(8.));
        if p.dimensions.0 < 2 || p.dimensions.1 < 2 {
            return panel.child(note("原片尺寸未知，无法添加局部放大"));
        }
        let zooms = &p.options.zooms;
        let mut heading = line().child(title("局部放大").text_size(px(15.)));
        if zooms.len() < Zoom::LIMIT && !p.timeline.clips.is_empty() {
            heading = heading.child(
                control("add-zoom", "在播放头添加放大", false)
                    .tab_index(0)
                    .on_click(cx.listener(|this, _, _, cx| this.add_zoom(cx))),
            );
        }
        panel = panel.child(heading).child(note(
            "最多 8 段，每段至少 0.6 秒。裁剪后不足 0.6 秒的放大效果会跳过。",
        ));
        for (i, z) in zooms.iter().copied().enumerate() {
            let middle = z.start + (z.end - z.start) / 2;
            let mut tools = line()
                .child(note(format!(
                    "{} – {}  ·  {}%  ·  ({:.0}%, {:.0}%)",
                    stamp(z.start),
                    stamp(z.end),
                    z.percent,
                    z.x as f64 / 10.,
                    z.y as f64 / 10.
                )))
                .child(
                    control(("zoom-goto", i), "定位", false)
                        .tab_index(0)
                        .on_click(cx.listener(move |this, _, _, cx| this.zoom_seek(middle, cx))),
                )
                .child(
                    control(("zoom-pick", i), "选择焦点", false)
                        .tab_index(0)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            let Some(p) = this.player.as_mut() else {
                                return;
                            };
                            p.pick_zoom = Some(i);
                            p.time_fields = None;
                            w.focus(&this.focus, cx);
                            this.scroll.set_offset(gpui::point(px(0.), px(0.)));
                            this.zoom_seek(middle, cx);
                        })),
                );
            for (kind, label) in [(0usize, "倍率"), (1, "时长")] {
                tools = tools.child(
                    control(
                        (
                            if kind == 0 {
                                "zoom-scale"
                            } else {
                                "zoom-length"
                            },
                            i,
                        ),
                        label,
                        false,
                    )
                    .tab_index(0)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        let Some(p) = this.player.as_mut() else {
                            return;
                        };
                        let limit = p
                            .options
                            .zooms
                            .get(i + 1)
                            .map_or(p.duration_ms, |n| n.start);
                        let Some(z) = p.options.zooms.get_mut(i) else {
                            return;
                        };
                        let (mut values, current) = if kind == 0 {
                            (
                                (125u64..=300).step_by(5).collect::<Vec<_>>(),
                                u64::from(z.percent),
                            )
                        } else {
                            let mut lengths =
                                vec![600, 1000, 1500, 2000, 2500, 3000, 4000, 5000, 8000, 10000];
                            lengths.retain(|n| *n <= limit.saturating_sub(z.start));
                            (lengths, z.end - z.start)
                        };
                        if !values.contains(&current) {
                            values.push(current);
                            values.sort_unstable();
                        }
                        let names = values
                            .iter()
                            .map(|n| {
                                if kind == 0 {
                                    format!("{n}%")
                                } else {
                                    stamp(*n)
                                }
                            })
                            .collect::<Vec<_>>();
                        let labels = names.iter().map(String::as_str).collect::<Vec<_>>();
                        let old = values.iter().position(|n| *n == current).unwrap_or(0);
                        let Some(choice) = toolbar::choose(&labels, old, w) else {
                            return;
                        };
                        if choice == old {
                            return;
                        }
                        if kind == 0 {
                            z.percent = values[choice] as u32;
                        } else {
                            z.end = z.start + values[choice];
                        }
                        let target = z.start + (z.end - z.start) / 2;
                        p.changed();
                        this.zoom_seek(target, cx);
                    })),
                );
            }
            panel = panel.child(
                tools
                    .child(
                        control(
                            ("zoom-ease", i),
                            if z.smooth { "缓入缓出" } else { "线性" },
                            z.smooth,
                        )
                        .tab_index(0)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let Some(p) = this.player.as_mut() else {
                                return;
                            };
                            if let Some(item) = p.options.zooms.get_mut(i) {
                                item.smooth = !item.smooth;
                                p.changed();
                                this.zoom_seek(middle, cx);
                            }
                        })),
                    )
                    .child(
                        control(("zoom-remove", i), "删除放大", false)
                            .tab_index(0)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let Some(p) = this.player.as_mut() else {
                                    return;
                                };
                                if i < p.options.zooms.len() {
                                    p.options.zooms.remove(i);
                                    p.changed();
                                    let t = player_position(p);
                                    this.zoom_seek(t, cx);
                                }
                            })),
                    ),
            );
        }
        panel
    }

    fn add_zoom(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.player.as_mut() else {
            return;
        };
        let start = player_position(p);
        let zooms = &mut p.options.zooms;
        let i = zooms.partition_point(|z| z.start <= start);
        let limit = zooms.get(i).map_or(p.duration_ms, |n| n.start);
        let end = start.saturating_add(2000).min(limit);
        let retained: u64 = p
            .timeline
            .clips
            .iter()
            .map(|c| end.min(c.end).saturating_sub(start.max(c.start)))
            .sum();
        if zooms.len() >= Zoom::LIMIT
            || (i > 0 && zooms[i - 1].end > start)
            || retained < Zoom::MIN_MS
            || !p.timeline.clips.iter().any(|c| c.contains(start))
        {
            p.error = Some("请在保留片段内选择至少 0.6 秒且不重叠的时段".into());
            cx.notify();
            return;
        }
        zooms.insert(
            i,
            Zoom {
                start,
                end,
                percent: 200,
                x: 500,
                y: 500,
                smooth: true,
            },
        );
        p.changed();
        self.zoom_seek(start + (end - start) / 2, cx);
    }

    fn zoom_seek(&mut self, target: u64, cx: &mut Context<Self>) {
        let Some(p) = self.player.as_mut() else {
            return;
        };
        p.playing = false;
        p.time_fields = None;
        self.player_seek_to(target, cx);
    }

    pub(super) fn pick_on_stage(&self, stage: Div, p: &PlayerState, cx: &mut Context<Self>) -> Div {
        let bounds = p.preview_bounds.clone();
        stage
            .cursor(gpui::CursorStyle::Crosshair)
            .child(
                gpui::canvas(
                    move |b, _, _| *bounds.borrow_mut() = Some(b),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| {
                    let Some(p) = this.player.as_ref() else {
                        return;
                    };
                    if p.loading || p.image.is_none() {
                        return;
                    }
                    let Some(b) = p.preview_bounds.borrow().clone() else {
                        return;
                    };
                    let (w, h) = (b.size.width.as_f32(), b.size.height.as_f32());
                    let (iw, ih) = (p.dimensions.0 as f32, p.dimensions.1 as f32);
                    let k = (w / iw).min(h / ih);
                    let x = (e.position.x.as_f32() - b.origin.x.as_f32() - (w - iw * k) / 2.)
                        / (iw * k);
                    let y = (e.position.y.as_f32() - b.origin.y.as_f32() - (h - ih * k) / 2.)
                        / (ih * k);
                    if (0.0..=1.).contains(&x) && (0.0..=1.).contains(&y) {
                        this.finish_zoom_pick(
                            Some(((x * 1000.).round() as u32, (y * 1000.).round() as u32)),
                            cx,
                        );
                    }
                }),
            )
    }

    pub(super) fn finish_zoom_pick(&mut self, point: Option<(u32, u32)>, cx: &mut Context<Self>) {
        let Some(p) = self.player.as_mut() else {
            return;
        };
        let Some(i) = p.pick_zoom.take() else { return };
        if let Some((x, y)) = point
            && let Some(z) = p.options.zooms.get_mut(i)
        {
            z.x = x;
            z.y = y;
            p.changed();
        }
        let t = p.position_ms;
        self.zoom_seek(t, cx);
    }
}
