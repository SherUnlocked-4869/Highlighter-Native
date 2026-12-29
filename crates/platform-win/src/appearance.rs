//! Shared by the GPUI windows and both native toolbar processes. Keep colors
//! in 0xRRGGBB until the GDI boundary. Do not mix in annotation COLORREFs.
use std::ptr::null_mut;
use windows_sys::{
    Win32::{
        Foundation::ERROR_SUCCESS,
        Graphics::Gdi::{
            COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_WINDOW, COLOR_WINDOWTEXT,
            GetSysColor,
        },
        System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            WindowsAndMessaging::{SPI_GETHIGHCONTRAST, SystemParametersInfoW},
        },
    },
    core::w,
};

#[derive(Clone, Copy)]
pub struct Appearance {
    pub theme: u32,
    pub accent: u32,
    pub radius: u32,
    pub compact: bool,
}

fn dword(path: *const u16, key: *const u16) -> Option<u32> {
    let mut value = 0u32;
    let mut bytes = 4;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            path,
            key,
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut value as *mut u32).cast(),
            &mut bytes,
        )
    };
    (status == ERROR_SUCCESS && bytes == 4).then_some(value)
}

impl Appearance {
    pub fn load() -> Self {
        let get = |key| dword(crate::PREFERENCES, key);
        Self {
            theme: get(w!("Theme")).unwrap_or(0).min(2),
            accent: get(w!("MainColor")).unwrap_or(0x155fb0) & 0xffffff,
            radius: get(w!("BorderRadius")).unwrap_or(13).min(20),
            compact: get(w!("Compact")).unwrap_or(0) != 0,
        }
    }

    pub fn dark(self, system_dark: impl FnOnce() -> bool) -> bool {
        match self.theme {
            1 => false,
            2 => true,
            _ => system_dark(),
        }
    }
}

pub fn contrast_mode() -> Option<bool> {
    let mut contrast = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    let known = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            (&mut contrast as *mut HIGHCONTRASTW).cast(),
            0,
        )
    };
    (known != 0).then_some(contrast.dwFlags & HCF_HIGHCONTRASTON != 0)
}

pub const fn colorref(rgb: u32) -> u32 {
    rgb.swap_bytes() >> 8
}

#[derive(Clone, Copy)]
pub struct Tones {
    contrast_mode: bool,
    disabled: u32,
    pub canvas: u32,
    pub rail: u32,
    pub surface: u32,
    pub raised: u32,
    pub ink: u32,
    pub secondary: u32,
    pub divider: u32,
    pub outline: u32,
    pub hover: u32,
    pub pressed: u32,
    pub success: u32,
    pub warning: u32,
    pub danger: u32,
    pub danger_soft: u32,
    pub primary: u32,
    pub on_primary: u32,
    pub link: u32,
    pub selected: u32,
    pub selected_ink: u32,
}

impl Tones {
    /// Exercise the system-color path without reading the desktop's palette.
    #[cfg(feature = "ui-test-fixtures")]
    pub fn sample_contrast(dark: bool) -> Self {
        if dark {
            Self::from_system(0x000000, 0xffffff, 0xffff00, 0x000000, 0x999999)
        } else {
            Self::from_system(0xffffff, 0x000000, 0x000080, 0xffffff, 0x606060)
        }
    }

    pub fn system() -> Self {
        let color = |index| colorref(unsafe { GetSysColor(index) });
        Self::from_system(
            color(COLOR_WINDOW),
            color(COLOR_WINDOWTEXT),
            color(COLOR_HIGHLIGHT),
            color(COLOR_HIGHLIGHTTEXT),
            color(COLOR_GRAYTEXT),
        )
    }

    fn from_system(bg: u32, fg: u32, highlight: u32, text: u32, disabled: u32) -> Self {
        Tones {
            contrast_mode: true,
            disabled,
            canvas: bg,
            rail: bg,
            surface: bg,
            raised: bg,
            ink: fg,
            secondary: fg,
            divider: fg,
            outline: fg,
            hover: bg,
            pressed: bg,
            success: fg,
            warning: fg,
            danger: fg,
            danger_soft: bg,
            primary: highlight,
            on_primary: text,
            link: fg,
            selected: highlight,
            selected_ink: text,
        }
    }
}

// Match GPUI's per-channel blend and truncation to 8-bit RGB.
fn blend(bg: u32, fg: u32, alpha: f32) -> u32 {
    let channel = |shift: u32| {
        let component = |c: u32| ((c >> shift) & 255) as f32 / 255.;
        ((component(bg) * (1. - alpha) + component(fg) * alpha) * 255.) as u32
    };
    channel(16) << 16 | channel(8) << 8 | channel(0)
}

fn luminance(color: u32) -> f32 {
    let linear = |channel: u32| {
        let s = (channel & 255) as f32 / 255.;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(color >> 16) + 0.7152 * linear(color >> 8) + 0.0722 * linear(color)
}

fn contrast(a: u32, b: u32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

impl Tones {
    pub const fn high_contrast(self) -> bool {
        self.contrast_mode
    }

    /// Keep native title bars in sync with the palette captured for this
    /// window. In contrast mode Windows owns all non-client colors.
    pub fn dark_caption(self) -> Option<bool> {
        (!self.contrast_mode).then(|| luminance(self.surface) < luminance(self.ink))
    }

    pub fn resolve(dark: bool, accent: u32) -> Self {
        let tone = |light, deep| if dark { deep } else { light };
        let ink = tone(0x20232c, 0xf3f4f8);
        let surface = tone(0xffffff, 0x26282e);
        let primary = accent;
        let on_primary = if contrast(primary, 0xffffff) >= 4.5 {
            0xffffff
        } else {
            0x000000
        };
        let link = if contrast(primary, surface) >= 4.5 {
            primary
        } else {
            ink
        };
        let selected = blend(surface, primary, if dark { 0.24 } else { 0.12 });
        let selected_ink = if contrast(primary, selected) >= 4.5 {
            primary
        } else {
            ink
        };
        let outline = tone(0x808694, 0x888f9d);
        Self {
            contrast_mode: false,
            disabled: outline,
            canvas: tone(0xf6f7fa, 0x1d1f24),
            rail: tone(0xe9edf4, 0x22242a),
            surface,
            raised: tone(0xf2f3f7, 0x2f323b),
            ink,
            secondary: tone(0x5e6576, 0xb6bbc9),
            divider: tone(0xe0e3ea, 0x393c45),
            outline,
            hover: tone(0xe9ecf3, 0x343842),
            pressed: tone(0xdfe4ee, 0x414652),
            success: tone(0x126c48, 0x78deab),
            warning: tone(0x865100, 0xf9c777),
            danger: tone(0xac302c, 0xffa29b),
            danger_soft: tone(0xfdedec, 0x46272b),
            primary,
            on_primary,
            link,
            selected,
            selected_ink,
        }
    }

    pub fn emphasis(self, pressed: bool) -> u32 {
        if self.contrast_mode {
            return self.primary;
        }
        let end = if self.on_primary == 0xffffff {
            0
        } else {
            0xffffff
        };
        blend(self.primary, end, if pressed { 0.22 } else { 0.12 })
    }
}

#[derive(Clone, Copy)]
pub struct ToolbarTheme {
    pub tones: Tones,
    pub radius: i32,
    pub button_radius: i32,
    pub side: i32,
    primary_edge: Option<u32>,
    selected_edge: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Button {
    pub fill: u32,
    pub ink: u32,
    pub edge: u32,
}

impl Default for ToolbarTheme {
    fn default() -> Self {
        Self::new(Tones::resolve(false, 0x155fb0), 13, false)
    }
}

impl ToolbarTheme {
    // Snapshot at activation. No registry or system color queries in paint.
    pub fn load() -> Self {
        let prefs = Appearance::load();
        let tones = if contrast_mode() == Some(true) {
            Tones::system()
        } else {
            let dark = prefs.dark(|| {
                dword(
                    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
                    w!("AppsUseLightTheme"),
                ) == Some(0)
            });
            Tones::resolve(dark, prefs.accent)
        };
        Self::new(tones, prefs.radius, prefs.compact)
    }

    pub fn new(tones: Tones, radius: u32, compact: bool) -> Self {
        let radius = if tones.high_contrast() { 0 } else { radius };
        Self {
            tones,
            radius: radius.min(12) as i32,
            button_radius: radius.min(7) as i32,
            side: if compact { 30 } else { 34 },
            // A near-white accent on white (or black on black) still needs
            // an identifiable primary action and an unambiguous selection.
            primary_edge: (contrast(tones.primary, tones.surface) < 1.5).then_some(tones.outline),
            selected_edge: (contrast(tones.selected, tones.surface) < 1.10).then_some(tones.link),
        }
    }

    pub fn button(
        &self,
        primary: bool,
        selected: bool,
        hover: bool,
        pressed: bool,
        disabled: bool,
    ) -> Button {
        let t = self.tones;
        let (fill, ink, edge) = if disabled {
            (t.surface, t.disabled, None)
        } else if primary {
            let fill = if hover || pressed {
                t.emphasis(pressed)
            } else {
                t.primary
            };
            (
                fill,
                t.on_primary,
                if t.contrast_mode && (hover || pressed) {
                    Some(t.on_primary)
                } else {
                    self.primary_edge
                },
            )
        } else if selected {
            (
                t.selected,
                t.selected_ink,
                if hover || pressed {
                    Some(t.selected_ink)
                } else {
                    self.selected_edge
                },
            )
        } else if t.contrast_mode && (hover || pressed) {
            (t.selected, t.selected_ink, Some(t.ink))
        } else if pressed {
            (t.pressed, t.ink, None)
        } else if hover {
            (t.hover, t.ink, None)
        } else {
            (t.surface, t.ink, None)
        };
        Button {
            fill,
            ink,
            edge: edge.unwrap_or(fill),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialog_captions_follow_explicit_themes_and_defer_to_windows_contrast() {
        for dark in [true, false] {
            assert_eq!(Tones::resolve(dark, 0x88ccff).dark_caption(), Some(dark));
        }
        assert_eq!(Tones::from_system(0, 1, 2, 3, 4).dark_caption(), None);
    }

    #[test]
    fn toolbars_follow_explicit_theme_and_system_fallback() {
        for (theme, system, expected) in [
            (0, true, true),
            (0, false, false),
            (1, true, false),
            (2, false, true),
        ] {
            let prefs = Appearance {
                theme,
                accent: 0x155fb0,
                radius: 13,
                compact: false,
            };
            let dark = prefs.dark(|| {
                assert_eq!(theme, 0);
                system
            });
            assert_eq!(dark, expected);
            let tones = Tones::resolve(dark, prefs.accent);
            let bar = ToolbarTheme::new(tones, prefs.radius, prefs.compact);
            assert_eq!((bar.radius, bar.button_radius, bar.side), (12, 7, 34));
            assert_eq!(
                colorref(bar.button(true, false, false, false, false).fill),
                0xb05f15
            );
            assert_eq!(tones.surface, if dark { 0x26282e } else { 0xffffff });
            assert_eq!(
                bar.button(false, true, false, false, false).fill,
                tones.selected
            );
            assert_eq!(
                bar.button(false, false, true, false, false).fill,
                tones.hover
            );
            assert_eq!(
                bar.button(false, false, true, true, false).fill,
                tones.pressed
            );
            assert_eq!(bar.button(true, true, true, true, true).ink, tones.outline);
        }
    }

    #[test]
    fn custom_colors_keep_labels_readable_and_selection_visible() {
        for dark in [true, false] {
            for accent in [0, 0xffffff, 0x26282e, 0x155fb0, 0x7357bf, 0xf9c777] {
                let t = Tones::resolve(dark, accent);
                let bar = ToolbarTheme::new(t, 0, true);
                assert_eq!((bar.radius, bar.button_radius, bar.side), (0, 0, 30));
                for (primary, selected) in [(false, false), (false, true), (true, false)] {
                    for (hover, press) in [(false, false), (true, false), (true, true)] {
                        let b = bar.button(primary, selected, hover, press, false);
                        assert!(contrast(b.fill, b.ink) >= 4.5);
                        if primary || selected {
                            assert!(b.edge != t.surface || b.fill != t.surface);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn shared_text_and_action_colors_keep_contrast_across_control_states() {
        for dark in [false, true] {
            let tones = Tones::resolve(dark, 0x155fb0);
            for bg in [tones.surface, tones.canvas, tones.rail, tones.raised, tones.hover, tones.pressed] {
                for fg in [tones.ink, tones.secondary, tones.success, tones.warning, tones.danger] {
                    assert!(contrast(fg, bg) >= 4.5, "fg={fg:06x} bg={bg:06x}");
                }
            }
            assert!(contrast(tones.danger, tones.danger_soft) >= 4.5);
            // Expand all #RGB colors plus samples near the black/white transition.
            let samples = (0u32..4096).map(|n| {
                ((n >> 8) * 0x110000) | (((n >> 4) & 15) * 0x1100) | ((n & 15) * 0x11)
            });
            for accent in samples.chain([0x155fb0, 0x7357bf, 0x757575, 0x767676, 0x777777]) {
                let t = Tones::resolve(dark, accent);
                for fill in [t.primary, t.emphasis(false), t.emphasis(true)] {
                    assert!(contrast(fill, t.on_primary) >= 4.5, "accent={accent:06x} fill={fill:06x}");
                }
                assert!(contrast(t.selected, t.selected_ink) >= 4.5, "accent={accent:06x}");
                assert!(contrast(t.surface, t.link) >= 4.5, "accent={accent:06x}");
            }
        }
    }

    #[test]
    fn windows_contrast_colors_override_hover_and_primary_shading() {
        let t = Tones::from_system(0, 0xffffff, 0xffff00, 0x101010, 0x999999);
        let bar = ToolbarTheme::new(t, 6, false);
        assert_eq!((bar.radius, bar.button_radius), (0, 0));
        assert_eq!(bar.button(false, false, false, false, true).ink, 0x999999);
        for b in [
            bar.button(true, false, true, true, false),
            bar.button(false, true, false, false, false),
            bar.button(false, false, true, false, false),
        ] {
            assert_eq!((b.fill, b.ink), (0xffff00, 0x101010));
        }
    }
}
