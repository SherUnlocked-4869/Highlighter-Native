//! Cache Windows high-contrast colors until the next preference change.
pub(crate) use platform_win::appearance::Tones;
use std::cell::Cell;

thread_local! {
    static SYSTEM: Cell<Option<Tones>> = const { Cell::new(None) };
}

pub(crate) fn high_contrast() -> bool {
    SYSTEM.get().is_some()
}

pub(crate) fn use_system_colors(active: bool) {
    SYSTEM.set(active.then(Tones::system));
}

#[cfg(all(test, todo_view_tests))]
pub(crate) fn with_sample_colors<T>(colors: Option<Tones>, run: impl FnOnce() -> T) -> T {
    struct Restore(Option<Tones>);
    impl Drop for Restore {
        fn drop(&mut self) { SYSTEM.set(self.0); }
    }
    let _restore = Restore(SYSTEM.replace(colors));
    run()
}

pub(crate) fn resolve(dark: bool, accent: u32) -> Tones {
    SYSTEM.get().unwrap_or_else(|| Tones::resolve(dark, accent))
}

#[test]
fn native_tints_match_gpui_blending() {
    use gpui::rgb;
    for dark in [false, true] {
        for accent in [0, 0x155fb0, 0x7357bf, 0xf9c777, 0xffffff] {
            let t = Tones::resolve(dark, accent);
            let selected = rgb(t.surface).blend(rgb(accent).alpha(if dark { 0.24 } else { 0.12 }));
            assert_eq!(t.selected, u32::from(selected) >> 8);
            for pressed in [false, true] {
                let end = if t.on_primary == 0xffffff {
                    0
                } else {
                    0xffffff
                };
                let fill = rgb(accent).blend(rgb(end).alpha(if pressed { 0.22 } else { 0.12 }));
                assert_eq!(t.emphasis(pressed), u32::from(fill) >> 8);
            }
        }
    }
}
