//! Shared submit, revert and inline feedback for the screenshot settings.
use super::*;
#[cfg(all(test, todo_view_tests))]
mod fixture;

#[derive(Clone, Copy)]
pub(super) enum Key {
    Mask,
    Template,
    Watermark,
    Opacity,
    HistoryLimit,
}

const KEYS: [Key; 5] = [
    Key::Mask,
    Key::Template,
    Key::Watermark,
    Key::Opacity,
    Key::HistoryLimit,
];
const OPACITY_ERROR: &str = "水印不透明度请输入 0 到 100 之间的整数";
const LIMIT_ERROR: &str = "请输入 10 到 1000 之间的整数";

impl Key {
    fn labels(self) -> (&'static str, &'static str) {
        match self {
            Self::Mask => ("截图选区遮罩", "rgba(0,0,0,.46)"),
            Self::Template => ("文件命名模板", "Highlighter_{date}_{time}"),
            Self::Watermark => ("水印文字", "输入水印文字"),
            Self::Opacity => ("水印不透明度", "0–100"),
            Self::HistoryLimit => ("历史数量上限", "10–1000"),
        }
    }

    fn edit(self, text: &str) -> Result<Edit<'_>, &'static str> {
        let text = text.trim();
        Ok(match self {
            Self::Mask => Edit::Mask(text),
            Self::Template => Edit::Template(text),
            Self::Watermark => Edit::Watermark(text),
            Self::Opacity => Edit::Opacity(
                text.parse::<u8>()
                    .ok()
                    .filter(|&n| n <= 100)
                    .ok_or(OPACITY_ERROR)?,
            ),
            Self::HistoryLimit => Edit::HistoryLimit(
                text.parse::<u32>()
                    .ok()
                    .filter(|n| (10..=1000).contains(n))
                    .ok_or(LIMIT_ERROR)?,
            ),
        })
    }
}

#[derive(Clone, Copy)]
enum Edit<'a> {
    Mask(&'a str),
    Template(&'a str),
    Watermark(&'a str),
    Opacity(u8),
    HistoryLimit(u32),
}

impl Edit<'_> {
    fn text(self) -> String {
        match self {
            Self::Opacity(n) => n.to_string(),
            Self::HistoryLimit(n) => n.to_string(),
            Self::Mask(s) | Self::Template(s) | Self::Watermark(s) => s.to_owned(),
        }
    }
}

fn save(edit: Edit<'_>) -> Result<(), &'static str> {
    match edit {
        Edit::Mask(text) => prefs::mask::save(text),
        Edit::Template(text) => prefs::output::set_template(text),
        Edit::Watermark(content) => {
            let mut mark = Watermark::read();
            mark.content = content.to_owned();
            mark.save()
        }
        Edit::Opacity(opacity) => {
            let mut mark = Watermark::read();
            mark.opacity = opacity;
            mark.save()
        }
        Edit::HistoryLimit(n) => gallery::set_limit(n)
            .then_some(())
            .ok_or("无法保存历史数量上限"),
    }
}

struct Field {
    input: Entity<input::TextInput>,
    saved: String,
    error: Option<&'static str>,
}

pub(super) struct Editors {
    rows: [Field; KEYS.len()],
    store: fn(Edit<'_>) -> Result<(), &'static str>,
}

impl Editors {
    pub(super) fn new(
        w: &mut Window,
        cx: &mut Context<Home>,
        values: [String; KEYS.len()],
    ) -> Self {
        let rows = KEYS.map(|key| {
            let (name, hint) = key.labels();
            let index = key as usize;
            let input = input::field(cx, w, name, hint, 0, values[index].clone());
            input.update(cx, |f, _| f.compact = true);
            cx.on_blur(&input.focus_handle(cx), w, move |home, w, cx| {
                home.commit_capture_field(key, w, cx);
            })
            .detach();
            if matches!(key, Key::Opacity | Key::HistoryLimit) {
                cx.observe(&input, move |home, field, cx| {
                    let row = &mut home.capture_form.fields.rows[index];
                    if matches!(row.error, Some(OPACITY_ERROR | LIMIT_ERROR))
                        && !field.read(cx).composing()
                        && key.edit(field.read(cx).query()).is_ok()
                    {
                        row.error = None;
                        cx.notify();
                    }
                })
                .detach();
            }
            Field {
                input,
                saved: values[index].clone(),
                error: None,
            }
        });
        Self { rows, store: save }
    }

    #[cfg(all(test, todo_view_tests))]
    pub(super) fn synthetic(w: &mut Window, cx: &mut Context<Home>) -> Self {
        let mut editors = Self::new(
            w,
            cx,
            ["rgba(0,0,0,.46)", "", "", "80", "100"].map(str::to_owned),
        );
        editors.store = |_| panic!("unexpected capture settings write");
        editors
    }

    pub(super) fn input_for(&self, label: &str) -> Option<&Entity<input::TextInput>> {
        KEYS.into_iter()
            .find(|key| key.labels().0 == label)
            .map(|key| &self.rows[key as usize].input)
    }
}

impl Home {
    fn commit_capture_field(&mut self, key: Key, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let editors = &mut self.capture_form.fields;
        let row = &mut editors.rows[key as usize];
        let input = row.input.read(cx);
        if input.composing() {
            return false;
        }
        if input.query() == row.saved && row.error.is_none() {
            return true;
        }
        let result = key.edit(input.query()).and_then(|edit| {
            let normalized = edit.text();
            if normalized == row.saved {
                return Ok(false);
            }
            (editors.store)(edit)?;
            row.saved = normalized;
            Ok(true)
        });
        row.error = result.err();
        if row.error.is_some() {
            self.receipt.clear();
        } else {
            if result == Ok(true) {
                self.receipt.confirm(
                    match key {
                        Key::HistoryLimit => "历史数量上限已保存，下次记录截图时生效",
                        _ => "已保存，下一次截图生效",
                    },
                    cx,
                );
            }
            input::sync_text(&row.input, &row.saved, w, cx);
        }
        input::notify_after_edit(cx);
        row.error.is_none()
    }

    pub(super) fn capture_field(&self, key: Key, detail: &'static str, cx: &Context<Self>) -> Div {
        let (name, _) = key.labels();
        let row = &self.capture_form.fields.rows[key as usize];
        let narrow = matches!(key, Key::Opacity | Key::HistoryLimit);
        let t = general::colors();
        let editor = div()
            .debug_selector(move || format!("capture-input-{name}"))
            .min_w_0()
            .px_2()
            .rounded(general::edge(6.))
            .border_1()
            .border_color(gpui::rgb(if row.error.is_some() {
                t.danger
            } else {
                t.divider
            }))
            .bg(rgb(0xffffff))
            .when(narrow, |v| v.w(px(108.)).flex_none())
            .when(!narrow, |v| v.w(gpui::relative(0.45)))
            .capture_key_down(cx.listener(move |home, event: &KeyDownEvent, w, cx| {
                let row = &mut home.capture_form.fields.rows[key as usize];
                if row.input.read(cx).composing() {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "escape" => {
                        row.error = None;
                        input::sync_text(&row.input, &row.saved, w, cx);
                        w.focus(&home.focus, cx);
                        cx.notify();
                    }
                    "enter" => {
                        if home.commit_capture_field(key, w, cx) {
                            w.focus(&home.focus, cx);
                        }
                    }
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(row.input.clone());
        self.spot(name, entry(false))
            .child(
                general::label(name, "").child(
                    note(row.error.unwrap_or(detail))
                        .id(("capture-field-hint", key as usize))
                        .when(row.error.is_some(), |d| {
                            d.role(Role::Alert)
                                .debug_selector(move || name.into())
                                .text_color(gpui::rgb(t.danger))
                        }),
                ),
            )
            .child(editor)
    }
}
