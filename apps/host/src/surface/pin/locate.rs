//! Temporary identification in the tray menu. Only the presentation DC is touched.
use super::*;

pub(crate) const FIRST: usize = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Target {
    id: u64,
    window: HWND,
}

impl Target {
    fn matches(self, window: HWND, id: u64, through: bool, hidden: bool) -> bool {
        self.window == window && self.id == id && id != 0 && through && !hidden
    }

    fn visible(self) -> bool {
        CANVASES.with_borrow(|all| {
            all.get(&self.window).is_some_and(|c| {
                self.matches(
                    self.window,
                    c.editor.pin.id,
                    c.pinned && c.pass == Mode::Through,
                    c.editor.pin.batch_hidden,
                )
            })
        }) && unsafe { IsWindowVisible(self.window) != 0 }
    }

    fn repaint(self) {
        if self.visible() {
            // Never hold a menu or canvas borrow while delivering WM_PAINT.
            unsafe {
                InvalidateRect(self.window, null_mut(), 0);
                UpdateWindow(self.window);
            }
        }
    }
}

struct Menu {
    // WM_MENUSELECT reports the actual menu containing the leaf command.
    owner: HMENU,
    rows: Vec<Target>,
    selected: Option<Target>,
}

impl Menu {
    fn target(&self, menu: HMENU, command: usize, flags: u32) -> Option<Target> {
        if self.owner != menu || flags & (MF_POPUP | MF_SEPARATOR | MF_DISABLED | MF_GRAYED) != 0 {
            return None;
        }
        self.rows.get(command.checked_sub(FIRST)?).copied()
    }

    fn select(&mut self, next: Option<Target>) -> Option<(Option<Target>, Option<Target>)> {
        if self.selected == next {
            return None;
        }
        Some((std::mem::replace(&mut self.selected, next), next))
    }
}

thread_local! {
    static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
}

pub(crate) fn begin(owner: HMENU, pins: &[(u64, HWND, i32, i32)]) {
    end();
    if pins.is_empty() {
        return;
    }
    let rows = pins
        .iter()
        .map(|&(id, window, _, _)| Target { id, window })
        .collect();
    MENU.set(Some(Menu {
        owner,
        rows,
        selected: None,
    }));
}

pub(crate) fn select(wp: usize, lp: isize) {
    let next = MENU
        .with_borrow(|menu| {
            menu.as_ref()?
                .target(lp as HMENU, wp & 0xffff, (wp >> 16) as u32)
        })
        .filter(|target| target.visible());
    let change = MENU.with_borrow_mut(|menu| menu.as_mut()?.select(next));
    if let Some((old, new)) = change {
        for target in old.into_iter().chain(new) {
            target.repaint();
        }
    }
}

pub(crate) fn end() {
    if let Some(previous) = MENU.take().and_then(|m| m.selected) {
        previous.repaint();
    }
}

pub(in crate::surface) fn detach(window: HWND, destroying: bool) {
    let old = MENU.with_borrow_mut(|menu| {
        let current = &mut menu.as_mut()?.selected;
        if current.as_ref()?.window != window {
            return None;
        }
        current.take()
    });
    if let Some(old) = old.filter(|_| !destroying) {
        old.repaint();
    }
}

pub(in crate::surface) fn paint(window: HWND, dc: HDC, c: &Canvas) {
    let id = c.editor.pin.id;
    let active = MENU.with_borrow(|m| m.as_ref().and_then(|menu| menu.selected));
    if !active.is_some_and(|t| {
        t.matches(
            window,
            id,
            c.pinned && c.pass == Mode::Through,
            c.editor.pin.batch_hidden,
        )
    }) {
        return;
    }
    let (w, h) = (c.screen.w, c.screen.h);
    unsafe {
        let saved = SaveDC(dc);
        if saved == 0 {
            return;
        }
        let brush = GetStockObject(DC_BRUSH);
        let mut r = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        // White keyline plus a blue frame works on both light and dark crops.
        for color in [0xffffff, 0xdb6415, 0xdb6415, 0xdb6415, 0xffffff] {
            if r.left >= r.right || r.top >= r.bottom {
                break;
            }
            SetDCBrushColor(dc, color);
            FrameRect(dc, &r, brush);
            InflateRect(&mut r, -1, -1);
        }
        if w >= 28 && h >= 24 {
            dib::select_caption_font(dc);
            let mut label = wide(&format!("#{id}"));
            let mut chip = RECT::default();
            DrawTextW(
                dc,
                label.as_mut_ptr(),
                -1,
                &mut chip,
                DT_CALCRECT | DT_SINGLELINE,
            );
            chip.right = (chip.right + 20).min(w);
            chip.bottom = (chip.bottom + 10).min(h);
            SetDCBrushColor(dc, 0xa54c09);
            FillRect(dc, &chip, brush);
            SetBkMode(dc, TRANSPARENT as _);
            SetTextColor(dc, 0xffffff);
            DrawTextW(
                dc,
                label.as_mut_ptr(),
                -1,
                &mut chip,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }
        RestoreDC(dc, saved);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_tracks_exact_row_for_keyboard_and_mouse_even_with_equal_sizes() {
        let root = 1usize as HMENU;
        let a = Target {
            id: 7,
            window: 2usize as HWND,
        };
        let b = Target {
            id: 11,
            window: 3usize as HWND,
        };
        let mut menu = Menu {
            owner: root,
            rows: vec![a, b],
            selected: None,
        };
        assert_eq!(menu.target(root, FIRST, 0), Some(a));
        assert_eq!(menu.target(root, FIRST + 1, MF_MOUSESELECT), Some(b));
        assert_eq!(menu.select(Some(a)), Some((None, Some(a))));
        assert_eq!(menu.select(Some(a)), None);
        assert_eq!(menu.select(Some(b)), Some((Some(a), Some(b))));
        for flags in [MF_POPUP, MF_DISABLED, MF_SEPARATOR, MF_GRAYED] {
            assert!(menu.target(root, FIRST, flags).is_none());
        }
        assert!(menu.target(null_mut(), FIRST, 0xffff).is_none());
        assert!(menu.target(8usize as HMENU, FIRST, 0).is_none());
        assert!(menu.target(root, FIRST - 1, 0).is_none());
        assert!(menu.target(root, FIRST + 2, 0).is_none());
        menu.owner = 8usize as HMENU;
        assert!(menu.target(root, FIRST, 0).is_none());
        assert_eq!(menu.target(menu.owner, FIRST + 1, 0), Some(b));
        assert!(menu.target(menu.owner, FIRST, MF_POPUP).is_none());
        assert_eq!(menu.select(None), Some((Some(b), None)));
    }

    #[test]
    fn highlight_changes_only_presentation_pixels() {
        let bounds = Area {
            x: 0,
            y: 0,
            w: 220,
            h: 90,
        };
        let mut c = Canvas::allocate_dib(bounds, BitmapSource::Fill(187)).unwrap();
        let display = Canvas::allocate_dib(bounds, BitmapSource::Fill(187)).unwrap();
        c.pinned = true;
        c.pass = Mode::Through;
        c.selection = bounds;
        c.editor.pin.id = 12;
        let before = Snapshot::finished(&c).unwrap();
        let ocr = Snapshot::recognition(&c).unwrap();
        let target = Target {
            id: 12,
            window: 1usize as HWND,
        };
        MENU.set(Some(Menu {
            owner: null_mut(),
            selected: Some(target),
            rows: vec![target],
        }));
        let initial = unsafe { GetPixel(display.dc, 100, 2) };
        paint(target.window, display.dc, &c);
        assert_ne!(initial, unsafe { GetPixel(display.dc, 100, 2) });
        assert_eq!(Snapshot::finished(&c).unwrap().frame(), before.frame());
        assert_eq!(Snapshot::recognition(&c).unwrap().frame(), ocr.frame());
        detach(target.window, true);
        assert!(MENU.take().unwrap().selected.is_none());
    }

    #[test]
    fn stale_hidden_recovered_or_recycled_windows_are_not_marked() {
        let old = Target {
            id: 3,
            window: 1usize as HWND,
        };
        assert!(old.matches(old.window, 3, true, false));
        assert!(!old.matches(old.window, 4, true, false));
        assert!(!old.matches(2usize as HWND, 3, true, false));
        assert!(!old.matches(old.window, 3, true, true));
        assert!(!old.matches(old.window, 3, false, false));
    }
}
