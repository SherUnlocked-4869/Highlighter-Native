//! Native, owned review dialog shared by the capture editor and the clipboard.
//! Keep the same sparse cells alive until the user closes or chooses a path.
use super::{Result, SaveTarget, Table, file, selection::*, xlsx};
use platform_win::{
    locale::{pick, tr},
    wide,
};
use std::{cell::RefCell, ptr::null_mut, sync::Arc};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{DataExchange::*, LibraryLoader::GetModuleHandleW},
        UI::{
            Controls::SetScrollInfo, HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*,
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

mod checks;
mod grid;
const CELLS: i32 = 101;
const GUIDE: i32 = 102;
const INFO: i32 = 103;
const SAVE: i32 = 104;
const COPY: i32 = 105;
const SAVE_SELECTED: i32 = 106;
const NEXT: i32 = 107;
const UNIQUE: i32 = 108;
const SAMPLE: i32 = 109;
const FOLLOW: i32 = 110;
const CLASS: *const u16 = w!("Highlighter.Native.Table.Cells");
const FAILED: &str = "无法打开表格预览";

struct View {
    table: Arc<Table>,
    dialog: HWND,
    grid: HWND,
    private: bool,
    pressed: Option<(u32, HWND)>,
    selection: Selection,
    checks: checks::Checks,
    follow: bool,
    start: Pos,
    dragging: bool,
    font: HFONT,
    export: Option<SaveTarget>,
}

thread_local! {
    static CURRENT: RefCell<Option<View>> = const { RefCell::new(None) };
}

fn edit<R>(hwnd: HWND, f: impl FnOnce(&mut View) -> R) -> Option<R> {
    CURRENT.with(|slot| {
        let mut held = slot.try_borrow_mut().ok()?;
        let v = held.as_mut()?;
        (!hwnd.is_null() && (hwnd == v.dialog || hwnd == v.grid)).then(|| f(v))
    })
}

// A standard dialog template ends with three empty WORD arrays (no menu,
// default dialog class, empty title). All localized controls are created on init.
#[repr(C, align(4))]
struct Template(DLGTEMPLATE, [u16; 3]);

pub(super) fn open(owner: HWND, table: Arc<Table>, private: bool) -> Result<Option<SaveTarget>> {
    if owner.is_null() || CURRENT.with_borrow(Option::is_some) {
        return Err(FAILED);
    }
    let template = Template(
        DLGTEMPLATE {
            style: WS_POPUP
                | WS_CAPTION
                | WS_SYSMENU
                | WS_CLIPCHILDREN
                | WS_THICKFRAME
                | WS_MAXIMIZEBOX
                | DS_MODALFRAME as u32,
            cx: 420,
            cy: 240,
            ..Default::default()
        },
        [0; 3],
    );
    unsafe {
        if IsWindow(owner) == 0 || GetForegroundWindow() != owner {
            return Err("请返回原窗口重新识别表格");
        }
        let module = GetModuleHandleW(null_mut());
        let class = WNDCLASSW {
            lpfnWndProc: Some(grid::proc),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: CLASS,
            hInstance: module,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(FAILED);
        }
        CURRENT.set(Some(View {
            table,
            dialog: null_mut(),
            grid: null_mut(),
            private,
            pressed: None,
            selection: Selection::default(),
            checks: Default::default(),
            follow: false,
            start: Pos::default(),
            dragging: false,
            font: null_mut(),
            export: None,
        }));
        let result = DialogBoxIndirectParamW(module, &template.0, owner, Some(dialog), 0);
        let view = CURRENT.take().ok_or(FAILED)?;
        if !view.font.is_null() {
            DeleteObject(view.font);
        }
        match result {
            1 => view.export.map(Some).ok_or(FAILED),
            0 if !view.dialog.is_null() => Ok(None),
            _ => Err(FAILED),
        }
    }
}

fn dpi(hwnd: HWND) -> i32 {
    unsafe { GetDpiForWindow(hwnd) }.clamp(96, 480) as i32
}
fn scale(v: i32, d: i32) -> i32 {
    (v * d + 48) / 96
}
fn key(vk: u16) -> bool {
    unsafe { GetKeyState(vk as i32) < 0 }
}

fn initialize(hwnd: HWND) -> bool {
    unsafe {
        let owner = GetWindow(hwnd, GW_OWNER);
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if owner.is_null()
            || GetMonitorInfoW(
                MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST),
                &mut monitor,
            ) == 0
        {
            return false;
        }
        CURRENT.with_borrow_mut(|s| {
            if let Some(v) = s {
                v.dialog = hwnd
            }
        });
        let area = monitor.rcWork;
        let d = dpi(owner);
        let width = scale(930, d).min(area.right - area.left);
        let height = scale(580, d).min(area.bottom - area.top);
        SetWindowPos(
            hwnd,
            null_mut(),
            area.left + (area.right - area.left - width) / 2,
            area.top + (area.bottom - area.top - height) / 2,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        let Some((rows, cols)) = edit(hwnd, |v| (v.table.rows.len(), v.table.columns)) else {
            return false;
        };
        let title = format!("{}    ·    {rows} × {cols}", tr("本地表格预览"));
        SetWindowTextW(hwnd, wide(&title).as_ptr());
        let child = |id: i32, class, style, text: &str| {
            CreateWindowExW(
                0,
                class,
                wide(tr(text)).as_ptr(),
                WS_CHILD | WS_VISIBLE | style,
                0,
                0,
                1,
                1,
                hwnd,
                id as HMENU,
                GetModuleHandleW(null_mut()),
                null_mut(),
            )
        };
        let grid = child(
            CELLS,
            CLASS,
            WS_TABSTOP | WS_BORDER | WS_HSCROLL | WS_VSCROLL,
            "",
        );
        const PLAIN: u32 = 0x80; // SS_NOPREFIX
        if grid.is_null()
            || child(GUIDE, w!("STATIC"), PLAIN, "拖选单元格，点行号或列标整行整列选择。粘贴纯文本时数字或公式可能被重新解释，XLSX 保留文本。").is_null()
            || child(INFO, w!("STATIC"), PLAIN | 0x4000, "").is_null()
            || child(NEXT, w!("BUTTON"), WS_TABSTOP, "").is_null()
            || child(UNIQUE, w!("BUTTON"), WS_TABSTOP, checks::unique_label()).is_null()
            || child(FOLLOW, w!("BUTTON"), WS_TABSTOP | BS_AUTOCHECKBOX as u32,
                pick("行列跟读", "Crosshair", "行欄跟讀")).is_null()
            || child(SAMPLE, w!("STATIC"), 13, "").is_null()
            || child(COPY, w!("BUTTON"), WS_TABSTOP, "复制选区 (Ctrl+C)").is_null()
            || child(SAVE_SELECTED, w!("BUTTON"), WS_TABSTOP,
                pick("导出选区 XLSX", "Save selection as XLSX", "匯出選取範圍 XLSX")).is_null()
            || child(SAVE, w!("BUTTON"), WS_TABSTOP, "导出整个 XLSX").is_null()
            || child(IDCANCEL, w!("BUTTON"), WS_TABSTOP, "关闭").is_null() {
            return false;
        }
        edit(hwnd, |v| v.grid = grid);
        set_font(hwnd);
        layout(hwnd);
        checks::refresh(hwnd);
        grid::refresh(grid, true);
        SetFocus(grid);
        true
    }
}

fn set_font(hwnd: HWND) {
    unsafe {
        let font = CreateFontW(
            -scale(14, dpi(hwnd)),
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as _,
            0,
            0,
            CLEARTYPE_QUALITY as _,
            0,
            w!("Microsoft YaHei UI"),
        );
        if font.is_null() {
            return;
        }
        let Some(old) = edit(hwnd, |v| std::mem::replace(&mut v.font, font)) else {
            DeleteObject(font);
            return;
        };
        for id in [
            GUIDE,
            INFO,
            COPY,
            SAVE_SELECTED,
            SAVE,
            IDCANCEL,
            NEXT,
            UNIQUE,
            FOLLOW,
        ] {
            SendDlgItemMessageW(hwnd, id, WM_SETFONT, font as usize, 1);
        }
        if !old.is_null() {
            DeleteObject(old);
        }
    }
}

// In narrow dialogs put both selection actions together above Save all/Close.
fn action_layout(width: i32, d: i32) -> (i32, i32) {
    let gap = scale(10, d);
    let cols = if width < scale(4 * 166, d) + 3 * gap {
        2
    } else {
        4
    };
    let button = ((width - gap * (cols - 1)) / cols).clamp(1, scale(180, d));
    (cols, button)
}

#[test]
fn selection_and_full_export_controls_fit_narrow_and_wide_dialogs() {
    for d in [96, 120, 144, 168, 192, 240, 480] {
        for logical in [346, 460, 660, 690, 697, 890, 1600] {
            let width = scale(logical, d);
            let (cols, button) = action_layout(width, d);
            assert_eq!(cols, if logical < 694 { 2 } else { 4 });
            assert!(button >= scale(164, d));
            assert!(button * cols + (cols - 1) * scale(10, d) <= width);
        }
    }
}

// Reserve a legible source excerpt before splitting the row into buttons.
// With three equal buttons computed first, the excerpt could end up 0 px wide.
struct CheckRow {
    button: i32,
    sample_offset: i32,
    extra_height: i32,
}

fn check_layout(width: i32, d: i32, samples: bool) -> CheckRow {
    let gap = scale(10, d);
    let minimum = scale(128, d);
    let inline = samples && width >= 3 * (scale(112, d) + gap) + minimum;
    let available = width - 2 * gap - if inline { minimum + gap } else { 0 };
    let button = (available / 3).min(scale(165, d)).max(1);
    CheckRow {
        button,
        sample_offset: if inline { 3 * (button + gap) } else { 0 },
        extra_height: if samples && !inline { scale(38, d) } else { 0 },
    }
}

#[test]
fn sample_keeps_space_in_narrow_dialogs_without_wasting_a_row_on_clean_tables() {
    for d in [96, 120, 144, 168, 192, 240, 480] {
        for logical in [346, 460, 492, 495, 520, 660, 890, 1600] {
            let width = scale(logical, d);
            let gap = scale(10, d);
            let row = check_layout(width, d, true);
            assert!(row.button >= scale(107, d));
            assert!(width - row.sample_offset >= scale(128, d));
            if row.extra_height == 0 {
                assert!(row.sample_offset >= 3 * row.button + 3 * gap);
            } else {
                assert_eq!(row.sample_offset, 0);
                assert!(row.extra_height > scale(34, d));
            }
            let clean = check_layout(width, d, false);
            assert_eq!(clean.extra_height, 0);
            assert!(clean.button * 3 + 2 * gap <= width);
        }
    }
}

fn layout(hwnd: HWND) {
    let Some((grid, samples)) =
        edit(hwnd, |v| (v.grid, !v.table.review.samples.is_empty())).filter(|(g, _)| !g.is_null())
    else {
        return;
    };
    unsafe {
        let mut area = RECT::default();
        GetClientRect(hwnd, &mut area);
        let d = dpi(hwnd);
        let px = |n| scale(n, d);
        let gap = px(10);
        let width = (area.right - gap * 2).max(1);
        let (cols, button) = action_layout(width, d);
        let bottom = area.bottom - gap - px(34);
        let row = check_layout(width, d, samples);
        let guide = if width >= px(660) {
            px(46)
        } else if row.extra_height > 0 && area.bottom < px(390) {
            px(54)
        } else {
            px(68)
        };
        let info = bottom - (4 / cols - 1) * (px(34) + gap) - gap - px(23);
        let checks = info - px(43) - row.extra_height;
        MoveWindow(GetDlgItem(hwnd, GUIDE), gap, gap, width, guide, 1);
        MoveWindow(
            grid,
            gap,
            guide + gap,
            width,
            (checks - guide - gap * 2).max(1),
            1,
        );
        let bw = row.button;
        MoveWindow(GetDlgItem(hwnd, NEXT), gap, checks, bw, px(34), 1);
        MoveWindow(
            GetDlgItem(hwnd, UNIQUE),
            2 * gap + bw,
            checks,
            bw,
            px(34),
            1,
        );
        MoveWindow(
            GetDlgItem(hwnd, FOLLOW),
            3 * gap + 2 * bw,
            checks,
            bw,
            px(34),
            1,
        );
        MoveWindow(
            GetDlgItem(hwnd, SAMPLE),
            gap + row.sample_offset,
            checks + row.extra_height,
            if samples {
                width - row.sample_offset
            } else {
                0
            },
            px(34),
            1,
        );
        MoveWindow(GetDlgItem(hwnd, INFO), gap, info, width, px(23), 1);
        for (i, id) in [IDCANCEL, SAVE, SAVE_SELECTED, COPY]
            .into_iter()
            .enumerate()
        {
            let n = i as i32;
            MoveWindow(
                GetDlgItem(hwnd, id),
                gap + width - button - (button + gap) * (n % cols),
                bottom - (px(34) + gap) * (n / cols),
                button,
                px(34),
                1,
            );
        }
    }
}

fn notice(dialog: HWND, message: &str) {
    unsafe {
        SetDlgItemTextW(dialog, INFO, wide(message).as_ptr());
    }
}

fn copy(dialog: HWND, prior: (u32, HWND)) -> Result<()> {
    let (table, rect, private) = edit(dialog, |v| {
        (v.table.clone(), v.selection.range(&v.table), v.private)
    })
    .ok_or(FAILED)?;
    let text = table.tsv(rect)?;
    let private = private || key(VK_SHIFT);
    if text.formula {
        let warning =
            tr("选区含可能被执行的公式。仅在信任内容时复制原文。也可以取消并导出文本型 XLSX。");
        if unsafe {
            MessageBoxW(
                dialog,
                wide(warning).as_ptr(),
                wide(tr("复制表格原文")).as_ptr(),
                MB_ICONWARNING | MB_OKCANCEL | MB_DEFBUTTON2,
            )
        } != IDOK
        {
            return Ok(());
        }
    }
    if !edit(dialog, |v| v.selection.range(&v.table) == rect).unwrap_or(false) {
        return Err("窗口已切换，未复制");
    }
    crate::surface::copy_table_cells(dialog, &text.value, prior, private)?;
    notice(
        dialog,
        &format!(
            "{}    ·    {}",
            rect.address(),
            tr("选区已复制为制表符分隔文本")
        ),
    );
    Ok(())
}

fn choose(dialog: HWND, selected: bool) -> Result<bool> {
    // Do not keep a thread-local borrow across the modal file picker.
    let (table, selection) = edit(dialog, |v| {
        (
            v.table.clone(),
            selected.then(|| v.selection.range(&v.table)),
        )
    })
    .ok_or(FAILED)?;
    if let Some(rect) = selection {
        table.check_selection(rect)?;
    }
    let Some(path) = file::choose_format(dialog, "xlsx")? else {
        return Ok(false);
    };
    edit(dialog, |v| {
        if !Arc::ptr_eq(&table, &v.table)
            || selection.is_some_and(|rect| rect != v.selection.range(&v.table))
        {
            return Err("请返回原窗口重新识别表格");
        }
        v.export = Some(SaveTarget {
            path,
            source: Arc::downgrade(&table),
            selection,
        });
        Ok(true)
    })
    .ok_or(FAILED)?
}

fn command(dialog: HWND, id: i32) {
    unsafe {
        if id == IDCANCEL {
            EndDialog(dialog, 0);
            return;
        }
        if GetForegroundWindow() != dialog || IsWindowEnabled(dialog) == 0 {
            return;
        }
        let result = match id {
            FOLLOW => {
                let checked = SendDlgItemMessageW(dialog, FOLLOW, BM_GETCHECK, 0, 0) == 1;
                if let Some(grid) = edit(dialog, |v| {
                    v.follow = checked;
                    v.grid
                }) {
                    InvalidateRect(grid, null_mut(), 0);
                }
                Ok(())
            }
            NEXT | UNIQUE => {
                checks::command(dialog, id);
                Ok(())
            }
            SAVE | SAVE_SELECTED => match choose(dialog, id == SAVE_SELECTED) {
                Ok(true) => {
                    EndDialog(dialog, 1);
                    return;
                }
                Ok(false) => Ok(()),
                Err(reason) => Err(reason),
            },
            COPY => {
                let prior = edit(dialog, |v| v.pressed.take())
                    .flatten()
                    .unwrap_or_else(|| (GetClipboardSequenceNumber(), GetClipboardOwner()));
                copy(dialog, prior)
            }
            _ => return,
        };
        if let Err(error) = result {
            notice(dialog, tr(error));
        }
        SetFocus(GetDlgItem(dialog, CELLS));
    }
}

unsafe extern "system" fn dialog(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    unsafe {
        match msg {
            WM_INITDIALOG => {
                if !initialize(hwnd) {
                    EndDialog(hwnd, -1);
                }
                return 0;
            }
            WM_GETMINMAXINFO if lp != 0 => {
                let bounds = &mut *(lp as *mut MINMAXINFO);
                let d = dpi(hwnd);
                bounds.ptMinTrackSize.x = scale(384, d);
                bounds.ptMinTrackSize.y = scale(406, d);
            }
            WM_SIZE => layout(hwnd),
            WM_DPICHANGED => {
                set_font(hwnd);
                layout(hwnd);
                grid::refresh(GetDlgItem(hwnd, CELLS), true);
                return 0;
            }
            WM_PARENTNOTIFY if wp & 0xffff == WM_LBUTTONDOWN as usize => {
                let p = POINT {
                    x: lp as i16 as i32,
                    y: (lp >> 16) as i16 as i32,
                };
                let prior = (ChildWindowFromPoint(hwnd, p) == GetDlgItem(hwnd, COPY))
                    .then(|| (GetClipboardSequenceNumber(), GetClipboardOwner()));
                edit(hwnd, |v| v.pressed = prior);
                return 0;
            }
            WM_CLOSE => command(hwnd, IDCANCEL),
            WM_DRAWITEM if wp == SAMPLE as usize && lp != 0 => {
                let item = &*(lp as *const windows_sys::Win32::UI::Controls::DRAWITEMSTRUCT);
                checks::paint(hwnd, item.hDC, &item.rcItem);
            }
            WM_COMMAND if (wp >> 16) == BN_CLICKED as usize => command(hwnd, (wp & 0xffff) as i32),
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                SendDlgItemMessageW(hwnd, CELLS, msg, wp, lp);
            }
            _ => return 0,
        }
    }
    1
}
