//! More → explicit slot. Menu commands never dispatch a drawing, network or
//! file action. The active canvas keeps its original pixels and undo state.
use super::*;
use crate::settings::pinned_tools::Extra;
use platform_win::locale::pick;

const FIRST: usize = 0x1000;
const RESET: usize = FIRST + 0x200;

#[derive(Default, Clone, Copy, PartialEq)]
pub(super) struct Layout {
    pub slots: Slots,
    pub disabled: [Option<Action>; 2],
}

impl Layout {
    pub(super) fn current(editor: &Editor) -> Self {
        let slots = editor.pinned_tools;
        let disabled = [0, 1].map(|i| slots.get(i).map(action).filter(|a| editor.disabled(*a)));
        Self { slots, disabled }
    }
}

pub(super) fn action(tool: Extra) -> Action {
    match tool {
        Extra::Table => Action::Table,
        Extra::Mosaic => Action::Pick(Tool::Mosaic),
        Extra::Privacy => Action::Privacy,
        Extra::Pen => Action::Pick(Tool::Pen),
        Extra::Highlighter => Action::Pick(Tool::Highlight),
        Extra::Ellipse => Action::Pick(Tool::Ellipse),
        Extra::Line => Action::Pick(Tool::Line),
        Extra::Number => Action::Pick(Tool::Serial),
        Extra::Watermark => Action::Pick(Tool::Watermark),
        Extra::Lens => Action::Pick(Tool::Lens),
        Extra::Picker => Action::Sample,
        Extra::Palette => Action::Palette,
        Extra::Long => Action::Long,
        Extra::RegionVideo => Action::RecordRegion,
        Extra::Qr => Action::Qr,
        Extra::Annotate => Action::Annotate,
        Extra::DocumentMenu => Action::ConvertMenu,
        Extra::Pdf => Action::Pdf,
        Extra::Style => Action::OutputStyle,
        Extra::LivePin => Action::LivePin,
        Extra::Translate => Action::Translate,
        Extra::ImageTranslate => Action::ImageTranslate,
        Extra::Redo => Action::Redo,
    }
}

fn available(tool: Extra, mode: Mode, picker: bool) -> bool {
    mode.available(action(tool)) && (picker || tool != Extra::Picker)
}

fn choice(id: usize, slots: Slots, mode: Mode, picker: bool) -> Option<Slots> {
    if id == RESET {
        return Some(Slots::default());
    }
    let n = id.checked_sub(FIRST)?;
    let tool = match n as u8 {
        0 => None,
        id => Some(Extra::from_id(id).filter(|&v| available(v, mode, picker))?),
    };
    slots.replace(n >> 8, tool)
}

pub(super) fn append(root: HMENU, slots: Slots, mode: Mode, picker: bool) {
    unsafe {
        let empty = pick("不固定", "None", "不固定");
        AppendMenuW(root, MF_SEPARATOR, 0, std::ptr::null());
        for index in 0..2 {
            let current = slots.get(index);
            let menu = CreatePopupMenu();
            if menu.is_null() {
                continue;
            }
            let base = FIRST + index * 256;
            let flags = if current.is_none() {
                MF_CHECKED
            } else {
                MF_STRING
            };
            AppendMenuW(menu, flags, base, wide(empty).as_ptr());
            for (tool, title) in Extra::CHOICES {
                if !available(tool, mode, picker) || slots.get(1 - index) == Some(tool) {
                    continue;
                }
                let flags = if current == Some(tool) {
                    MF_CHECKED
                } else {
                    MF_STRING
                };
                AppendMenuW(menu, flags, base + tool as usize, wide(tr(title)).as_ptr());
            }
            let label = format!(
                "{} {} · {}",
                pick("固定到首栏", "Pin to toolbar", "固定至首列"),
                index + 1,
                current.map_or(empty, |v| tr(v.label()))
            );
            if AppendMenuW(root, MF_POPUP, menu as usize, wide(&label).as_ptr()) == 0 {
                DestroyMenu(menu);
            }
        }
        if slots != Slots::default() {
            let label = pick("恢复默认精简栏", "Reset compact toolbar", "還原預設精簡列");
            AppendMenuW(root, MF_STRING, RESET, wide(label).as_ptr());
        }
    }
}

pub(super) fn apply(hwnd: HWND, id: usize, slots: Slots, mode: Mode, picker: bool) {
    let Some(next) = choice(id, slots, mode, picker) else {
        return;
    };
    save(hwnd, slots, next);
}

pub(super) fn save(hwnd: HWND, slots: Slots, next: Slots) {
    let current = Slots::load();
    let update = if current != slots {
        crate::tools::surface_notice(pick(
            "固定工具已更改，请重新选择",
            "Pinned tools changed. Choose again.",
            "固定工具已變更，請重新選擇",
        ));
        current
    } else if next == slots {
        return;
    } else if next.save() {
        next
    } else {
        crate::tools::surface_notice("无法保存截图设置");
        return;
    };
    let changed = CANVASES.with_borrow_mut(|all| {
        let Some(c) = all.get_mut(&hwnd) else {
            return false;
        };
        if c.editor.pinned_tools != slots || !c.editor.simple_toolbar {
            return false;
        }
        c.editor.pinned_tools = update;
        c.editor.hover_tool = None;
        c.editor.keyboard_tool = None;
        true
    });
    if changed {
        if !reannotate::shape(hwnd) {
            // A failed region change must not leave invisible hit targets.
            CANVASES.with_borrow_mut(|all| {
                if let Some(c) = all.get_mut(&hwnd) {
                    c.editor.pinned_tools = slots;
                }
            });
            reannotate::shape(hwnd);
            crate::tools::surface_notice(pick(
                "已保存固定工具，下次打开编辑器生效",
                "Pins saved. Reopen the editor to use them.",
                "已儲存固定工具，下次開啟編輯器生效",
            ));
        }
        unsafe { InvalidateRect(hwnd, null_mut(), 0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_cannot_pin_unavailable_or_duplicate_tools() {
        let empty = Slots::default();
        let a = FIRST + Extra::Table as usize;
        let one = choice(a, empty, Mode::Capture, true).unwrap();
        assert!(choice(a + 256, one, Mode::Capture, true).is_none());
        assert!(choice(FIRST + Extra::Picker as usize, one, Mode::Capture, false).is_none());
        for mode in [Mode::History, Mode::Pin] {
            for tool in [Extra::LivePin, Extra::Long, Extra::RegionVideo] {
                assert!(choice(FIRST + tool as usize, one, mode, true).is_none());
            }
        }
        assert_eq!(choice(FIRST, one, Mode::Pin, true), Some(empty));
        assert_eq!(choice(RESET, one, Mode::Pin, true), Some(empty));
        assert!(choice(2, one, Mode::Pin, true).is_none());
        assert!(choice(RESET + 1, one, Mode::Pin, true).is_none());
    }

    #[test]
    fn pinned_tools_move_once_across_modes_and_widths_with_original_labels() {
        for mode in [Mode::Capture, Mode::Board, Mode::Pin, Mode::History] {
            for (width, height) in [(320, 100), (500, 240), (1366, 720)] {
                let area = Area {
                    x: 0,
                    y: 0,
                    w: width,
                    h: height,
                };
                for picker in [false, true] {
                    let default = strip(
                        area,
                        area,
                        picker,
                        Tool::Select,
                        34,
                        Some(Layout::default()),
                        mode,
                    );
                    for (tool, title) in Extra::CHOICES {
                        let slots = Slots::default().replace(0, Some(tool)).unwrap();
                        let pins = Layout {
                            slots,
                            ..Layout::default()
                        };
                        let layout = strip(area, area, picker, Tool::Select, 34, Some(pins), mode);
                        let count = |layout: &Strip, action| {
                            layout.items.iter().filter(|v| v.0 == action).count()
                                + layout.overflow.iter().filter(|v| v.0 == action).count()
                        };
                        for &(command, _) in TOOLS.iter().chain(mode.output()).chain(EXTRA) {
                            assert_eq!(
                                count(&layout, command),
                                count(&default, command),
                                "{title}"
                            );
                        }
                        assert_eq!(
                            count(&layout, action(tool)),
                            usize::from(available(tool, mode, picker))
                        );
                        if width == 1366 && available(tool, mode, picker) {
                            let row = layout.items.iter().find(|v| v.0 == action(tool)).unwrap();
                            assert_eq!(row.1, title);
                        }
                    }
                }
            }
        }
    }
}
