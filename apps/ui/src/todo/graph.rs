//! A navigable dependency graph over the existing board. Editing a link
//! uses the same cycle and stale-edit checks as the inspector.
use super::*;
use gpui::{MouseMoveEvent, ScrollEvent};
use map::Map;
use platform_win::locale::tr;

mod map;
mod paint;
mod view;

pub(super) struct Graph {
    map: Map,
    current: usize,
    all: bool,
    snapshot: std::sync::Weak<Board>,
    center: [f32; 2],
    scale: f32,
    drag: Option<[f32; 2]>,
    search: Input,
    matches: Vec<usize>,
}

impl Graph {
    fn focus(&mut self, i: usize) {
        self.current = i;
        self.center = self.map.nodes[i].point();
        self.drag = None;
    }
    fn pan(&mut self, dx: f32, dy: f32) {
        self.center = self.map.clamp([
            self.center[0] - dx / self.scale,
            self.center[1] - dy / self.scale,
        ]);
    }
    fn zoom(&mut self, larger: bool) {
        self.scale = (self.scale + if larger { 0.1 } else { -0.1 }).clamp(0.5, 1.5);
    }
    fn id(&self) -> u64 {
        self.map.nodes[self.current].id
    }
    fn find(&mut self, board: &Board, rows: &Timeline, cx: &App) {
        self.matches = self.map.find(board, rows, self.search.read(cx).query());
    }
    fn next_match(&mut self, backward: bool) {
        if self.matches.is_empty() {
            return;
        }
        let n = self.matches.len();
        let next = match self.matches.iter().position(|i| *i == self.current) {
            Some(i) if backward => (i + n - 1) % n,
            Some(i) => (i + 1) % n,
            None if backward => n - 1,
            None => 0,
        };
        self.focus(self.matches[next]);
    }
}

impl Page {
    pub(super) fn open_graph(&mut self, seed: Option<u64>, w: &mut Window, cx: &mut Context<Self>) {
        if self.saving || self.modal() {
            return;
        }
        self.menu = None;
        let all = seed.is_none();
        let Some((map, current)) = Map::build(&self.board, seed.or(self.selected), all) else {
            self.toast("先创建任务，再查看依赖关系", cx);
            return;
        };
        let search = field("查找节点", "查找节点", 1, w, cx);
        cx.observe(&search, |this, changed, cx| {
            if let Some(g) = &mut this.graph
                && g.search == changed
                && !changed.read(cx).composing()
            {
                g.find(&this.board, &this.rows, cx);
                if let Some(&i) = g.matches.first() {
                    g.focus(i);
                }
                cx.notify();
            }
        })
        .detach();
        self.multi = false;
        self.checked.clear();
        self.error = None;
        self.graph = Some(Graph {
            center: map.nodes[current].point(),
            map,
            current,
            all,
            search,
            matches: Vec::new(),
            scale: if layout(w).narrow { 0.8 } else { 1. },
            drag: None,
            snapshot: Arc::downgrade(&self.board),
        });
        w.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn sync_graph(&mut self, force: bool, cx: &mut Context<Self>) {
        let Some(g) = &mut self.graph else {
            return;
        };
        let snapshot = Arc::downgrade(&self.board);
        if !force && std::sync::Weak::ptr_eq(&snapshot, &g.snapshot) {
            return;
        }
        let Some((map, index)) = Map::build(&self.board, Some(g.id()), g.all) else {
            self.graph = None;
            return;
        };
        g.snapshot = snapshot;
        let same = g.id() == map.nodes[index].id
            && g.map.nodes[g.current].point() == map.nodes[index].point();
        g.map = map;
        if same && !force {
            g.current = index;
            g.center = g.map.clamp(g.center);
            g.drag = None;
        } else {
            g.focus(index);
        }
        g.find(&self.board, &self.rows, cx);
    }

    fn close_graph(&mut self, details: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(g) = self.graph.take() else {
            return;
        };
        if details {
            self.open_task(g.id(), w, cx);
        } else {
            w.focus(&self.focus, cx);
            cx.notify();
        }
    }

    pub(super) fn graph_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(g) = &mut self.graph else {
            return false;
        };
        let key = e.keystroke.key.as_str();
        let m = e.keystroke.modifiers;
        let entry = g.search.focus_handle(cx).is_focused(w);
        if g.search.read(cx).composing() {
            return false;
        }
        match key {
            "escape" if !g.search.read(cx).query().is_empty() => {
                input::sync_text(&g.search, "", w, cx);
                w.focus(&self.focus, cx);
            }
            "escape" => self.close_graph(false, w, cx),
            "f" if m.control => w.focus(&g.search.focus_handle(cx), cx),
            "enter" if entry => g.next_match(m.shift),
            _ if entry => return false,
            "z" if m.control => self.undo(w, cx),
            "left" | "right" | "up" | "down" => {
                if let Some(k) = g.map.neighbour(g.current, key) {
                    g.focus(k);
                }
            }
            "+" | "=" => g.zoom(true),
            "-" => g.zoom(false),
            "0" => {
                g.scale = 1.;
                g.focus(g.current);
            }
            "enter" if self.focus.is_focused(w) => self.close_graph(true, w, cx),
            _ => return false,
        }
        cx.notify();
        true
    }

    fn graph_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(g) = &mut self.graph else {
            return;
        };
        let Some(prev) = g.drag else {
            return;
        };
        if e.pressed_button != Some(MouseButton::Left) {
            g.drag = None;
            return;
        }
        let p = [f32::from(e.position.x), f32::from(e.position.y)];
        g.pan(p[0] - prev[0], p[1] - prev[1]);
        g.drag = Some(p);
        cx.notify();
    }
    fn graph_scroll(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(g) = &mut self.graph else {
            return;
        };
        let delta = e.delta.pixel_delta(px(42.));
        if e.modifiers.control {
            g.zoom(delta.y > px(0.));
        } else if e.modifiers.shift || g.map.only_row() {
            g.pan(f32::from(delta.x + delta.y), 0.);
        } else {
            g.pan(delta.x.into(), delta.y.into());
        }
        cx.stop_propagation();
        cx.notify();
    }
}
