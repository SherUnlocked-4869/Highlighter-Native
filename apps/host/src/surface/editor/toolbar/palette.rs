//! A temporary color draft. Only a swatch or explicit confirmation sends
//! Action::Color, so a drag creates no history entries or preference writes.
use super::*;
mod paint;
mod spectrum;
#[cfg(test)]
mod tests;
use spectrum::{Hsv, Spectrum};

const W: i32 = 245;
const H: i32 = 257;
const COLS: usize = 8;
// Keep the original seven choices. Write the palette as RGB, then convert
// to the editor's COLORREF order once, just like a user-supplied hex code.
const RGB: [u32; 16] = [
    0xff3b30, 0xff9500, 0xffcc00, 0x34c759, 0x00b8b0, 0x1687ff, 0x8955ed, 0xff2d76, 0xff8d83,
    0xffdf94, 0xb1ef94, 0x77e4ed, 0x4160bc, 0x909398, 0x111111, 0xffffff,
];

fn swatch(i: usize) -> u32 {
    RGB[i].swap_bytes() >> 8
}

fn parse_hex(value: &str) -> Option<u32> {
    let value = value.strip_prefix('#').unwrap_or(value);
    if value.len() != 6 || !value.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some(u32::from_str_radix(value, 16).ok()?.swap_bytes() >> 8)
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Swatch(usize),
    Field,
    Hue,
    Hex,
    Apply,
}

#[derive(Clone, Copy)]
struct Layout(Area);

impl Layout {
    fn new(c: &Canvas, bar: Area, anchor: RECT) -> Self {
        let screen = c.screen;
        let dpi = c.editor.strip_dpi;
        // Use the roomier side on short displays. Keep at least a 1x
        // target when possible, even if it has to overlap a wrapped bar.
        let room = bar.y.max(screen.h - bar.y - bar.h) - 6;
        let w = ((W * dpi.clamp(96, 480) + 48) / 96)
            .min((room * W / (H + 6)).max(W))
            .min(screen.w - 12)
            .min((screen.h - 12) * W / H)
            .max(1);
        let h = (H * w + W / 2) / W;
        let gap = (6 * w / W).max(3);
        let x = ((anchor.left + anchor.right - w) / 2).clamp(6, (screen.w - w - 6).max(6));
        let below = bar.y + bar.h + gap;
        let above = bar.y - h - gap;
        let y = if above >= 6 && bar.y + bar.h <= c.image_view().y {
            above
        } else if below + h <= screen.h - 6 {
            below
        } else if above >= 6 || bar.y > screen.h - bar.y - bar.h {
            above.max(6)
        } else {
            (screen.h - h - 6).max(6)
        };
        Self(Area { x, y, w, h })
    }

    fn px(self, v: i32) -> i32 {
        (v * self.0.w + W / 2) / W
    }

    fn rect(self, x: i32, y: i32, w: i32, h: i32) -> RECT {
        RECT {
            left: self.0.x + self.px(x),
            top: self.0.y + self.px(y),
            right: self.0.x + self.px(x + w),
            bottom: self.0.y + self.px(y + h),
        }
    }

    fn target(self, hit: Hit) -> RECT {
        match hit {
            Hit::Swatch(i) => self.rect(
                11 + (i % COLS) as i32 * 28,
                9 + (i / COLS) as i32 * 28,
                27,
                27,
            ),
            Hit::Field => self.rect(12, 74, spectrum::WIDTH, spectrum::HEIGHT),
            Hit::Hue => self.rect(12, 188, spectrum::WIDTH, 22),
            Hit::Hex => self.rect(49, 217, 104, 28),
            Hit::Apply => self.rect(161, 217, 72, 28),
        }
    }

    fn hit(self, (x, y): Pt) -> Option<Hit> {
        let contains = |r: RECT| (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y);
        if !contains(self.rect(0, 0, W, H)) {
            return None;
        }
        [Hit::Field, Hit::Hue, Hit::Hex, Hit::Apply]
            .into_iter()
            .chain((0..RGB.len()).map(Hit::Swatch))
            .find(|&h| contains(self.target(h)))
    }
}

pub(in crate::surface) struct Panel {
    layout: Layout,
    hsv: Hsv,
    spectrum: Spectrum,
    font: HFONT,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    // None displays the current color. Some contains the digits being edited.
    input: Option<String>,
    select_all: bool,
}

impl Drop for Panel {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.font);
        }
    }
}

impl Panel {
    fn new(c: &Canvas) -> Option<Self> {
        let strip = c.strip();
        let anchor = |button| {
            strip
                .items
                .iter()
                .find(|(a, _, _)| *a == button)
                .map(|t| t.2)
        };
        let anchor = anchor(Action::Palette).or_else(|| anchor(Action::More))?;
        let layout = Layout::new(c, strip.outer, anchor);
        Some(Self {
            layout,
            hsv: Hsv::from_color(c.editor.annotation_color()),
            spectrum: Spectrum::default(),
            font: labels::font(layout.px(14), false),
            hover: None,
            pressed: None,
            input: None,
            select_all: false,
        })
    }

    pub(in crate::surface) fn bounds(&self) -> Area {
        self.layout.0
    }

    pub(super) fn cursor(&self, point: Pt) -> *const u16 {
        match self.layout.hit(point) {
            Some(Hit::Hex) => IDC_IBEAM,
            Some(Hit::Field) => IDC_CROSS,
            Some(_) => IDC_HAND,
            None => IDC_ARROW,
        }
    }

    fn color(&self) -> Option<u32> {
        match &self.input {
            Some(s) => parse_hex(s),
            None => Some(self.hsv.color()),
        }
    }

    fn track(&mut self, (x, y): Pt) {
        let Some(hit @ (Hit::Field | Hit::Hue)) = self.pressed else {
            return;
        };
        let r = self.layout.target(hit);
        let fraction =
            |p: i32, a: i32, b: i32| ((p - a) as f32 / (b - a - 1).max(1) as f32).clamp(0., 1.);
        self.input = None;
        if hit == Hit::Hue {
            self.hsv.h = fraction(x, r.left, r.right);
        } else {
            self.hsv.s = fraction(x, r.left, r.right);
            self.hsv.v = 1. - fraction(y, r.top, r.bottom);
        }
    }

    fn select_hex(&mut self) {
        self.input = Some(hex(self.hsv.color())[1..].to_owned());
        self.select_all = true;
    }

    fn type_hex(&mut self, key: usize) {
        if key == 1 {
            self.select_hex();
            return;
        }
        let Some(input) = &mut self.input else { return };
        let Ok(ch) = u8::try_from(key) else { return };
        if self.select_all && (ch == 8 || ch == b'#' || ch.is_ascii_hexdigit()) {
            input.clear();
            self.select_all = false;
        }
        if ch == 8 {
            input.pop();
        } else if ch.is_ascii_hexdigit() && input.len() < 6 {
            input.push(ch.to_ascii_uppercase() as char);
        }
        if let Some(color) = parse_hex(input) {
            self.hsv = Hsv::from_color(color);
        }
    }

    fn navigate(&mut self, key: u16) {
        let current = self.hsv.color();
        let index = (0..RGB.len()).find(|&i| swatch(i) == current);
        let i = match (index, key) {
            (None, _) => 0,
            (Some(i), VK_LEFT) => (i + RGB.len() - 1) % RGB.len(),
            (Some(i), VK_RIGHT) => (i + 1) % RGB.len(),
            (Some(i), _) => (i + COLS) % RGB.len(),
        };
        self.input = None;
        self.hover = None;
        self.hsv = Hsv::from_color(swatch(i));
    }
}

// Read only on an explicit paste into the HEX field. Delayed clipboard
// rendering can pump messages, so never keep a canvas borrow across it.
fn paste_hex(hwnd: HWND) -> Option<u32> {
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return None;
        }
        let data = GetClipboardData(13); // CF_UNICODETEXT
        let mut color = None;
        if !data.is_null() {
            let n = (GlobalSize(data) / 2).min(32);
            let ptr = GlobalLock(data).cast::<u16>();
            if !ptr.is_null() {
                let text = std::slice::from_raw_parts(ptr, n);
                if let Some(end) = text.iter().position(|&c| c == 0) {
                    color = parse_hex(String::from_utf16_lossy(&text[..end]).trim());
                }
                GlobalUnlock(data);
            }
        }
        CloseClipboard();
        color
    }
}

// The palette replaces the hover hint and history chip while open. Mark
// their old or restored positions while the normal strip is still visible.
fn invalidate_controls(c: &Canvas, hwnd: HWND) {
    c.invalidate_hover(hwnd, Some(Action::SkipHistory));
    c.invalidate_hover(hwnd, c.editor.hover_tool);
    c.invalidate_strip(hwnd);
}

pub(in crate::surface) fn open(hwnd: HWND) {
    if !session::foreground(hwnd) {
        return;
    }
    update(hwnd, |c| {
        if let Some(panel) = Panel::new(c) {
            invalidate_controls(c, hwnd);
            c.editor.hover_tool = None;
            panel.invalidate(hwnd);
            c.editor.palette = Some(Box::new(panel));
        }
    });
}

const LEAVE: u32 = 0x02a3;

#[derive(PartialEq, Debug)]
enum Effect {
    Consume,
    Paint,
    Paste,
    Close(Option<u32>),
}

impl Panel {
    fn invalidate(&self, hwnd: HWND) {
        unsafe {
            InvalidateRect(hwnd, &self.layout.rect(0, 0, W, H), 0);
        }
    }

    fn handle(&mut self, msg: u32, wp: usize, p: Pt) -> Effect {
        use Effect::*;
        let apply = |value: Option<u32>| value.map_or(Consume, |color| Close(Some(color)));
        match msg {
            WM_CANCELMODE | WM_KILLFOCUS | WM_RBUTTONDOWN => return Close(None),
            // ReleaseCapture also sends this after a successful drag.
            WM_CAPTURECHANGED if self.pressed.is_some() => return Close(None),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let r = self.layout.rect(0, 0, W, H);
                if !(r.left..r.right).contains(&p.0) || !(r.top..r.bottom).contains(&p.1) {
                    return Close(None);
                }
                self.pressed = self.layout.hit(p);
                self.track(p);
            }
            WM_MOUSEMOVE | LEAVE => {
                let hover = if msg == LEAVE {
                    None
                } else {
                    self.layout.hit(p)
                };
                if msg == WM_MOUSEMOVE && matches!(self.pressed, Some(Hit::Field | Hit::Hue)) {
                    self.track(p);
                } else if self.hover == hover {
                    return Consume;
                }
                self.hover = hover;
            }
            WM_LBUTTONUP => {
                self.track(p);
                let Some(pressed) = self.pressed.take() else {
                    return Consume;
                };
                if self.layout.hit(p) == Some(pressed) {
                    match pressed {
                        Hit::Swatch(i) => return Close(Some(swatch(i))),
                        Hit::Hex => self.select_hex(),
                        Hit::Apply => return apply(self.color()),
                        _ => {}
                    }
                }
            }
            WM_KEYDOWN if wp as u16 == VK_ESCAPE => return Close(None),
            WM_KEYDOWN if self.pressed.is_none() => match wp as u16 {
                VK_RETURN => return apply(self.color()),
                VK_TAB => self.select_hex(),
                VK_LEFT | VK_RIGHT | VK_DOWN | VK_UP if self.input.is_none() => {
                    self.navigate(wp as u16);
                }
                _ => return Consume,
            },
            WM_CHAR if self.pressed.is_none() => {
                if wp == 22 && self.input.is_some() {
                    return Paste;
                }
                self.type_hex(wp);
            }
            _ => return Consume,
        }
        Paint
    }
}

impl Editor {
    // The surface uses CS_DBLCLKS. A second click on a just-dismissed panel
    // must not reach the canvas's double-click-to-copy handler.
    fn palette_double_click(&mut self, msg: u32) -> bool {
        if !matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK) {
            return false;
        }
        let previous = std::mem::replace(&mut self.palette_click, self.palette.is_some());
        previous && msg == WM_LBUTTONDBLCLK && self.palette.is_none()
    }
}

pub(in crate::surface) fn event(hwnd: HWND, msg: u32, wp: usize, p: Pt) -> bool {
    if !matches!(
        msg,
        WM_LBUTTONDOWN
            | WM_LBUTTONDBLCLK
            | WM_LBUTTONUP
            | WM_RBUTTONDOWN
            | WM_MOUSEMOVE
            | WM_MOUSEWHEEL
            | WM_MOUSEHWHEEL
            | LEAVE
            | WM_KEYDOWN
            | WM_CHAR
            | WM_CANCELMODE
            | WM_CAPTURECHANGED
            | WM_KILLFOCUS
    ) {
        return false;
    }
    let mut consumed = false;
    let mut capture = false;
    let mut release = false;
    let mut chosen = None;
    let mut paste = None;
    update(hwnd, |c| {
        consumed = c.editor.palette_double_click(msg);
        let Some(panel) = &mut c.editor.palette else {
            return;
        };
        consumed = !matches!(msg, WM_CANCELMODE | WM_KILLFOCUS);
        let held = panel.pressed.is_some();
        let effect = panel.handle(msg, wp, p);
        capture = !held && panel.pressed.is_some();
        release = held && (panel.pressed.is_none() || matches!(effect, Effect::Close(_)));
        match effect {
            Effect::Consume => {}
            Effect::Paint => panel.invalidate(hwnd),
            Effect::Paste => paste = Some(c.bmp),
            Effect::Close(color) => {
                panel.invalidate(hwnd);
                c.editor.palette = None;
                invalidate_controls(c, hwnd);
                chosen = color;
            }
        }
    });
    if let Some(token) = paste
        && let Some(color) = paste_hex(hwnd)
    {
        update(hwnd, |c| {
            if c.bmp == token
                && let Some(panel) = &mut c.editor.palette
            {
                panel.hsv = Hsv::from_color(color);
                panel.select_hex();
                panel.invalidate(hwnd);
            }
        });
    }
    // Capture changes can synchronously re-enter the window procedure.
    unsafe {
        if capture {
            SetCapture(hwnd);
            if GetCapture() != hwnd {
                update(hwnd, |c| {
                    if let Some(panel) = &mut c.editor.palette {
                        panel.pressed = None;
                    }
                });
            }
        }
        if release && GetCapture() == hwnd {
            ReleaseCapture();
        }
    }
    if let Some(color) = chosen
        && session::foreground(hwnd)
    {
        execute(hwnd, Action::Color(color));
    }
    consumed
}
