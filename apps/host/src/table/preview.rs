//! Native, owned review dialog shared by the capture editor and the clipboard.
//! Keep the same sparse cells alive until the user closes or chooses a path.
use super::{Result, SaveTarget, Table, file, selection::*, xlsx};
use crate::surface::UiText;
use platform_win::{
    appearance::{ToolbarTheme, colorref},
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
mod chrome;
mod grid;
mod layout;
#[cfg(test)]
mod samples;
use layout::layout;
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

fn caption(id: i32) -> &'static str {
    match id {
        GUIDE => pick(
            "拖选单元格，点击行号或列标整选。粘贴时数字或公式可能被重新解释，XLSX 保留原文。",
            "Drag to select, or click a row or column header. Pasting may reinterpret numbers or formulas. XLSX keeps the original text.",
            "拖選儲存格，點擊列號或欄標整選。貼上時數字或公式可能被重新解讀，XLSX 保留原文。",
        ),
        UNIQUE => checks::unique_label(),
        FOLLOW => pick("行列跟读", "Crosshair", "行欄跟讀"),
        COPY => tr("复制选区 (Ctrl+C)"),
        SAVE_SELECTED => pick(
            "导出选区 XLSX",
            "Save selection as XLSX",
            "匯出選取範圍 XLSX",
        ),
        SAVE => tr("导出整个 XLSX"),
        IDCANCEL => tr("关闭"),
        _ => "",
    }
}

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
    theme: ToolbarTheme,
    hover: Option<i32>,
    export: Option<SaveTarget>,
}

impl View {
    fn new(table: Arc<Table>, private: bool) -> Self {
        Self {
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
            theme: ToolbarTheme::default(),
            hover: None,
            export: None,
        }
    }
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
        CURRENT.set(Some(View::new(table, private)));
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
        chrome::sync_theme(hwnd);
        let title = format!("{}    ·    {rows} × {cols}", tr("本地表格预览"));
        SetWindowTextW(hwnd, wide(&title).as_ptr());
        let child = |id: i32, class, style, text: &str| {
            CreateWindowExW(
                0,
                class,
                wide(text).as_ptr(),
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
        let grid = child(CELLS, CLASS, WS_TABSTOP | WS_HSCROLL | WS_VSCROLL, "");
        if grid.is_null() {
            return false;
        }
        const SS_OWNERDRAW: u32 = 13;
        for id in [GUIDE, INFO, SAMPLE] {
            if child(id, w!("STATIC"), SS_OWNERDRAW, caption(id)).is_null() {
                return false;
            }
        }
        for id in [NEXT, UNIQUE, FOLLOW, COPY, SAVE_SELECTED, SAVE, IDCANCEL] {
            // Retain the native checkbox state for keyboard and UI Automation.
            let kind = if id == FOLLOW {
                BS_AUTOCHECKBOX
            } else {
                BS_OWNERDRAW
            };
            let button = child(id, w!("BUTTON"), WS_TABSTOP | kind as u32, caption(id));
            if button.is_null() || !chrome::track(button, id) {
                return false;
            }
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

fn ui_font(d: i32) -> HFONT {
    unsafe {
        CreateFontW(
            -scale(13, d),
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
            ANTIALIASED_QUALITY as _,
            0,
            w!("Microsoft YaHei UI"),
        )
    }
}

fn set_font(hwnd: HWND) {
    unsafe {
        let font = ui_font(dpi(hwnd));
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

fn notice(dialog: HWND, message: &str) {
    unsafe {
        SetDlgItemTextW(dialog, INFO, wide(message).as_ptr());
        let info = GetDlgItem(dialog, INFO);
        if !info.is_null() {
            InvalidateRect(info, null_mut(), 0);
        }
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
            WM_ERASEBKGND => return 1,
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                if let Some((area, layout, theme)) = layout::current(hwnd) {
                    chrome::background(dc, area, &layout, theme);
                }
                EndPaint(hwnd, &ps);
            }
            WM_THEMECHANGED | WM_SYSCOLORCHANGE | WM_SETTINGCHANGE => {
                chrome::sync_theme(hwnd);
                layout(hwnd);
                return 0;
            }
            WM_SIZE => layout(hwnd),
            WM_DPICHANGED => {
                if lp != 0 {
                    let r = &*(lp as *const RECT);
                    SetWindowPos(
                        hwnd,
                        null_mut(),
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                set_font(hwnd);
                layout(hwnd);
                grid::refresh(GetDlgItem(hwnd, CELLS), true);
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
            WM_DRAWITEM
                if lp != 0
                    && matches!(
                        wp as i32,
                        GUIDE
                            | INFO
                            | SAMPLE
                            | NEXT
                            | UNIQUE
                            | COPY
                            | SAVE
                            | SAVE_SELECTED
                            | IDCANCEL
                    ) =>
            {
                let item = &*(lp as *const windows_sys::Win32::UI::Controls::DRAWITEMSTRUCT);
                chrome::draw_item(hwnd, item);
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
