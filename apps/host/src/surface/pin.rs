//! Keep the recovery shortcut until the window accepts pointer input again.
use super::*;
mod badge;
pub(super) mod compare;
mod frame;
pub(super) mod group;
pub(crate) mod locate;
pub(super) mod motion;
pub(super) mod recovery;
pub(super) use badge::move_badge;
pub(super) use frame::{paint_frame, shape};

#[derive(Default)]
pub(super) struct Info {
    pub(super) id: u64,
    group: Option<u64>,
    pub(super) long: Option<Box<long_view::View>>,
    pub(super) origin: Option<Box<compare::Origin>>,
    opacity: u8,
    wheel: i32,
    pub(super) badge: HWND,
    pub(super) batch_hidden: bool,
    frame: Option<frame::Shape>,
}

fn new_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SERIAL: AtomicU64 = AtomicU64::new(1);
    SERIAL.fetch_add(1, Ordering::Relaxed)
}

pub(super) fn renew(previous: &Info) -> Info {
    Info {
        id: new_id(),
        opacity: previous.opacity,
        frame: previous.frame,
        ..Default::default()
    }
}

pub(super) fn interactive_id(hwnd: HWND) -> Option<u64> {
    CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        (c.pinned && c.pass.interactive() && c.editor.pin.id != 0).then_some(c.editor.pin.id)
    })
}

// A hidden original may belong to the re-annotation editor or the clipboard
// hand-off. Only bring back windows this command actually hid.
pub(crate) fn toggle_pins(host: HWND) {
    locate::end();
    let pins = CANVASES.with_borrow(|all| {
        all.iter()
            .filter_map(|(&hwnd, c)| {
                let info = &c.editor.pin;
                (c.pinned && info.id != 0 && c.pass != Mode::Changing)
                    .then_some((hwnd, info.id, info.batch_hidden))
            })
            .collect::<Vec<_>>()
    });
    let owned = |hwnd| unsafe { GetWindow(hwnd, GW_OWNER) == host };
    let visible = |hwnd| unsafe { IsWindowVisible(hwnd) != 0 };
    let show = pins
        .iter()
        .any(|&(hwnd, _, hidden)| hidden && owned(hwnd) && !visible(hwnd));
    for (hwnd, id, hidden) in pins {
        // Native move loops, menu cancellation and ShowWindow can all
        // re-enter the surface procedure. Don't borrow canvases across them.
        let current = || {
            CANVASES.with_borrow(|all| {
                all.get(&hwnd).is_some_and(|c| {
                    c.pinned && c.editor.pin.id == id && c.pass != Mode::Changing
                })
            })
        };
        if !current() || !owned(hwnd) || session::hidden(hwnd) {
            continue;
        }
        // The visible surface may now be the single review window. Leave
        // its source pin hidden, including while the asynchronous show is
        // still queued on the reader thread.
        let reader = CANVASES.with_borrow(|all| all.get(&hwnd)?.editor.recognition.review_window());
        if let Some(reader) = reader {
            if hidden == show {
                let command = if show { SW_SHOWNA } else { SW_HIDE };
                if unsafe { ShowWindowAsync(reader, command) } != 0 {
                    update(hwnd, |c| c.editor.pin.batch_hidden = !show);
                } else {
                    crate::tools::surface_notice("部分贴图未能切换显示状态");
                }
            }
            continue;
        }
        if visible(hwnd) == show {
            continue;
        }
        if show {
            if !hidden {
                continue;
            }
            unsafe {
                ShowWindow(hwnd, SW_SHOWNA);
            }
        } else {
            session::changed(hwnd);
            unsafe {
                SendMessageW(hwnd, WM_CANCELMODE, 0, 0);
            }
            if !current() || !visible(hwnd) {
                continue;
            }
            badge::hide(hwnd);
            if current() {
                unsafe {
                    ShowWindow(hwnd, SW_HIDE);
                }
            }
        }
        if !current() {
            continue;
        }
        let shown = visible(hwnd);
        let mut through = false;
        update(hwnd, |c| {
            c.editor.pin.batch_hidden = !shown;
            through = c.pass == Mode::Through;
        });
        ocr::show_proof(hwnd, shown);
        if shown && through {
            badge::show(hwnd);
        }
        if shown != show {
            crate::tools::surface_notice("部分贴图未能切换显示状态");
        }
    }
}

fn opacity(hwnd: HWND) -> u8 {
    CANVASES.with_borrow(|all| all.get(&hwnd).map_or(100, |c| c.editor.pin.opacity.max(10)))
}

fn apply_opacity(hwnd: HWND, value: u8, through: bool) -> bool {
    let alpha = ((value as u32 * 255 + 50) / 100) as u8;
    if !through && value == 100 {
        return style(hwnd, false);
    }
    unsafe {
        let flags = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if !through && flags & WS_EX_TRANSPARENT != 0 {
            return false;
        }
        if flags & WS_EX_LAYERED == 0 {
            SetWindowLongW(hwnd, GWL_EXSTYLE, (flags | WS_EX_LAYERED) as i32);
        }
        SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA) != 0
    }
}

fn set_opacity(hwnd: HWND, value: u8) {
    if interactive_id(hwnd).is_some() && apply_opacity(hwnd, value, false) {
        update(hwnd, |c| c.editor.pin.opacity = value);
        shape(hwnd);
        unsafe {
            InvalidateRect(hwnd, null_mut(), 0);
        }
    }
}

pub(super) fn opacity_wheel(hwnd: HWND, (x, y): Pt, delta: i16) {
    if unsafe { WindowFromPoint(POINT { x, y }) != hwnd } {
        return;
    }
    let mut steps = 0;
    update(hwnd, |c| {
        if c.pinned && c.pass.interactive() && !c.editor.busy() {
            c.editor.pin.wheel += i32::from(delta);
            steps = c.editor.pin.wheel / WHEEL_DELTA as i32;
            c.editor.pin.wheel %= WHEEL_DELTA as i32;
        }
    });
    if steps != 0 {
        set_opacity(
            hwnd,
            (opacity(hwnd) as i32 + steps * 10).clamp(10, 100) as u8,
        );
    }
}

const PASS_ON: i32 = 5;
const PASS_OFF: i32 = 6;

fn pass_command(command: i32) -> Option<Request> {
    match command {
        PASS_ON => Some(Request::Enable),
        PASS_OFF => Some(Request::Recover),
        _ => None,
    }
}

pub(super) fn menu(hwnd: HWND, id: u64, (x, y): Pt) {
    let current = || interactive_id(hwnd) == Some(id) && focused(hwnd) && !session::hidden(hwnd);
    if !current() {
        return;
    }
    unsafe {
        let mut p = POINT { x, y };
        if ClientToScreen(hwnd, &mut p) == 0 {
            return;
        }
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        let long = long_view::active(hwnd);
        let item = |id, label: &str| {
            AppendMenuW(menu, MF_STRING, id, wide(tr(label)).as_ptr());
        };
        item(17, "重新标注");
        if !long && !live::pointer_zoom(hwnd) {
            item(24, pick("重截此区域…", "Recapture and compare…", "重截此區域…"));
        }
        item(1, if long { "复制原图\tCtrl+C" } else { "复制图片\tCtrl+C" });
        item(2, if long { "保存原图…\tCtrl+S" } else { "保存图片\tCtrl+S" });
        item(8, "识字");
        item(27, "识字转待办");
        let (first, again) = CANVASES.with_borrow(|all| {
            all.get(&hwnd)
                .map(|c| {
                    let view = &c.editor.recognition;
                    (view.can_proofread(), view.can_reselect())
                })
                .unwrap_or_default()
        });
        if first {
            item(26, "选段翻译");
            item(14, "全文翻译");
        } else if again {
            item(26, "重新选段");
        } else {
            item(14, "翻译");
        }
        item(23, "图片翻译");
        item(19, "文字标注");
        item(12, "表格识别");
        item(18, "二维码识别");
        item(13, "拆图…");
        live::menu(hwnd, menu);
        if let Some(switch) = CANVASES.with_borrow(|all| {
            let view = &all.get(&hwnd)?.editor.recognition;
            view.ready().then(|| view.switch_label())
        }) {
            if let Some((action, label)) = switch {
                item(if action == Action::Ocr { 15 } else { 16 }, label);
                item(20, "原图");
                item(21, "原位翻译");
                item(22, "缩放");
            }
            item(9, "复制全部文字");
            item(10, if switch.is_some() { "查看完整译文" } else { "纯文本" });
            item(11, "隐藏识别结果");
        }
        item(3, "收录识字\tCtrl+Shift+O");
        item(4, "恢复原始大小\tCtrl+0");
        let grouping = group::menu(hwnd, menu);
        let opacity_menu = CreatePopupMenu();
        if !opacity_menu.is_null() {
            for n in [100, 75, 50, 25] {
                let flags = if opacity(hwnd) == n {
                    MF_CHECKED
                } else {
                    MF_STRING
                };
                AppendMenuW(
                    opacity_menu,
                    flags,
                    n as usize,
                    wide(&format!("{n}%")).as_ptr(),
                );
            }
            if AppendMenuW(menu, MF_POPUP, opacity_menu as usize, wide(tr("透明度")).as_ptr()) == 0 {
                DestroyMenu(opacity_menu);
            }
        }
        let pass = CreatePopupMenu();
        if !pass.is_null()
            && (AppendMenuW(pass, MF_STRING, PASS_ON as usize, wide(tr("开启")).as_ptr()) == 0
                || AppendMenuW(
                    pass,
                    MF_CHECKED,
                    PASS_OFF as usize,
                    pick(w!("关闭"), w!("Off"), w!("關閉")),
                ) == 0
                || AppendMenuW(menu, MF_POPUP, pass as usize, wide(tr("点击穿透")).as_ptr()) == 0)
        {
            DestroyMenu(pass);
        }
        AppendMenuW(menu, MF_SEPARATOR, 0, null_mut());
        item(7, "关闭贴图\tEsc");
        let command = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_WORKAREA,
            p.x,
            p.y,
            0,
            hwnd,
            std::ptr::null(),
        );
        DestroyMenu(menu);
        // The menu ran a nested message loop. Neither a recycled HWND nor a
        // background pin can accept an old command.
        if !current() || !GetCapture().is_null() {
            return;
        }
        if let Some(request) = pass_command(command) {
            return change(hwnd, request);
        }
        if let Some(grouping) = grouping
            && grouping.accept(hwnd, command)
        {
            return;
        }
        match command {
            24 => compare::start(hwnd, id),
            19 => execute(hwnd, Action::Annotate),
            20 => execute(hwnd, Action::OriginalImage),
            21 => execute(hwnd, Action::InlineTranslation),
            22 => execute(hwnd, Action::ImageScale),
            17 if live::freeze(hwnd) => reannotate::open(hwnd),
            200..=207 => live::command(hwnd, command as usize),
            1 => execute(hwnd, Action::Copy),
            2 => execute(hwnd, Action::Save),
            3 => execute(hwnd, Action::Recognize),
            4 => long_view::reset(hwnd),
            7 => reannotate::close(hwnd),
            8 | 15 => execute(hwnd, Action::Ocr),
            26 => execute(hwnd, Action::Proofread),
            27 => execute(hwnd, Action::Todo),
            14 => {
                ocr::retry_failed(hwnd);
                execute(hwnd, Action::Translate);
            }
            16 => execute(hwnd, Action::Translate),
            23 => execute(hwnd, Action::ImageTranslate),
            12 => execute(hwnd, Action::Table),
            18 => execute(hwnd, Action::Qr),
            13 => execute(hwnd, Action::Split),
            9 => execute(hwnd, Action::CopyText),
            10 => execute(hwnd, Action::PlainText),
            11 => execute(hwnd, Action::HideText),
            25 | 50 | 75 | 100 => set_opacity(hwnd, command as u8),
            _ => {}
        }
    }
}

pub(crate) const RECOVER: usize = 4;
const MODIFIERS: u32 = MOD_CONTROL | MOD_SHIFT;
pub(super) const RECOVER_KEYS: isize = ((VK_F10 as isize) << 16) | MODIFIERS as isize;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Gesture {
    Move,
    Pass,
}

pub(super) fn focused(hwnd: HWND) -> bool {
    session::foreground(hwnd) && unsafe { GetFocus() == hwnd }
}

fn accepts(c: &Canvas, p: Pt) -> bool {
    c.pinned
        && c.pass.interactive()
        && !c.editor.composing
        && (0..c.screen.w).contains(&p.0)
        && (0..c.screen.h).contains(&p.1)
}

pub(super) fn begin(hwnd: HWND, p: Pt, gesture: Gesture) -> bool {
    if !focused(hwnd) || !unsafe { GetCapture() }.is_null() {
        return false;
    }
    CANVASES.with_borrow_mut(|all| {
        let Some(c) = all.get_mut(&hwnd) else {
            return false;
        };
        if !accepts(c, p) || c.editor.busy() {
            return false;
        }
        c.editor.pin_gesture = Some(gesture);
        true
    })
}

pub(super) fn release_pass(hwnd: HWND, p: Pt) -> bool {
    focused(hwnd)
        && unsafe { GetCapture() == hwnd }
        && CANVASES.with_borrow(|all| {
            all.get(&hwnd)
                .is_some_and(|c| c.editor.pin_gesture == Some(Gesture::Pass) && accepts(c, p))
        })
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Mode {
    #[default]
    Interactive,
    Changing,
    Through,
    // Pointer input works, but unregistering the hotkey failed. Retry on
    // the next request or destruction, never assume the key is ours to use.
    ReleasePending,
}
impl Mode {
    pub fn interactive(self) -> bool {
        matches!(self, Self::Interactive | Self::ReleasePending)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Request {
    Place(Area),
    Enable,
    Recover,
}
pub(super) fn request(msg: u32, wp: usize, lp: isize) -> Option<Request> {
    match msg {
        WM_HOTKEY if wp == RECOVER && (lp & !(MOD_NOREPEAT as isize)) == RECOVER_KEYS => {
            Some(Request::Recover)
        }
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Position(Area),
    Register,
    Transparent,
    Alpha,
    Opaque,
    Unregister,
}

// None means the cropped bitmap cannot safely be shown at the requested
// position. On a failed style rollback the recovery key remains registered.
fn transition(mode: Mode, request: Request, mut apply: impl FnMut(Step) -> bool) -> Option<Mode> {
    use Step::*;
    if let Request::Place(area) = request {
        return apply(Position(area)).then_some(Mode::Interactive);
    }
    if mode == Mode::ReleasePending {
        if !apply(Unregister) {
            return Some(mode);
        }
        if request == Request::Recover {
            return Some(Mode::Interactive);
        }
    }
    if request == Request::Enable {
        if mode == Mode::Through {
            return Some(mode);
        }
        if !apply(Register) {
            return Some(Mode::Interactive);
        }
        if apply(Transparent) && apply(Alpha) {
            return Some(Mode::Through);
        }
    } else if mode != Mode::Through {
        return Some(mode);
    }
    if !apply(Opaque) {
        Some(Mode::Through)
    } else if !apply(Unregister) {
        Some(Mode::ReleasePending)
    } else {
        Some(Mode::Interactive)
    }
}

fn style(hwnd: HWND, transparent: bool) -> bool {
    const MASK: u32 = WS_EX_LAYERED | WS_EX_TRANSPARENT;
    let read = || unsafe {
        SetLastError(ERROR_SUCCESS);
        let flags = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        (flags != 0 || GetLastError() == ERROR_SUCCESS).then_some(flags)
    };
    let Some(flags) = read() else { return false };
    let target = if transparent {
        flags | MASK
    } else {
        flags & !MASK
    };
    if target == flags {
        return true;
    }
    unsafe {
        SetLastError(ERROR_SUCCESS);
        if SetWindowLongW(hwnd, GWL_EXSTYLE, target as i32) == 0 && GetLastError() != ERROR_SUCCESS
        {
            return false;
        }
    }
    read().is_some_and(|actual| actual & MASK == target & MASK)
}

pub(super) fn change(hwnd: HWND, request: Request) {
    locate::detach(hwnd, false);
    let before = CANVASES.with_borrow_mut(|all| {
        let pin = all.get_mut(&hwnd)?;
        (pin.pinned && pin.pass != Mode::Changing)
            .then(|| std::mem::replace(&mut pin.pass, Mode::Changing))
    });
    let Some(before) = before else { return };
    if matches!(request, Request::Place(_)) {
        update(hwnd, |c| {
            // Region capture replaces the canvas in the same window.
            // All new pins, including these conversions, pass through Place.
            c.zoom
                .configure(c.selection, c.screen, crate::settings::pin_zoom_step());
            c.editor.pin = Info {
                id: new_id(),
                long: c.editor.pin.long.take(),
                origin: c.editor.pin.origin.take(),
                opacity: 100,
                ..Default::default()
            }
        });
    }
    // Position/style setters can synchronously send more window messages.
    // Do not hold the canvas borrow across any call into User32.
    let mut conflict = false;
    let result = transition(before, request, |step| unsafe {
        match step {
            Step::Position(a) => {
                style(hwnd, false)
                    && SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        a.x,
                        a.y,
                        a.w,
                        a.h,
                        SWP_NOACTIVATE | SWP_FRAMECHANGED,
                    ) != 0
                    && placement::ready(hwnd, a)
            }
            Step::Register => {
                conflict = !recovery::acquire(hwnd);
                !conflict
            }
            Step::Transparent => style(hwnd, true),
            Step::Alpha => apply_opacity(hwnd, opacity(hwnd), true),
            Step::Opaque => style(hwnd, false),
            Step::Unregister => recovery::release(hwnd, false),
        }
    });
    unsafe {
        if let Some(mode) = result {
            update(hwnd, |c| c.pass = mode);
            if mode == Mode::Through {
                update(hwnd, |c| {
                    if let Some(view) = c.editor.pin.long.as_mut() {
                        view.interrupt();
                    }
                });
                ocr::suspend_text(hwnd);
                badge::show(hwnd);
            } else {
                badge::hide(hwnd);
                if mode.interactive() && opacity(hwnd) < 100 {
                    apply_opacity(hwnd, opacity(hwnd), false);
                }
            }
            shape(hwnd);
            let message = match (request, mode) {
                (Request::Enable, Mode::Interactive) if conflict => Some("恢复键不可用，未穿透"),
                (Request::Enable, Mode::Interactive) => Some("未能开启穿透"),
                (Request::Recover, Mode::Through) => Some("未能恢复，请从托盘重试"),
                (_, Mode::ReleasePending) => Some("可交互，恢复键尚未释放"),
                _ => None,
            };
            if let Some(message) = message {
                update(hwnd, |c| c.editor.status = Some(message));
                SetTimer(hwnd, FEEDBACK, 2800, None);
            }
            InvalidateRect(hwnd, null_mut(), 0);
        } else if CANVASES.with_borrow(|all| all.contains_key(&hwnd)) && DestroyWindow(hwnd) == 0 {
            // Full-screen pixels have already been released. Never leave a
            // full-screen input target backed by just the small cropped DIB.
            CANVASES.with_borrow_mut(|all| all.remove(&hwnd));
            ShowWindow(hwnd, SW_HIDE);
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
    }
}

#[test]
fn pin_pass_requires_explicit_choice() {
    assert_eq!(request(WM_RBUTTONUP, 0, 0), None);
    assert_eq!(pass_command(0), None); // Dismissed menu.
    assert_eq!(pass_command(4), None); // Reset zoom.
    assert_eq!(pass_command(PASS_ON), Some(Request::Enable));
    assert_eq!(pass_command(PASS_OFF), Some(Request::Recover));
}

#[test]
fn pin_pass_failures() {
    use Mode::*;
    use Request::*;
    use Step::*;
    let run = |mode, request, failures: &[Step], expected: &[Step]| {
        let mut steps = vec![];
        let result = transition(mode, request, |step| {
            steps.push(step);
            !failures.contains(&step)
        });
        assert_eq!(steps, expected);
        result
    };
    assert_eq!(request(WM_HOTKEY, RECOVER, RECOVER_KEYS), Some(Recover));
    assert_eq!(
        request(WM_HOTKEY, RECOVER, RECOVER_KEYS | MOD_NOREPEAT as isize),
        Some(Recover)
    );
    assert_eq!(request(WM_HOTKEY, RECOVER + 1, RECOVER_KEYS), None);
    assert_eq!(
        request(WM_HOTKEY, RECOVER, RECOVER_KEYS ^ MOD_SHIFT as isize),
        None
    );
    assert_eq!(request(WM_HOTKEY, RECOVER, RECOVER_KEYS ^ (1 << 16)), None);

    let area = Area {
        x: -40,
        y: 30,
        w: 90,
        h: 24,
    };
    let pos = [Position(area)];
    assert_eq!(run(Interactive, Place(area), &pos, &pos), None);
    assert_eq!(run(Interactive, Place(area), &[], &pos), Some(Interactive));
    assert_eq!(
        run(Interactive, Enable, &[Register], &[Register]),
        Some(Interactive)
    );
    assert_eq!(
        run(
            Interactive,
            Enable,
            &[Transparent],
            &[Register, Transparent, Opaque, Unregister]
        ),
        Some(Interactive)
    );
    let rollback = [Register, Transparent, Alpha, Opaque, Unregister];
    assert_eq!(
        run(Interactive, Enable, &[Alpha], &rollback),
        Some(Interactive)
    );
    assert_eq!(
        run(Interactive, Enable, &[Alpha, Opaque], &rollback[..4]),
        Some(Through)
    );
    assert_eq!(run(Interactive, Enable, &[], &rollback[..3]), Some(Through));
    assert_eq!(run(Through, Enable, &[], &[]), Some(Through));
    assert_eq!(run(Through, Recover, &[Opaque], &[Opaque]), Some(Through));
    assert_eq!(
        run(Through, Recover, &[Unregister], &[Opaque, Unregister]),
        Some(ReleasePending)
    );
    assert_eq!(
        run(ReleasePending, Recover, &[], &[Unregister]),
        Some(Interactive)
    );
    assert_eq!(
        run(Through, Recover, &[], &[Opaque, Unregister]),
        Some(Interactive)
    );
    assert_eq!(run(Interactive, Recover, &[], &[]), Some(Interactive));
    assert!(Interactive.interactive() && ReleasePending.interactive());
    assert!(!Through.interactive() && !Changing.interactive());
}
