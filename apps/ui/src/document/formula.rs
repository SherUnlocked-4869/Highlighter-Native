//! A small local math renderer. Unsupported syntax falls back to the editable
//! source, which is also the only representation used for Markdown export.
use super::*;
mod parser;
mod symbols;
use parser::{Error, Part, parse};

fn script(mark: char, text: &str) -> String {
    if text.chars().count() <= 4 {
        let map = if mark == '^' {
            "⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻⁼⁽⁾ⁱⁿ"
        } else {
            "₀₁₂₃₄₅₆₇₈₉₊₋₌₍₎ᵢₙ"
        };
        if let Some(s) = text
            .chars()
            .map(|c| map.chars().nth("0123456789+-=()in".find(c)?))
            .collect::<Option<String>>()
        {
            return s;
        }
    }
    format!("{mark}({text})")
}

// Adjacent math tokens share a text node in the preview. Recover operator
// spacing for linear copy without modifying text-mode arguments or LaTeX.
fn append_math(out: &mut String, run: &str) {
    const OPERATORS: &str = "+-−=*/<>±∓×÷·∗⊕⊖⊗≤≥≠≈≡∼≃∝∈∉⊂⊆⊃⊇∪∩∖→←↔⇒⇐⇔↦∧∨∥⊥";
    for ch in run.chars() {
        if ch.is_whitespace() {
            if !out.is_empty() && !out.ends_with(char::is_whitespace) {
                out.push(' ');
            }
            continue;
        }
        if OPERATORS.contains(ch) {
            let prev = out.trim_end().chars().next_back();
            let unary = matches!(ch, '+' | '-' | '−' | '±' | '∓')
                && prev.is_none_or(|p| OPERATORS.contains(p) || "([{,⟨".contains(p));
            if !unary && prev.is_some() && !out.ends_with(char::is_whitespace) {
                out.push(' ');
            }
            out.push(ch);
            if !unary {
                out.push(' ');
            }
        } else {
            if ",)]}⟩".contains(ch) {
                out.truncate(out.trim_end().len());
            }
            out.push(ch);
            if ch == ',' {
                out.push(' ');
            }
        }
    }
}

fn linear(parts: &[Part]) -> String {
    let mut out = String::new();
    for part in parts {
        match part {
            Part::Text(s) => append_math(&mut out, s),
            Part::Literal(s) => out.push_str(s),
            Part::Function(s) => {
                out.push_str(s);
                out.push(' ');
            }
            Part::Fraction(n, d) => out.push_str(&format!("({}) / ({})", linear(n), linear(d))),
            Part::Binomial(n, k) => out.push_str(&format!("C({}, {})", linear(n), linear(k))),
            Part::Root(index, x) => {
                if !index.is_empty() {
                    out.push_str(&script('^', &linear(index)));
                }
                out.push_str(&format!("√({})", linear(x)));
            }
            Part::Scripts {
                base, lower, upper, ..
            } => {
                let value = linear(std::slice::from_ref(base.as_ref()));
                if matches!(base.as_ref(), Part::Fraction(..) | Part::Style("", _)) {
                    out.push_str(&format!("({value})"));
                } else {
                    out.push_str(value.trim_end());
                }
                for (mark, arg) in [('_', lower), ('^', upper)] {
                    if !arg.is_empty() {
                        out.push_str(&script(mark, &linear(arg)));
                    }
                }
                if matches!(base.as_ref(), Part::Function(_)) {
                    out.push(' ');
                }
            }
            Part::Style(_, arg) => out.push_str(&linear(arg)),
            Part::Accent(mark, arg) => {
                let value = linear(arg);
                let (name, combining) = match *mark {
                    "ˆ" => ("hat", '\u{0302}'),
                    "¯" => ("bar", '\u{0304}'),
                    "→" => ("vec", '\u{20d7}'),
                    "˙" => ("dot", '\u{0307}'),
                    "¨" => ("ddot", '\u{0308}'),
                    "˜" => ("tilde", '\u{0303}'),
                    "‾" => ("overline", '\u{0305}'),
                    _ => ("underline", '\u{0332}'),
                };
                if value.chars().count() == 1 {
                    out.push_str(&value);
                    out.push(combining);
                } else {
                    out.push_str(&format!("{name}({value})"));
                }
            }
            Part::Fence(l, body, r) => {
                out.push_str(l);
                out.push_str(&linear(body));
                out.push_str(r);
            }
            Part::Table(name, rows) => {
                let (left, right) = fences(name);
                out.push_str(if left.is_empty() { "[" } else { left });
                for (i, row) in rows.iter().enumerate() {
                    if i != 0 {
                        out.push_str("; ");
                    }
                    for (j, cell) in row.iter().enumerate() {
                        if j != 0 {
                            out.push_str(if name == "aligned" { " " } else { ", " });
                        }
                        out.push_str(&linear(cell));
                    }
                }
                out.push_str(match (left, right) {
                    ("{", "") => "}",
                    (_, "") => "]",
                    _ => right,
                });
            }
        }
    }
    out
}

fn fences(name: &str) -> (&'static str, &'static str) {
    match name {
        "pmatrix" => ("(", ")"),
        "bmatrix" => ("[", "]"),
        "Bmatrix" => ("{", "}"),
        "vmatrix" => ("|", "|"),
        "Vmatrix" => ("‖", "‖"),
        "cases" => ("{", ""),
        _ => ("", ""),
    }
}

fn line(size: f32) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .whitespace_nowrap()
        .text_size(px(size))
        .line_height(px(size * 1.25))
}

fn fenced(left: &str, content: Div, right: &str, size: f32, rows: usize) -> Div {
    let delimiter = |s: &str| {
        let edge = div().flex_none().border_color(rgb(0x35475a));
        match s {
            "" => edge,
            "[" => edge
                .w(px(size * 0.3))
                .border_l_1()
                .border_t_1()
                .border_b_1(),
            "]" => edge
                .w(px(size * 0.3))
                .border_r_1()
                .border_t_1()
                .border_b_1(),
            "|" => edge.border_l_1(),
            "‖" => edge.w(px(3.)).border_l_1().border_r_1(),
            _ => line(size * (rows as f32 * 1.2).clamp(1.2, 4.)).child(s.to_owned()),
        }
    };
    div()
        .flex()
        .flex_none()
        .gap(px(3.))
        .child(delimiter(left))
        .child(content)
        .child(delimiter(right))
}

fn typeset(parts: &[Part], size: f32) -> Div {
    let small = (size * 0.72).max(10.);
    let column = || div().flex().flex_col().flex_none().items_center();
    let mut row = line(size);
    for part in parts {
        let element = match part {
            Part::Text(s) | Part::Literal(s) => div().flex_none().child(s.clone()),
            Part::Function(s) => div().flex_none().pr(px(3.)).child(s.clone()),
            Part::Root(index, x) => {
                let radical = line(size * 1.22).child("√");
                line(size)
                    .when(!index.is_empty(), |el| {
                        el.child(typeset(index, small).pb(px(size * 0.65)))
                    })
                    .child(radical)
                    .child(
                        typeset(x, size)
                            .border_t_1()
                            .border_color(rgb(0x35475a))
                            .px(px(2.)),
                    )
            }
            Part::Binomial(n, k) => {
                let inner = (size * 0.9).max(10.);
                let stack = column().child(typeset(n, inner)).child(typeset(k, inner));
                fenced("(", stack, ")", size, 2)
            }
            Part::Fraction(n, d) => {
                let inner = (size * 0.9).max(10.);
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .mx(px(2.))
                    .child(
                        typeset(n, inner)
                            .px_1()
                            .border_b_1()
                            .border_color(rgb(0x35475a)),
                    )
                    .child(typeset(d, inner).px_1())
            }
            Part::Scripts {
                base,
                upper,
                lower,
                limits,
            } => {
                let base = typeset(std::slice::from_ref(base.as_ref()), size);
                if *limits {
                    column()
                        .when(!upper.is_empty(), |el| el.child(typeset(upper, small)))
                        .child(base)
                        .when(!lower.is_empty(), |el| el.child(typeset(lower, small)))
                } else {
                    let side = |arg: &[Part]| {
                        if arg.is_empty() {
                            div().h(px(size * 0.72))
                        } else {
                            typeset(arg, small)
                        }
                    };
                    line(size).child(base).child(
                        div()
                            .flex()
                            .flex_none()
                            .flex_col()
                            .items_start()
                            .child(side(upper))
                            .child(side(lower)),
                    )
                }
            }
            Part::Accent(mark, body) => {
                let content = typeset(body, size).border_color(rgb(0x35475a));
                match *mark {
                    "¯" | "‾" => content.border_t_1(),
                    "_" => content.border_b_1(),
                    _ => column()
                        .child(line(size * 0.85).h(px(size * 0.55)).child(*mark))
                        .child(content),
                }
            }
            Part::Style(style, body) => {
                let content = typeset(body, size);
                match *style {
                    "bold" => content.font_weight(gpui::FontWeight::BOLD),
                    "italic" => content.italic(),
                    "mono" => content.font_family("Consolas"),
                    "sans" => content.font_family("Segoe UI"),
                    _ => content,
                }
            }
            Part::Fence(l, body, r) => {
                let rows = if body
                    .iter()
                    .any(|p| matches!(p, Part::Fraction(..) | Part::Binomial(..) | Part::Table(..)))
                {
                    2
                } else {
                    1
                };
                fenced(l, typeset(body, size), r, size, rows)
            }
            Part::Table(name, rows) => {
                let cols = rows.iter().map(Vec::len).max().unwrap_or(1);
                let size = if name == "smallmatrix" { small } else { size };
                let mut grid = div()
                    .grid()
                    .grid_cols_max_content(cols as u16)
                    .grid_rows_max_content(rows.len() as u16)
                    .items_center()
                    .gap(px(4.))
                    .flex_none();
                for cells in rows {
                    for i in 0..cols {
                        let cell = cells.get(i).map(Vec::as_slice).unwrap_or_default();
                        grid = grid.child(
                            typeset(cell, size)
                                .when(name != "aligned", |el| el.px(px(4.)))
                                .when(name == "cases" || name == "aligned" && i % 2 == 1, |el| {
                                    el.justify_start()
                                })
                                .when(name == "aligned" && i % 2 == 0, |el| el.justify_end()),
                        );
                    }
                }
                let (l, r) = fences(name);
                fenced(l, grid, r, size, rows.len())
            }
        };
        row = row.child(element);
    }
    row
}

fn fallback(reason: Error, source: &str) -> Div {
    let label = match reason {
        Error::Empty => tr("没有公式源码，请编辑公式源码").to_owned(),
        Error::Syntax => tr("语法错误，已保留输入").to_owned(),
        Error::Unsupported(command) => {
            let name = command.chars().take(48).collect::<String>();
            format!("{} · {name}", tr("无法预览"))
        }
        Error::Limit => platform_win::locale::pick(
            "公式过长或结构过于复杂，已保留源码",
            "Formula too long or too complex. Source kept.",
            "公式過長或結構過於複雜，已保留原始碼",
        )
        .to_owned(),
    };
    // The editable field and both copy actions always use the full input.
    // Do not lay out an unbounded second copy of a pasted document.
    let end = source.char_indices().nth(4000).map(|(i, _)| i);
    let sample = end.map_or_else(|| source.to_owned(), |end| format!("{}…", &source[..end]));
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(note(label).text_color(rgb(0xb54729)))
        .when(!sample.is_empty(), |el| {
            el.child(
                div()
                    .font_family("Consolas")
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .child(sample),
            )
        })
}

impl Document {
    pub(super) fn formula(
        &self,
        id: usize,
        field: Entity<input::TextInput>,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let source = field.read(cx).query();
        let text = if source.len() > 12_000 {
            source
        } else {
            vision::formula_source(source).0.trim()
        };
        let mut buttons = horizontal().flex_wrap();
        for (key, label, mode) in [
            ("latex", "复制 LaTeX", 0u8),
            ("linear", "复制线性文本", 1),
            ("source", "复制源码", 2),
        ] {
            let field = field.clone();
            buttons = buttons.child(button((key, id), label, true).on_click(cx.listener(
                move |this, _, w, cx| {
                    let source = field.read(cx).query();
                    let (latex, wrapper) = vision::formula_source(source);
                    let original = if wrapper.is_some() { latex } else { source };
                    let (copy, fallback) = match mode {
                        2 => (source.to_owned(), false),
                        1 => match parse(latex.trim()) {
                            Ok(parts) => (linear(&parts).trim().to_owned(), false),
                            Err(_) => (source.to_owned(), true),
                        },
                        _ => (original.to_owned(), false),
                    };
                    let Some(owner) = home::handle(w) else { return };
                    this.status = match export::copy_text(owner, &copy) {
                        Ok(_) if fallback => platform_win::locale::pick(
                            "无法转换为线性文本，已复制公式源码",
                            "Linear conversion unavailable. Formula source copied.",
                            "無法轉換為線性文字，已複製公式原始碼",
                        )
                        .into(),
                        Ok(_) if mode == 2 => platform_win::locale::pick(
                            "已复制公式源码",
                            "Formula source copied.",
                            "已複製公式原始碼",
                        )
                        .into(),
                        Ok(status) | Err(status) => status,
                    };
                    cx.notify();
                },
            )));
        }
        let parsed = parse(text);
        let invalid = parsed.is_err() && !text.is_empty();
        let preview = match parsed {
            Ok(parts) => div().flex().items_center().child(typeset(&parts, 17.)),
            Err(reason) => fallback(reason, source),
        };
        let narrow = narrow_layout(w);
        div()
            .flex()
            .gap_3()
            .when(narrow, |d| d.flex_col())
            .child(
                div()
                    .min_w_0()
                    .when(!narrow, |d| d.flex_1())
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(note("公式源码"))
                    .child(
                        div()
                            .font_family("Consolas")
                            .border_1()
                            .rounded(home::general::edge(6.))
                            .border_color(rgb(if invalid { 0xb54729 } else { LINE }))
                            .child(field),
                    )
                    .child(buttons),
            )
            .child(
                div()
                    .min_w_0()
                    .when(!narrow, |d| d.flex_1())
                    .child(note("预览"))
                    .child(
                        div()
                            .id(("math", id))
                            .overflow_scroll()
                            .border_1()
                            .border_color(rgb(LINE))
                            .rounded(home::general::edge(6.))
                            .min_h(px(68.))
                            .max_h(px(260.))
                            .p_2()
                            .font_family("Cambria Math")
                            .text_size(px(17.))
                            .child(preview),
                    ),
            )
    }
}
