use super::*;
use platform_win::locale::tr;

pub(super) type Button = Stateful<Div>;

#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub width: f32,
    pub rail: f32,
    pub split: bool,
    pub detail: f32,
    pub dense: bool,
    pub narrow: bool,
}

fn measure(full: f32, dense: bool) -> Layout {
    // Same breakpoints, rail and margins as Home::render, including the
    // rail's jump at 800px. Never squeeze a second pane into the list.
    let rail = home::workspace_rail(full);
    let width = (full - rail - if rail == 0. { 14. } else { 8. }).min(1320.)
        - if full < 800. { 32. } else { 40. };
    let rail = (width * 0.20).clamp(144., 186.);
    let remaining = width - rail - 12.;
    let split = remaining >= 604.;
    let detail = if split {
        (remaining * 0.36).clamp(284., 382.)
    } else {
        remaining.min(384.)
    };
    Layout {
        width,
        rail,
        split,
        detail,
        dense,
        narrow: width < 665.,
    }
}

pub(super) fn layout(w: &Window) -> Layout {
    measure(window_frame::breakpoint_width(w).into(), compact())
}

pub(super) fn field(
    label: &'static str,
    placeholder: &'static str,
    rows: usize,
    w: &mut Window,
    cx: &mut App,
) -> Input {
    let field = input::field(cx, w, label, placeholder, 0, String::new());
    field.update(cx, |input, _| {
        input.compact = true;
        if rows > 1 {
            input.multiline(rows);
        }
    });
    field
}

pub(super) fn text(label: impl Into<String>) -> Div {
    div()
        .min_w_0()
        .overflow_hidden()
        .text_ellipsis()
        .whitespace_nowrap()
        .child(label.into())
}

pub(super) fn muted(label: impl Into<String>) -> Div {
    text(label)
        .text_size(px(12.))
        .text_color(rgb(colors().secondary))
}

pub(super) fn bold(label: impl Into<String>) -> Div {
    text(label).font_weight(gpui::FontWeight::SEMIBOLD)
}

pub(super) fn glyph(mark: &'static str, size: f32, ink: Rgba) -> Div {
    icon(mark).text_size(px(size)).text_color(ink).flex_none()
}

pub(super) fn row() -> Div {
    div().flex().items_center().min_w_0()
}

pub(super) fn column() -> Div {
    div().flex().flex_col().min_w_0().min_h_0()
}

pub(super) fn fill() -> Div {
    div().flex_1().min_w_0()
}

pub(super) fn line() -> Div {
    div()
        .flex_none()
        .h(px(1.))
        .w_full()
        .bg(rgb(colors().divider))
}

pub(super) fn card() -> Div {
    column()
        .bg(rgb(colors().surface))
        .border_1()
        .border_color(rgb(colors().divider))
        .rounded(edge(12.))
        .overflow_hidden()
}

fn tap_base(id: impl Into<gpui::ElementId>, label: impl Into<String>) -> Button {
    let label = label.into();
    row()
        .id(id)
        .debug_selector(|| label.clone())
        .role(Role::Button)
        .aria_label(label)
        .h(px(if compact() { 28. } else { 32. }))
        .gap(px(6.))
        .px(px(8.))
        .rounded(edge(6.))
        .border_1()
        .border_color(gpui::transparent_black())
}

pub(super) fn tap(id: impl Into<gpui::ElementId>, label: impl Into<String>) -> Button {
    tap_if(id, label, true)
}

pub(super) fn tap_if(
    id: impl Into<gpui::ElementId>,
    label: impl Into<String>,
    enabled: bool,
) -> Button {
    let base = tap_base(id, label);
    if !enabled {
        return base.cursor_default().opacity(0.5);
    }
    let c = colors();
    base.tab_index(0)
        .cursor_pointer()
        .hover(move |d| d.bg(rgb(c.hover)))
        .active(move |d| d.bg(rgb(c.pressed)))
        .focus_visible(move |d| d.border_color(rgb(c.link)))
}

pub(super) fn accent(
    id: impl Into<gpui::ElementId>,
    label: impl Into<String>,
    danger: bool,
) -> Button {
    let c = colors();
    // The warning fill is independent of the user's chosen accent.
    let ink = if danger { c.surface } else { c.on_primary };
    tap_base(id, label)
        .tab_index(0)
        .cursor_pointer()
        .bg(rgb(if danger { c.danger } else { c.primary }))
        .text_color(rgb(ink))
        .hover(move |d| {
            if danger {
                d.opacity(0.92)
            } else {
                d.bg(rgb(c.emphasis(false)))
            }
        })
        .active(move |d| {
            if danger {
                d.opacity(0.8)
            } else {
                d.bg(rgb(c.emphasis(true)))
            }
        })
        .focus_visible(move |d| d.border_color(rgb(ink)))
}

pub(super) fn button(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    mark: &'static str,
) -> Button {
    button_if(id, label, mark, true)
}

pub(super) fn button_if(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    mark: &'static str,
    enabled: bool,
) -> Button {
    let label = tr(label);
    tap_if(id, label, enabled)
        .justify_center()
        .flex_none()
        .when(!mark.is_empty(), |d| {
            d.child(glyph(mark, 15., rgb(colors().secondary)))
        })
        .child(text(label))
}

pub(super) fn primary(
    id: impl Into<gpui::ElementId>,
    label: impl Into<String>,
    mark: &'static str,
) -> Button {
    action_button(id, label, mark, false)
}

pub(super) fn action_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<String>,
    mark: &'static str,
    danger: bool,
) -> Button {
    let label = label.into();
    let translated = tr(&label).to_owned();
    accent(id, translated.clone(), danger)
        .flex_none()
        .justify_center()
        .px(px(11.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .when(!mark.is_empty(), |d| {
            d.child(home::fluent(mark, 14.))
        })
        .child(text(translated))
}

pub(super) fn small(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    mark: &'static str,
) -> Button {
    small_if(id, label, mark, true)
}

pub(super) fn small_if(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    mark: &'static str,
    enabled: bool,
) -> Button {
    tap_if(id, tr(label), enabled)
        .flex_none()
        .justify_center()
        .size(px(28.))
        .px_0()
        .child(glyph(mark, 15., rgb(colors().secondary)))
}

pub(super) fn check_button(id: impl Into<gpui::ElementId>, label: &str, yes: bool) -> Button {
    tap(id, tr(label).to_owned())
        .role(Role::CheckBox)
        .aria_toggled(yes.into())
        .child(home::check_mark(yes, 15.))
        .child(text(tr(label)))
}

pub(super) fn choice(
    id: impl Into<gpui::ElementId>,
    label: impl Into<String>,
    selected: bool,
) -> Button {
    let c = colors();
    let name = label.into();
    tap(id, name.clone())
        .w_full()
        .flex_none()
        .when(selected, |d| {
            d.bg(rgb(c.selected)).text_color(rgb(c.selected_ink))
        })
        .child(text(name).flex_1())
        .when(selected, |d| d.child(glyph("\u{e73e}", 12., rgb(c.link))))
}

pub(super) fn tag(label: &'static str, input: &Input) -> Div {
    column().flex_1().gap(px(5.)).child(muted(tr(label))).child(
        div()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .rounded(edge(6.))
            .border_1()
            .border_color(rgb(colors().divider))
            .child(input.clone()),
    )
}

pub(super) fn creation_stamp(at: Option<i64>) -> Div {
    let value = at
        .map(format_time)
        .unwrap_or_else(|| tr("未记录").to_owned());
    muted(format!("{}  {value}", tr("创建时间")))
        .debug_selector(|| "created-at".into())
        .flex_none()
}

pub(super) fn list_label(board: &Board, id: u64) -> (&str, u8) {
    list_details(&board.lists, id)
}

fn list_details(lists: &[model::List], id: u64) -> (&str, u8) {
    lists
        .iter()
        .find(|l| l.id == id)
        .map_or((tr("未分类"), 0), |l| (&l.name, l.color))
}

pub(super) fn folder_label(board: &Board, id: u64) -> (&str, Div) {
    let (name, color) = list_label(board, id);
    (name, folder_icon(id, color))
}

fn folder_icon(id: u64, color: u8) -> Div {
    glyph(
        if id == 0 { "\u{e896}" } else { "\u{e8b7}" },
        13.,
        tool_ink(color as usize),
    )
}

/// Only a filter can select all lists (None). A new task, including one
/// created by a transfer, always has one destination, with 0 for the inbox.
pub(super) fn list_field<P: 'static>(
    picker: &home::Picker,
    lists: &[model::List],
    selected: Option<u64>,
    all: bool,
    cx: &Context<P>,
    commit: impl Fn(&mut P, Option<u64>, &mut Context<P>) + 'static,
) -> Button {
    let (caption, icon) = match selected {
        Some(id) => {
            let (name, color) = list_details(lists, id);
            (name, Some(folder_icon(id, color)))
        }
        None => (tr("全部清单"), None),
    };
    picker
        .field(
            "todo-composer-list",
            tr("所属清单"),
            caption.to_owned(),
            icon,
            selected.map(|id| id.to_string()),
            || {
                let mut choices = Vec::with_capacity(lists.len() + 2);
                if all {
                    choices.push((None, tr("全部清单").to_owned()));
                }
                choices.push((Some("0".to_owned()), tr("未分类").to_owned()));
                choices.extend(
                    lists
                        .iter()
                        .map(|l| (Some(l.id.to_string()), l.name.clone())),
                );
                choices
            },
            move |this, key, _, cx| {
                let id = match key {
                    None if all => None,
                    Some(key) => {
                        let Ok(id) = key.parse() else { return };
                        Some(id)
                    }
                    _ => return,
                };
                commit(this, id, cx);
            },
            cx,
        )
        .debug_selector(|| "所属清单".into())
}

pub(super) fn folder(board: &Board, id: u64) -> Div {
    let (name, icon) = folder_label(board, id);
    row().gap(px(5.)).child(icon).child(text(name.to_owned()))
}

pub(super) fn view_label(view: View) -> (&'static str, &'static str) {
    let (title, glyph) = match view {
        View::Next => ("接下来", "\u{e76c}"),
        View::Today => ("今天", "\u{e706}"),
        View::Inbox => ("未分类", "\u{e896}"),
        View::All => ("全部", "\u{ea37}"),
        View::Wait => ("等待中", "\u{e823}"),
        View::Done => ("已完成", "\u{e930}"),
        View::Trash => ("回收站", "\u{e74d}"),
    };
    (tr(title), glyph)
}

pub(super) fn veil() -> Div {
    div()
        .absolute()
        .inset_0()
        .occlude()
        .bg(crate::home::popup::scrim())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inspector_always_leaves_readable_task_rows_across_rail_breakpoints() {
        for width in 680..=2560 {
            let l = measure(width as f32, false);
            assert!(l.width >= 576.);
            assert!(l.width - l.rail - 12. >= 420.);
            if l.split {
                assert!(l.width - l.rail - 12. - l.detail - 10. >= 310.);
                assert!((284.0..=396.).contains(&l.detail));
            }
        }
        assert!(!measure(800., false).split);
        assert!(measure(1024., false).split);
    }
}
