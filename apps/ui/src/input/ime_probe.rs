//! GPUI input geometry only. Never send native IME messages or system keystrokes.
use super::*;
use gpui::{InputHandler, PlatformInputHandler};

#[derive(Debug, PartialEq)]
struct Geometry {
    caret: Bounds<Pixels>,
    candidate: Bounds<Pixels>,
}

fn measure(field: &Entity<TextInput>, w: &mut Window, cx: &mut App, n: usize) -> Option<Geometry> {
    let input = field.read(cx);
    if w.is_window_active() || !input.focus_handle.is_focused(w) {
        println!(
            "active={},focused={}",
            w.is_window_active(),
            input.focus_handle.is_focused(w)
        );
        return None;
    }
    let bounds = input.frame.as_ref()?.bounds;
    let end = input.value.content.encode_utf16().count();
    let mut handler = ElementInputHandler::new(bounds, field.clone());
    let selected = handler.selected_text_range(false, w, cx)?.range;
    let marked = handler.marked_text_range(w, cx);
    let expected = match n {
        0 | 11 => (0, 0..0, None),
        1 => (5, 5..5, None),
        2 => (10, 8..8, Some(5..10)),
        3 => (7, 7..7, Some(5..7)),
        4 => (7, 7..7, None),
        5 => (320, 320..320, None),
        6 => (325, 325..325, Some(320..325)),
        7 | 9 => (321, 321..321, None),
        8 => (321, 0..0, None),
        10 => (321, 0..321, None),
        _ => unreachable!(),
    };
    if end != expected.0 || selected != expected.1 || marked != expected.2 {
        println!("len={end},selected={selected:?},marked={marked:?}");
        return None;
    }
    if n == 1 {
        let mut adjusted = None;
        if handler.text_for_range(1..2, &mut adjusted, w, cx)? != "🧪" || adjusted != Some(1..3) {
            return None;
        }
    }
    // The Windows WM_IME_STARTCOMPOSITION path requests the selected range.
    let start = handler.bounds_for_range(selected.clone(), w, cx)?;
    let caret = handler.bounds_for_range(selected.end..selected.end, w, cx)?;
    let anchor = marked.map_or(selected.end, |range| range.start);
    let expected_anchor = handler.bounds_for_range(anchor..anchor, w, cx)?;
    let hit = handler.character_index_for_point(caret.center(), w, cx);
    if start.left() < bounds.left()
        || start.right() > bounds.right()
        || caret.top() != bounds.top()
        || caret.size.height != bounds.size.height
        || caret.left() < bounds.left()
        || caret.right() + CARET_WIDTH > bounds.right()
        || hit != Some(selected.end)
        || handler.selection_bounds_for_range(selected, w, cx) != [start]
        || (matches!(n, 0 | 8 | 11) && caret.left() != bounds.left())
        || (matches!(n, 5..=7 | 9 | 10)
            && (caret.right() + CARET_WIDTH - bounds.right()).abs() > px(0.1))
        || (matches!(n, 2 | 3 | 6) && expected_anchor.left() >= caret.left())
    {
        println!(
            "expected={expected:?},hit={hit:?},bounds={bounds:?},caret={caret:?},anchor={expected_anchor:?}"
        );
        return None;
    }
    // This is the same computation used when GPUI invalidates the candidate position.
    let mut platform = PlatformInputHandler::new(w.to_async(cx), Box::new(handler));
    let candidate = platform.selected_bounds(w, cx)?;
    (candidate == expected_anchor).then_some(Geometry { caret, candidate })
}

pub(crate) fn run(field: Entity<TextInput>, w: &mut Window, cx: &mut App) {
    replay(field, w, cx, 0, None);
}

fn replay(
    field: Entity<TextInput>,
    w: &mut Window,
    cx: &mut App,
    n: usize,
    before: Option<Geometry>,
) {
    let Some(after) = measure(&field, w, cx, n) else {
        println!("failed,step={n},painted");
        cx.quit();
        return;
    };
    let input = field.read(cx);
    let frame = input.frame.as_ref().unwrap();
    let x = if input.value.content.is_empty() {
        px(0.)
    } else {
        frame.line.x_for_index(input.cursor_offset())
    };
    if before.as_ref().is_some_and(|old| old != &after)
        || (frame.bounds.left() + (x - frame.scroll) - after.caret.left()).abs() > px(0.001)
        || (!input.value.content.is_empty()
            && (frame.line.text != input.value.content || frame.cursor != input.cursor_offset()))
        || frame.ime_anchor.map(|a| a.0) != input.composing().then_some(after.candidate.origin)
    {
        println!("failed,step={n},before={before:?},after={after:?}");
        cx.quit();
        return;
    }
    println!(
        "step={n},scale={},left={},right={},caret={},anchor={},top={},height={},scroll={}",
        w.scale_factor(),
        frame.bounds.left().as_f32(),
        frame.bounds.right().as_f32(),
        after.caret.left().as_f32(),
        after.candidate.left().as_f32(),
        after.caret.top().as_f32(),
        after.caret.size.height.as_f32(),
        frame.scroll.as_f32()
    );
    if n == 11 {
        println!("passed,painted=12,before_paint=11");
        cx.quit();
        return;
    }
    let end = input.value.content.encode_utf16().count();
    let mut handler = ElementInputHandler::new(frame.bounds, field.clone());
    match n {
        0 => handler.replace_text_in_range(None, "中🧪e\u{301}", w, cx),
        1 => handler.replace_and_mark_text_in_range(None, "zhong", Some(3..3), w, cx),
        2 => handler.replace_and_mark_text_in_range(None, "中文", Some(2..2), w, cx),
        3 => handler.replace_text_in_range(None, "中文", w, cx),
        4 => handler.replace_text_in_range(Some(0..end), &"目录🧪\\测试文件\\".repeat(32), w, cx),
        5 => handler.replace_and_mark_text_in_range(None, "zhong", Some(5..5), w, cx),
        6 => handler.replace_text_in_range(None, "中", w, cx),
        7 => handler.set_selected_text_range(0..0, w, cx),
        8 => handler.set_selected_text_range(end..end, w, cx),
        9 => handler.set_selected_text_range(0..end, w, cx),
        10 => handler.replace_text_in_range(None, "", w, cx),
        _ => unreachable!(),
    }
    let Some(before) = measure(&field, w, cx, n + 1) else {
        println!("failed,step={},before_paint", n + 1);
        cx.quit();
        return;
    };
    w.refresh();
    w.on_next_frame(move |w, cx| replay(field, w, cx, n + 1, Some(before)));
}
