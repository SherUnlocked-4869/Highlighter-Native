//! A small local math renderer. Unsupported syntax falls back to the editable
//! source, which is also the only representation used for Markdown export.
use super::*;
use std::{iter::Peekable, str::Chars};

enum Part {
    Text(String),
    Fraction(Vec<Part>, Vec<Part>),
    Root(Vec<Part>),
}
fn linear(parts: &[Part]) -> String {
    let mut out = String::new();
    for part in parts {
        match part {
            Part::Text(s) => out.push_str(s),
            Part::Fraction(n, d) => out.push_str(&format!("({}) / ({})", linear(n), linear(d))),
            Part::Root(x) => out.push_str(&format!("√({})", linear(x))),
        }
    }
    out
}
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
fn symbol(key: &str) -> Option<&'static str> {
    Some(match key {
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" => "ε",
        "varepsilon" => "ϵ",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" => "θ",
        "iota" => "ι",
        "kappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "pi" => "π",
        "rho" => "ρ",
        "sigma" => "σ",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" | "varphi" => "φ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        "Gamma" => "Γ",
        "Delta" => "Δ",
        "Theta" => "Θ",
        "Lambda" => "Λ",
        "Xi" => "Ξ",
        "Pi" => "Π",
        "Sigma" => "Σ",
        "Phi" => "Φ",
        "Psi" => "Ψ",
        "Omega" => "Ω",
        "times" => "×",
        "cdot" => "·",
        "div" => "÷",
        "pm" => "±",
        "mp" => "∓",
        "sum" => "∑",
        "prod" => "∏",
        "int" => "∫",
        "iint" => "∬",
        "oint" => "∮",
        "partial" => "∂",
        "nabla" => "∇",
        "infty" => "∞",
        "le" | "leq" => "≤",
        "ge" | "geq" => "≥",
        "ne" | "neq" => "≠",
        "approx" => "≈",
        "equiv" => "≡",
        "sim" => "∼",
        "in" => "∈",
        "notin" => "∉",
        "subset" => "⊂",
        "subseteq" => "⊆",
        "cup" => "∪",
        "cap" => "∩",
        "forall" => "∀",
        "exists" => "∃",
        "emptyset" => "∅",
        "to" | "rightarrow" => "→",
        "leftarrow" => "←",
        "Rightarrow" => "⇒",
        "Leftrightarrow" => "⇔",
        "cdots" => "⋯",
        "ldots" | "dots" => "…",
        "left" | "right" | "displaystyle" | "limits" => "",
        "quad" | "qquad" => " ",
        "sin" => "sin",
        "cos" => "cos",
        "tan" => "tan",
        "log" => "log",
        "ln" => "ln",
        "lim" => "lim",
        "min" => "min",
        "max" => "max",
        _ => return None,
    })
}
struct Parser<'a> {
    input: Peekable<Chars<'a>>,
}
const INVALID: &str = "语法错误，已保留输入";
const UNKNOWN: &str = "无法预览";
type Parsed = Result<Vec<Part>, &'static str>;
impl Parser<'_> {
    fn argument(&mut self, depth: u8) -> Parsed {
        while self.input.peek().is_some_and(|c| c.is_whitespace()) {
            self.input.next();
        }
        self.atom(depth + 1)
    }
    fn atom(&mut self, depth: u8) -> Parsed {
        if depth > 24 {
            return Err(UNKNOWN);
        }
        let c = self.input.next().ok_or(INVALID)?;
        let part = match c {
            '{' => return self.sequence(depth + 1),
            '}' => return Err(INVALID),
            '^' | '_' => Part::Text(script(c, &linear(&self.argument(depth)?))),
            '\\' => {
                let mut key = String::new();
                while self.input.peek().is_some_and(char::is_ascii_alphabetic) {
                    key.push(self.input.next().unwrap());
                }
                match key.as_str() {
                    "" => Part::Text(match self.input.next().ok_or(INVALID)? {
                        ',' | ';' | ':' => ' '.to_string(),
                        '!' => String::new(),
                        '\\' => "\n".to_owned(),
                        c => c.to_string(),
                    }),
                    "frac" | "tfrac" | "dfrac" => {
                        Part::Fraction(self.argument(depth)?, self.argument(depth)?)
                    }
                    "sqrt" => Part::Root(self.argument(depth)?),
                    "text" | "textrm" | "textbf" | "mathrm" | "mathbf" | "mathit" | "mathsf"
                    | "operatorname" | "mbox" => return self.argument(depth),
                    name => Part::Text(symbol(name).ok_or(UNKNOWN)?.to_owned()),
                }
            }
            _ => Part::Text(c.to_string()),
        };
        Ok(vec![part])
    }
    fn sequence(&mut self, depth: u8) -> Parsed {
        let mut parts = Vec::new();
        while let Some(&c) = self.input.peek() {
            if c == '}' {
                if depth == 0 {
                    return Err(INVALID);
                }
                self.input.next();
                return Ok(parts);
            }
            for part in self.atom(depth)? {
                if let (Some(Part::Text(out)), Part::Text(text)) = (parts.last_mut(), &part) {
                    out.push_str(text);
                } else {
                    parts.push(part);
                }
            }
        }
        if depth == 0 { Ok(parts) } else { Err(INVALID) }
    }
}
fn parse(source: &str) -> Parsed {
    if source.is_empty() {
        return Err("没有公式源码，请编辑公式源码");
    }
    if source.chars().count() > 4000 || source.matches('\\').count() > 180 {
        return Err(UNKNOWN);
    }
    Parser {
        input: source.chars().peekable(),
    }
    .sequence(0)
}
fn typeset(parts: &[Part]) -> Div {
    let mut line = div()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(3.))
        .flex_none();
    for part in parts {
        line = line.child(match part {
            Part::Text(s) => div().flex_none().child(s.clone()),
            Part::Root(x) => div()
                .flex()
                .items_center()
                .child("√")
                .child(typeset(x).border_t_1()),
            Part::Fraction(n, d) => div()
                .flex()
                .flex_col()
                .flex_none()
                .child(typeset(n).px_1().border_b_1())
                .child(typeset(d).px_1()),
        });
    }
    line
}
impl Document {
    pub(super) fn formula(
        &self,
        id: usize,
        field: Entity<input::TextInput>,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let text = field.read(cx).query().trim();
        let mut buttons = horizontal().flex_wrap();
        for (key, label, plain) in [
            ("latex", "复制 LaTeX", false),
            ("linear", "复制线性文本", true),
        ] {
            let field = field.clone();
            buttons = buttons.child(button((key, id), label, true).on_click(cx.listener(
                move |this, _, _, cx| {
                    let source = field.read(cx).query();
                    let copy = if plain {
                        parse(source.trim())
                            .map(|p| linear(&p))
                            .unwrap_or_else(|_| source.to_owned())
                    } else {
                        source.to_owned()
                    };
                    if !copy.is_empty() {
                        use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;
                        let previous = unsafe { GetClipboardSequenceNumber() };
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy));
                        this.status = if previous != unsafe { GetClipboardSequenceNumber() } {
                            "已复制".into()
                        } else {
                            "复制失败".into()
                        };
                        cx.notify();
                    }
                },
            )));
        }
        let preview = match parse(text) {
            Ok(parts) => typeset(&parts),
            Err(reason) => div()
                .child(note(reason).text_color(rgb(0xb54729)))
                .child(text.to_owned()),
        };
        let narrow = f32::from(w.viewport_size().width) < 720.;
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
                    .child(div().font_family("Consolas").child(field))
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
                            .overflow_x_scroll()
                            .border_1()
                            .border_color(rgb(LINE))
                            .rounded_sm()
                            .min_h(px(68.))
                            .p_2()
                            .font_family("Cambria Math")
                            .text_size(px(17.))
                            .child(preview),
                    ),
            )
    }
}
