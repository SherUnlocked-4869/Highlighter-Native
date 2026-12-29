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
    pub primary_hover: Rgba,
    pub primary_pressed: Rgba,
    pub on_primary: Rgba,
    pub accent: Rgba,
    pub soft: Rgba,
    pub on_soft: Rgba,
    pub pressed: Rgba,
    pub outline: Rgba,
    pub selection: Rgba,
    pub radius: Pixels,
    pub compact: bool,
}

// Every utility process owns one theme snapshot. Refresh at activation and
// Windows preference changes rather than reading the registry during paint.
thread_local! {
    static CURRENT: std::cell::Cell<Option<Palette>> = const { std::cell::Cell::new(None) };
}

pub(super) fn invalidate() { CURRENT.set(None); }

impl Palette {
    #[cfg(all(test, todo_view_tests))]
    pub(super) fn preview(settings: Appearance, w: &Window) {
        home::apply_input_theme(settings, w);
        CURRENT.set(Some(Self::from_appearance(settings, w)));
    }

    pub(super) fn current(w: &Window) -> Self {
        CURRENT.get().unwrap_or_else(|| Self::load(w))
    }

    pub(super) fn load(w: &Window) -> Self {
        #[cfg(not(all(test, todo_view_tests)))]
        let settings = Appearance::load();
        #[cfg(all(test, todo_view_tests))]
        let settings = Appearance {
            theme: 1,
            accent: 0x155fb0,
            radius: 13,
            compact: false,
        };
        home::apply_input_theme(settings, w);
        let palette = Self::from_appearance(settings, w);
        CURRENT.set(Some(palette));
        palette
    }

    pub(super) fn from_appearance(prefs: Appearance, w: &Window) -> Self {
        let dark = prefs.dark(|| matches!(
            w.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ));
        let t = crate::tones::resolve(dark, prefs.accent);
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
            primary_hover: rgb(t.emphasis(false)),
            primary_pressed: rgb(t.emphasis(true)),
            on_primary: rgb(t.on_primary),
            accent: rgb(t.link),
            soft: rgb(t.selected),
            on_soft: rgb(t.selected_ink),
            pressed: rgb(t.pressed),
            outline: rgb(t.outline),
            selection: rgb(t.selected),
            radius: px(prefs.radius.saturating_sub(3) as f32),
            compact: prefs.compact,
        }
    }
}
