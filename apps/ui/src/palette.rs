//! The clipboard panel and selection results use the same surface colors.
//! Resolve preferences on activation, never per row or text fragment.
use super::*;
use gpui::{Pixels, Rgba, WindowAppearance};
use highlighter_host::settings::Appearance;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Palette {
    pub background: Rgba,
    pub panel: Rgba,
    pub surface: Rgba,
    pub hover: Rgba,
    pub line: Rgba,
    pub divider: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub danger: Rgba,
    pub positive: Rgba,
    pub primary: Rgba,
    pub on_primary: Rgba,
    pub accent: Rgba,
    pub soft: Rgba,
    pub outline: Rgba,
    pub selection: Rgba,
    pub radius: Pixels,
    pub compact: bool,
}

impl Palette {
    pub(super) fn load(w: &Window) -> Self {
        let settings = Appearance::load();
        home::apply_input_theme(settings, w);
        Self::from_appearance(settings, w)
    }

    pub(super) fn from_appearance(prefs: Appearance, w: &Window) -> Self {
        let dark = match prefs.theme {
            1 => false,
            2 => true,
            _ => matches!(
                w.appearance(),
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
        };
        let tone = |light, deep| rgb(if dark { deep } else { light });
        let text = tone(0x1d1a16, 0xf4efe4);
        let primary = rgb(prefs.accent);
        // A user-picked background shade may be nearly invisible as link
        // text. Pull only its foreground variant towards the theme's ink.
        let brightness = primary.r * 0.299 + primary.g * 0.587 + primary.b * 0.114;
        let mix = if dark {
            (0.72 - brightness) / (0.94 - brightness.min(0.72))
        } else {
            (brightness - 0.37) / (brightness.max(0.37) - 0.10)
        };
        Self {
            background: tone(0xebe5d8, 0x191713),
            panel: tone(0xf7f3ea, 0x24211c),
            surface: tone(0xfbf7ef, 0x2d2923),
            hover: tone(0xfffdf7, 0x38332b),
            line: tone(0xe2d9c9, 0x3a352d),
            divider: tone(0xcfc4b0, 0x453f39),
            text,
            muted: tone(0x453f32, 0xd2cab4),
            danger: tone(0xb8382c, 0xe0736a),
            positive: tone(0x2e7d51, 0x63b98a),
            primary,
            on_primary: rgb(if brightness > 0.54 {
                0x1d1a16
            } else {
                0xffffff
            }),
            accent: primary.blend(text.alpha(mix.clamp(0., 1.))),
            soft: primary.alpha(if dark { 0.14 } else { 0.13 }),
            outline: primary.alpha(if dark { 0.42 } else { 0.40 }),
            selection: tone(0xb6d9ff, 0x365682),
            radius: px(prefs.radius.saturating_sub(3) as f32),
            compact: prefs.compact,
        }
    }
}
