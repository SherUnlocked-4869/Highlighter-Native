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
        let t = crate::tones::Tones::resolve(dark, prefs.accent);
        Self {
            background: rgb(t.canvas),
            panel: rgb(t.rail),
            surface: rgb(t.surface),
            hover: rgb(t.hover),
            line: rgb(t.divider),
            divider: rgb(t.divider),
            text: rgb(t.ink),
            muted: rgb(t.secondary),
            danger: rgb(t.danger),
            positive: rgb(t.success),
            primary: rgb(t.primary),
            on_primary: rgb(t.on_primary),
            accent: rgb(t.link),
            soft: rgb(t.selected),
            outline: rgb(t.outline),
            selection: rgb(t.selected),
            radius: px(prefs.radius.saturating_sub(3) as f32),
            compact: prefs.compact,
        }
    }
}
