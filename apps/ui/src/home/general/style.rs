//! Native equivalents of a small subset of shared/tokens.css. Parse only
//! when opening the window or committing an edit. Never interpret URLs,
//! scripts, external sheets, geometry, input or window hit-test rules.
use super::*;
use highlighter_host::settings::skin as settings;

pub(super) const NAME: &str = "自定义 CSS";
const SYNTAX: &str = "请使用完整的 CSS 规则，例如 :root { --primary: #1565bf; }";
const UNSUPPORTED: &str = "只支持主界面配色和圆角，请检查选择器与属性";
const COLOR: &str = "颜色请使用 #RGB 或 #RRGGBB";
const RADIUS: &str = "圆角请填写 0px 到 20px 的整数";

#[derive(Clone, Copy, Default)]
pub(super) struct Overrides {
    background: Option<u32>,
    sidebar: Option<u32>,
    surface: Option<u32>,
    line: Option<u32>,
    ink: Option<u32>,
    muted: Option<u32>,
    pub(super) accent: Option<u32>,
    pub(super) radius: Option<u32>,
}

impl Overrides {
    pub(super) fn color(self, code: u32) -> Option<u32> {
        match code {
            0xf7f9fc => self.background,
            0xeef3f9 => self.sidebar,
            0xffffff | 0xfcfdff | 0xfafcfe => self.surface,
            0xdfe5ec | 0xe0e6ee | 0xd8e1eb | 0xd7e1ec | 0xd3dfec | 0xd9e2ee => self.line,
            0x152d47 | 0x20344a => self.ink,
            0x637486 | 0x647487 => self.muted,
            _ => None,
        }
    }

    fn set(&mut self, selector: &str, property: &str, value: &str) -> Result<(), &'static str> {
        let color = || {
            let raw = value.strip_prefix('#').ok_or(COLOR)?;
            if !raw.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(COLOR);
            }
            let n = u32::from_str_radix(raw, 16).map_err(|_| COLOR)?;
            match raw.len() {
                3 => Ok(((n & 0xf00) << 8 | (n & 0xf0) << 4 | n & 0xf) * 17),
                6 => Ok(n),
                _ => Err(COLOR),
            }
        };
        match (selector, property) {
            (":root" | "body", "--bg")
            | ("body" | ".window-shell", "background" | "background-color") => {
                self.background = Some(color()?)
            }
            (".sidebar", "background" | "background-color") => self.sidebar = Some(color()?),
            (":root" | "body", "--surface") | (".card", "background" | "background-color") => {
                self.surface = Some(color()?)
            }
            (":root" | "body", "--line") | (".card", "border-color") => self.line = Some(color()?),
            (":root" | "body", "--ink" | "--text") | ("body" | ".window-shell", "color") => {
                self.ink = Some(color()?)
            }
            (":root" | "body", "--muted" | "--text-dim") => self.muted = Some(color()?),
            (":root" | "body", "--primary") => self.accent = Some(color()?),
            (":root" | "body", "--radius") | (".card", "border-radius") => {
                let n = if value == "0" {
                    "0"
                } else {
                    value.strip_suffix("px").ok_or(RADIUS)?
                };
                self.radius = Some(n.parse().ok().filter(|v: &u32| *v <= 20).ok_or(RADIUS)?);
            }
            _ => return Err(UNSUPPORTED),
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Sheet([Overrides; 2]);
impl Sheet {
    pub(super) fn theme(self, dark: bool) -> Overrides {
        self.0[usize::from(dark)]
    }
    fn parse(text: &str) -> Result<Self, &'static str> {
        if text.len() > settings::MAX_CSS_BYTES {
            return Err("自定义样式最多 16 KiB");
        }
        let mut rules = String::with_capacity(text.len());
        let mut rest = text;
        while let Some((before, comment)) = rest.split_once("/*") {
            rules.push_str(before);
            rules.push(' ');
            rest = comment.split_once("*/").ok_or(SYNTAX)?.1;
        }
        rules.push_str(rest);
        let mut rest = rules.trim();
        let mut sheet = Self::default();
        while !rest.is_empty() {
            let (selector, block) = rest.split_once('{').ok_or(SYNTAX)?;
            let (block, after) = block.split_once('}').ok_or(SYNTAX)?;
            rest = after.trim_start();
            let (selector, themes) = match selector.trim() {
                "body.dark" => ("body", &mut sheet.0[1..]),
                "body:not(.dark)" => ("body", &mut sheet.0[..1]),
                s @ (":root" | "body" | ".window-shell" | ".sidebar" | ".card") => {
                    (s, &mut sheet.0[..])
                }
                _ => return Err(UNSUPPORTED),
            };
            for declaration in block.split(';').map(str::trim).filter(|v| !v.is_empty()) {
                let (key, value) = declaration.split_once(':').ok_or(SYNTAX)?;
                for theme in themes.iter_mut() {
                    theme.set(selector, key.trim(), value.trim())?;
                }
            }
        }
        Ok(sheet)
    }
}

pub(super) struct Style {
    pub(super) field: Entity<input::TextInput>,
    pub(super) sheet: Sheet,
    expanded: bool,
    saved: String,
    error: Option<&'static str>,
}

impl Style {
    #[cfg(all(test, todo_view_tests))]
    pub(super) fn synthetic(w: &mut Window, cx: &mut Context<Home>) -> Self {
        let field = input::field(cx, w, NAME, "", 0, String::new());
        field.update(cx, |field, _| field.multiline(6));
        Self {
            field,
            saved: String::new(), expanded: false, sheet: Sheet::default(), error: None,
        }
    }

    pub(super) fn prepare() -> impl FnOnce(&mut Window, &mut Context<Home>) -> Self {
        let value = settings::css();
        let parsed = value.as_deref().map_err(|e| *e).and_then(Sheet::parse);
        let saved = value.unwrap_or_default();
        move |w, cx| {
            let field = input::field(
                cx,
                w,
                NAME,
                ":root { --primary: #1565bf; }",
                0,
                saved.clone(),
            );
            field.update(cx, |field, _| field.multiline(6));
            cx.on_blur(&field.focus_handle(cx), w, |home, _, cx| {
                home.save_custom_style(cx);
            })
            .detach();
            Self {
                field,
                saved,
                expanded: false,
                sheet: parsed.unwrap_or_default(),
                error: parsed.err(),
            }
        }
    }

    fn save(&mut self, text: &str) -> Result<(), &'static str> {
        let sheet = Sheet::parse(text)?;
        if !settings::set_css(text) {
            return Err("无法保存自定义样式");
        }
        self.saved = text.to_owned();
        self.sheet = sheet;
        Ok(())
    }
}

impl Home {
    pub(in crate::home) fn expand_css(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.general.style.expanded = true;
        w.focus(&self.general.style.field.focus_handle(cx), cx);
        cx.notify();
    }

    fn save_custom_style(&mut self, cx: &mut Context<Self>) {
        let editor = &mut self.general.style;
        let field = editor.field.read(cx);
        if field.composing() || (editor.error.is_none() && field.query() == editor.saved) {
            return;
        }
        editor.error = editor.save(field.query()).err();
        input::notify_after_edit(cx);
    }

    pub(super) fn style_row(&self, cx: &Context<Self>) -> Div {
        let editor = &self.general.style;
        let required = advanced_visible(
            false,
            &editor.saved,
            editor.field.read(cx).query(),
            editor.error.is_some(),
        );
        if !editor.expanded && !required {
            return self.spot(
                NAME,
                div().child(
                    disclosure("expand-style", "高级 · 自定义 CSS", false)
                        .on_click(cx.listener(|home, _, w, cx| home.expand_css(w, cx))),
                ),
            );
        }
        let help = "主界面支持 :root、body、body.dark 的 --bg、--surface、--line、--ink、--muted、--primary 和 --radius。颜色用十六进制，圆角用 px。";
        self.spot(NAME, row())
            .items_start()
            .py(px(14.))
            .child(
                label(NAME, help)
                    .when(!required, |d| {
                        d.child(
                            disclosure("collapse-style", "收起高级选项", true)
                                .mt(px(8.))
                                .on_click(cx.listener(|home, _, _, cx| {
                                    home.general.style.expanded = false;
                                    cx.notify();
                                })),
                        )
                    })
                    .when_some(editor.error, |d, message| {
                        d.child(note(message).text_color(rgb(0xb42318)))
                    })
                    .child(
                        control("clear-style", "清除样式", false)
                            .tab_index(0)
                            .mt(px(8.))
                            .on_click(cx.listener(|home, _, w, cx| {
                                let editor = &mut home.general.style;
                                editor
                                    .field
                                    .update(cx, |field, cx| field.replace_all("", w, cx));
                                home.save_custom_style(cx);
                            })),
                    ),
            )
            .child(
                div()
                    .min_w_0()
                    .w(gpui::relative(0.53))
                    .rounded(edge(6.))
                    .border_1()
                    .border_color(rgb(if editor.error.is_some() {
                        0xc95753
                    } else {
                        0xd3dfec
                    }))
                    .bg(rgb(0xffffff))
                    .overflow_hidden()
                    .child(editor.field.clone()),
            )
    }
}
