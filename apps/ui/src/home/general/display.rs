//! Live, non-destructive samples of the window chrome. Theme and color still
//! go through the same per-user appearance settings as the native picker.
use super::*;

const SWATCHES: [u32; 7] = [0x155fb0, 0x007e80, 0x23834c, 0x7357bf, 0xbb417c, 0xc7552b, 0xb57906];

fn miniature(index: usize, accent: gpui::Rgba) -> Div {
    let dark = index == 2;
    let split = index == 0;
    let rail = gpui::rgb(if dark || split { 0x303444 } else { 0xe3eaf6 });
    let body = gpui::rgb(if dark { 0x23252c } else { 0xf9fafc });
    let line = gpui::rgb(if dark { 0x464958 } else { 0xd7ddeb });
    let mut side = div().h_full().w(px(31.)).bg(rail).flex().flex_col().p(px(5.)).gap(px(4.));
    for n in 0..3 {
        side = side.child(div().w_full().h(px(if n == 0 { 6. } else { 3. })).rounded_full()
            .bg(if n == 0 { accent } else { gpui::rgb(if dark || split { 0x687080 } else { 0xc2cde0 }) }));
    }
    let mut fields = div().flex().flex_col().flex_1().px(px(7.)).gap(px(5.))
        .child(div().w(px(22.)).h(px(4.)).rounded_full().bg(line));
    for n in 0..2 {
        fields = fields.child(div().w_full().flex().items_center().justify_between()
            .child(div().w(px(14.)).h(px(3.)).rounded_full().bg(line))
            .child(div().w(px(13.)).h(px(6.)).p(px(1.)).flex().rounded_full()
                .when(n == 0, |d| d.justify_end()).bg(if n == 0 { accent } else { line })
                .child(div().size(px(4.)).rounded_full().bg(gpui::rgb(0xffffff)))));
    }
    div().w_full().h(px(48.)).rounded(edge(6.)).overflow_hidden()
        .flex().items_center().bg(body).border_1().border_color(rgb(0xdfe5ec))
        .child(side).child(fields)
}

impl Home {
    fn theme_samples(&self, cx: &Context<Self>) -> Div {
        let appearance = self.general.appearance;
        let mut samples = div().flex().items_center().flex_wrap().gap(px(10.));
        for (index, name) in THEMES.into_iter().enumerate() {
            let selected = appearance.theme as usize == index;
            let pointer = ("theme", index);
            let preview = miniature(index, gpui::rgb(appearance.accent));
            let tile = div().id(("theme-sample", index)).role(Role::Button)
                .aria_label(tr(name)).aria_toggled(if selected { Toggled::True } else { Toggled::False })
                .tab_index(0).cursor_pointer().w(px(110.)).p(px(6.)).rounded(edge(9.))
                .border_2().border_color(if selected { field_focus_color() } else { rgb(0xe0e6ee) })
                .bg(rgb(0xffffff)).hover(|d| d.bg(rgb(0xf2f6fb)))
                .focus_visible(|d| d.border_color(rgb(0x152d47)))
                .child(motion::lift(preview, self.pointed == Some(pointer), 2.5))
                .child(div().flex().items_center().justify_center().pt(px(5.)).gap(px(4.))
                    .text_size(px(12.)).child(tr(name))
                    .when(selected, |d| d.child(icon("\u{e73e}").text_size(px(11.)).text_color(field_focus_color()))))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if Appearance::set_theme(index as u32) {
                        this.general.appearance.theme = index as u32;
                        this.message = None;
                    } else {
                        this.message = Some("无法保存主题");
                    }
                    cx.notify();
                }));
            samples = samples.child(self.track_pointer(tile, pointer, cx));
        }
        samples
    }

    fn apply_swatch(&mut self, color: u32, cx: &mut Context<Self>) {
        if Appearance::set_accent(color) {
            self.general.appearance.accent = color;
            self.message = None;
        } else {
            self.message = Some("无法保存主色");
        }
        cx.notify();
    }

    fn swatches(&self, cx: &Context<Self>) -> Div {
        let color = self.general.appearance.accent;
        let mut row = div().flex().items_center().flex_wrap().gap(px(5.));
        for (index, value) in SWATCHES.into_iter().enumerate() {
            let selected = color == value;
            let pointer = ("accent", index);
            let ink = gpui::rgb(value);
            let swatch = div().id(("accent", index)).role(Role::Button).tab_index(0)
                .aria_label(format!("{} #{value:06X}", tr("主色")))
                .aria_toggled(if selected { Toggled::True } else { Toggled::False })
                .size(px(32.)).flex().items_center().justify_center().rounded_full().cursor_pointer()
                .border_2().border_color(if selected { rgb(0x152d47) } else { gpui::transparent_black() })
                .focus_visible(|d| d.border_color(field_focus_color()))
                .child(motion::lift(div().size(px(23.)).rounded_full().bg(ink)
                    .flex().items_center().justify_center()
                    .when(selected, |d| d.child(icon("\u{e73e}").text_size(px(12.))
                        .text_color(gpui::rgb(Tones::resolve(false, value).on_primary)))),
                    self.pointed == Some(pointer), 2.))
                .on_click(cx.listener(move |this, _, _, cx| this.apply_swatch(value, cx)));
            row = row.child(self.track_pointer(swatch, pointer, cx));
        }
        row.child(div().id("main-color").role(Role::Button).tab_index(0)
            .aria_label(format!("{} #{color:06X}", tr("选择主色")))
            .flex().items_center().gap(px(6.)).ml(px(4.)).px(px(8.)).h(px(30.))
            .cursor_pointer().rounded(edge(7.)).border_1().border_color(rgb(0xd8e1eb))
            .hover(|d| d.bg(rgb(0xe3edf7))).focus_visible(|d| d.border_color(field_focus_color()))
            .child(div().size(px(13.)).rounded_full().bg(gpui::rgb(color)))
            .child(div().font_family("Cascadia Mono").text_size(px(11.)).child(format!("#{color:06X}")))
            .on_click(cx.listener(move |this, _, w, cx| {
                if let Some(value) = handle(w).and_then(|owner| prefs::pick_accent(owner, color)) {
                    this.apply_swatch(value, cx);
                }
            })))
    }

    pub(super) fn display_settings(&self, cx: &Context<Self>) -> Div {
        let a = self.general.appearance;
        let line = |name: &'static str, hint: &'static str, glyph: &'static str, last| {
            self.spot(name, toolbar::entry(last).flex_wrap().gap(px(10.))
                .child(icon(glyph).text_size(px(17.)))
                .child(label(name, hint).min_w(px(145.))))
        };
        toolbar::group()
            .child(line("主题", "跟随系统、浅色或深色", "\u{e7f4}", false)
                .py(px(14.)).child(self.theme_samples(cx)))
            .child(line("主色", "按钮、选中状态和截图框颜色", "\u{e790}", false)
                .py(px(12.)).child(self.swatches(cx)))
            .child(line("圆角", "", "\u{e739}", false)
                .child(note(a.radius.to_string())).child(self.style_slider(Slider::Radius, cx)))
            .child(line("紧凑布局", "", "\u{e8fd}", true)
                .child(switch("紧凑布局", "紧凑布局", a.compact)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.preference(OptionId::Compact, !a.compact, w, cx)
                    }))))
    }
}
