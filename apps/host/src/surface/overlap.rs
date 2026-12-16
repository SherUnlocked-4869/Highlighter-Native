//! Disposable passive pins for the session probe. Only recovery-key calls
//! are simulated. The host, window styles, hit targets and image are real.
use super::*;
use std::cell::Cell;
use windows_sys::Win32::{Graphics::Dwm::DwmFlush, System::Threading::GetCurrentThreadId};

const W: i32 = 240;
const H: i32 = 130;
const PASS: u32 = WS_EX_LAYERED | WS_EX_TRANSPARENT;

pub(super) struct Key {
    host: HWND,
    cards: [HWND; 3],
    calls: (u32, u32),
}

impl Key {
    pub fn allows(&self, receiver: HWND, pin: HWND) -> bool {
        receiver == self.host && self.cards[..2].contains(&pin) && owned(pin, self.host)
    }

    pub fn register(&mut self) -> bool {
        self.calls.0 += 1;
        self.calls == (1, 0)
    }

    pub fn unregister(&mut self, receiver: HWND) -> bool {
        self.calls.1 += 1;
        receiver == self.host && self.calls == (1, 1)
    }
}

thread_local! {
    static KEY: RefCell<Option<Key>> = const { RefCell::new(None) };
}

// Some(false) fails closed inside a probe, even for an unexpected HWND.
pub(super) fn simulated<T>(f: impl FnOnce(&mut Key) -> T) -> Option<T> {
    KEY.with_borrow_mut(|key| key.as_mut().map(f))
}

pub(super) fn synthetic_source(hwnd: HWND) -> bool {
    !hwnd.is_null() && simulated(|k| k.cards[2] == hwnd && owned(hwnd, k.host)) == Some(true)
}

fn local(hwnd: HWND) -> bool {
    let mut pid = 0;
    unsafe {
        !hwnd.is_null()
            && GetWindowThreadProcessId(hwnd, &mut pid) == GetCurrentThreadId()
            && pid == std::process::id()
    }
}

fn owned(hwnd: HWND, host: HWND) -> bool {
    local(hwnd)
        && unsafe {
            GetWindow(hwnd, GW_OWNER) == host
                && GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE != 0
        }
}

fn card(a: Area, text: &str) -> Result<Canvas, &'static str> {
    let crop = Area { x: 0, y: 0, ..a };
    unsafe {
        // Monochrome memory source, never a desktop BitBlt.
        let dc = CreateCompatibleDC(null_mut());
        let bmp = CreateBitmap(W, H, 1, 1, null_mut());
        let old = SelectObject(dc, bmp);
        let canvas = if !old.is_null() && PatBlt(dc, 0, 0, W, H, WHITENESS) != 0 {
            Canvas::allocate(crop, Some(dc))
        } else {
            None
        };
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
        let mut c = canvas.ok_or("pin memory source")?;
        let font = CreateFontW(
            -42,
            0,
            0,
            0,
            700,
            0,
            0,
            0,
            DEFAULT_CHARSET.into(),
            0,
            0,
            NONANTIALIASED_QUALITY.into(),
            0,
            w!("Segoe UI"),
        );
        let old = SelectObject(c.dc, font);
        let mut r = RECT {
            right: W,
            bottom: H,
            ..Default::default()
        };
        let ok = !old.is_null()
            && DrawTextW(
                c.dc,
                wide(text).as_ptr(),
                -1,
                &mut r,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            ) != 0;
        SelectObject(c.dc, old);
        DeleteObject(font);
        if !ok {
            return Err("pin text");
        }
        c.screen = a;
        c.selection = crop;
        c.editing = true;
        c.pinned = true;
        Ok(c)
    }
}

pub(crate) struct Pins {
    host: HWND,
    cards: [HWND; 3],
    below: [HWND; 2],
    submitted: Cell<bool>,
}

impl Pins {
    pub(crate) fn new(host: HWND) -> Result<Self, &'static str> {
        if !local(host)
            || unsafe { IsWindowVisible(host) } != 0
            || !CANVASES.with_borrow(|all| all.is_empty())
            || !pin::recovery::idle()
            || KEY.with_borrow(Option::is_some)
        {
            return Err("pin probe requires an isolated host");
        }
        let screen = secondary().ok_or("no secondary")?;
        let mut pins = Self {
            host,
            cards: [null_mut(); 3],
            below: [null_mut(); 2],
            submitted: Cell::new(false),
        };
        KEY.set(Some(Key {
            host,
            cards: pins.cards,
            calls: (0, 0),
        }));
        for (i, text) in ["TEST 1", "TEST 2", "OCR 123"].into_iter().enumerate() {
            let a = Area {
                x: screen.left + 12,
                y: screen.top + 16 + (H + 12) * i as i32,
                w: W,
                h: H,
            };
            if !placement::on_secondary(a) {
                return Err("pin strip outside secondary");
            }
            let hwnd = show(host, true, card(a, text)?);
            pins.cards[i] = hwnd;
            if !owned(hwnd, host) {
                return Err("passive pin creation");
            }
            if i < 2 {
                unsafe {
                    let target = CreateWindowExW(
                        WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                        w!("BUTTON"),
                        w!(""),
                        WS_POPUP,
                        a.x,
                        a.y,
                        W,
                        H,
                        host,
                        null_mut(),
                        GetModuleHandleW(null_mut()),
                        null_mut(),
                    );
                    pins.below[i] = target;
                    if !owned(target, host)
                        || !placement::ready(target, a)
                        || SetWindowPos(
                            target,
                            hwnd,
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                        ) == 0
                    {
                        return Err("pin hit target");
                    }
                }
            }
            pins.check(i, false)?;
        }
        simulated(|key| key.cards = pins.cards).ok_or("pin probe not installed")?;
        for &hwnd in &pins.cards[..2] {
            pin::change(hwnd, pin::Request::Enable);
            unsafe {
                UpdateWindow(hwnd);
            }
        }
        if unsafe { DwmFlush() } < 0 {
            return Err("pin composition");
        }
        pins.check(0, true)?;
        pins.check(1, true)?;
        pins.check(2, false)?;
        pins.key_state(true)?;
        println!("pins=3 through=2 simulated_registrations=1");
        Ok(pins)
    }

    fn check(&self, index: usize, through: bool) -> Result<(), &'static str> {
        let hwnd = self.cards[index];
        let (a, mode) = CANVASES
            .with_borrow(|all| {
                all.get(&hwnd)
                    .filter(|c| c.pinned)
                    .map(|c| (c.screen, c.pass))
            })
            .ok_or_else(|| {
                eprintln!("pin index={index} through={through} missing=true");
                "pin missing"
            })?;
        let expected = if through {
            pin::Mode::Through
        } else {
            pin::Mode::Interactive
        };
        let point = POINT {
            x: a.x + W / 2,
            y: a.y + H / 2,
        };
        unsafe {
            let hit = if through { self.below[index] } else { hwnd };
            let flags = if through { PASS } else { 0 };
            let passive = |h| {
                owned(h, self.host)
                    && placement::ready(h, a)
                    && IsWindowVisible(h) != 0
                    && GetForegroundWindow() != h
                    && GetActiveWindow() != h
            };
            let placed = passive(hwnd) && (!through || passive(hit));
            let style = placed
                && mode == expected
                && GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & PASS == flags;
            let hit_ok = placed && WindowFromPoint(point) == hit;
            let (mut opacity, mut attrs) = (0, 0);
            let alpha = !through
                || (style
                    && GetLayeredWindowAttributes(hwnd, null_mut(), &mut opacity, &mut attrs) != 0
                    && attrs & LWA_ALPHA != 0
                    && opacity == 205);
            if !placed || !style || !hit_ok || !alpha {
                eprintln!(
                    "pin index={index} through={through} passive_secondary={placed} style={style} alpha={alpha} hit={hit_ok}"
                );
                return Err("pin placement, style or hit");
            }
        }
        Ok(())
    }

    fn key_state(&self, active: bool) -> Result<(), &'static str> {
        if recovery_active(self.host) != active
            || simulated(|key| key.calls) != Some((1, u32::from(!active)))
        {
            return Err("pin recovery lifetime");
        }
        Ok(())
    }

    fn source(&self) -> HWND {
        self.cards[2]
    }

    pub(crate) fn submit(&self) -> Result<(), &'static str> {
        self.check(2, false)?;
        if self.submitted.replace(true) {
            return Err("image already offered");
        }
        let hwnd = self.source();
        let image = CANVASES
            .with_borrow(|all| all.get(&hwnd).and_then(Snapshot::render))
            .ok_or("pin render")?;
        let token = session::begin_probe(hwnd)?;
        crate::tools::send_image(
            hwnd,
            token,
            image,
            platform_win::session::ImageAction::Recognize,
        )
        .inspect_err(|&reason| {
            session::complete(hwnd, token, Err(reason), false);
        })
    }

    pub(crate) fn acknowledged(&self) -> bool {
        !session::waiting()
            && CANVASES.with_borrow(|all| {
                all.get(&self.source())
                    .is_some_and(|c| c.editor.status == Some(session::RETAINED))
            })
    }

    pub(crate) fn verify_and_release(&mut self) -> Result<(), &'static str> {
        self.check(0, true)?;
        self.check(1, true)?;
        self.check(2, false)?;
        self.key_state(true)?;
        unsafe {
            if DestroyWindow(self.cards[0]) == 0 {
                return Err("first pin close");
            }
            self.cards[0] = null_mut();
            simulated(|key| key.cards[0] = null_mut()).ok_or("pin probe detached")?;
            self.key_state(true)?;
            self.check(1, true)?;
            if !local(self.host) {
                return Err("pin host lost");
            }
            SendMessageW(self.host, WM_HOTKEY, pin::RECOVER, pin::RECOVER_KEYS);
            UpdateWindow(self.cards[1]);
            if DwmFlush() < 0 {
                return Err("restored pin composition");
            }
        }
        self.check(1, false)?;
        self.check(2, false)?;
        self.key_state(false)?;
        println!("first_pin=closed second_pin=restored third_pin=unchanged simulated_releases=1");
        Ok(())
    }
}

impl Drop for Pins {
    fn drop(&mut self) {
        for hwnd in self.cards.into_iter().chain(self.below) {
            if owned(hwnd, self.host) {
                unsafe {
                    DestroyWindow(hwnd);
                }
            }
        }
        if pin::recovery::idle() && self.cards.iter().all(|&hwnd| !owned(hwnd, self.host)) {
            KEY.set(None);
        }
    }
}
