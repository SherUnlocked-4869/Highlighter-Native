use super::*;

pub(super) struct Row {
    pub parent: HMENU,
    index: u32,
    kind: u32,
    pub label: Vec<u16>,
    pub hint: Vec<u16>,
    pub hint_width: i32,
    pub width: i32,
    pub height: i32,
    pub submenu: bool,
    pub checked: bool,
    pub disabled: bool,
    key: Option<char>,
    accessible: MSAAMENUINFO,
}

impl Row {
    pub fn data(&self) -> usize {
        std::ptr::addr_of!(self.accessible) as usize
    }

    pub fn separator(&self) -> bool {
        self.kind & MFT_SEPARATOR != 0
    }

    pub fn apply(&self, custom: bool) -> bool {
        let info = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_FTYPE | MIIM_DATA,
            fType: if custom {
                self.kind | MFT_OWNERDRAW
            } else {
                self.kind
            },
            dwItemData: if custom { self.data() } else { 0 },
            ..Default::default()
        };
        unsafe { SetMenuItemInfoW(self.parent, self.index, 1, &info) != 0 }
    }
}

// Resource labels can use &X for a mnemonic; application names escape a
// literal ampersand as &&. Accelerators after a tab stay right aligned.
fn caption(text: &str) -> (String, Option<char>) {
    let mut chars = text.chars();
    let mut label = String::new();
    let mut key = None;
    while let Some(c) = chars.next() {
        if c == '&' {
            match chars.next() {
                Some('&') | None => label.push('&'),
                Some(k) => {
                    key = Some(k);
                    label.push(k);
                }
            }
        } else {
            label.push(c);
        }
    }
    let key = key.or_else(|| label.chars().next().filter(|v| v.is_alphanumeric()));
    (label, key)
}

type Tree = (Box<[Row]>, Vec<(HMENU, MENUINFO)>);

pub(super) fn collect(root: HMENU, dpi: i32, compact: bool) -> Option<Tree> {
    let (dc, _) = unsafe { MemoryBitmap::dib32(null_mut(), 1, 1) }?;
    let text = UiText::new(dc.dc(), px(13, dpi));
    let mut rows = Vec::new();
    let mut levels = Vec::new();
    let mut pending = vec![root];
    let dip = |v| px(v, dpi);
    while let Some(parent) = pending.pop() {
        let count = unsafe { GetMenuItemCount(parent) };
        // Unknown or unbounded trees always use the stock renderer.
        if count <= 0
            || rows.len() + count as usize > 512
            || levels.iter().any(|(h, _)| *h == parent)
        {
            return None;
        }
        let mut style = MENUINFO {
            cbSize: size_of::<MENUINFO>() as u32,
            fMask: MIM_BACKGROUND | MIM_STYLE,
            ..Default::default()
        };
        if unsafe { GetMenuInfo(parent, &mut style) } == 0 {
            return None;
        }
        levels.push((parent, style));
        for index in 0..count as u32 {
            let mut buf = [0u16; 1024];
            let mut info = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_FTYPE
                    | MIIM_STRING
                    | MIIM_SUBMENU
                    | MIIM_STATE
                    | MIIM_DATA
                    | MIIM_CHECKMARKS
                    | MIIM_BITMAP,
                cch: buf.len() as u32,
                dwTypeData: buf.as_mut_ptr(),
                ..Default::default()
            };
            if unsafe { GetMenuItemInfoW(parent, index, 1, &mut info) } == 0
                || info.dwItemData != 0
                || info.fType & !MFT_SEPARATOR != 0
                || !info.hbmpItem.is_null()
                || !info.hbmpChecked.is_null()
                || !info.hbmpUnchecked.is_null()
                || info.cch as usize >= buf.len() - 1
            {
                return None;
            }
            let separator = info.fType & MFT_SEPARATOR != 0;
            let submenu = !info.hSubMenu.is_null();
            if submenu {
                pending.push(info.hSubMenu);
            }
            let value = String::from_utf16(&buf[..info.cch as usize]).ok()?;
            let (name, hint) = value.split_once('\t').unwrap_or((&value, ""));
            let (title, key) = caption(name);
            if title.is_empty() && !separator {
                return None;
            }
            let mut label = wide(&title);
            let hint = wide(hint);
            let hint_width = if hint.len() > 1 {
                text.measure(&hint)?.cx
            } else {
                0
            };
            let width = if separator {
                1
            } else {
                let gap = if hint_width > 0 { dip(22) } else { 0 };
                let content = text.measure(&label)?.cx + hint_width + gap;
                (content + dip(52)).clamp(dip(164), dip(540))
            };
            let height = dip(if separator {
                9
            } else if compact {
                28
            } else {
                31
            });
            // label owns this nul-terminated allocation until after DestroyMenu.
            let accessible = MSAAMENUINFO {
                dwMSAASignature: MSAA_MENU_SIG as u32,
                cchWText: label.len() as u32 - 1,
                pszWText: label.as_mut_ptr(),
            };
            rows.push(Row {
                parent,
                index,
                kind: info.fType,
                label,
                hint,
                hint_width,
                width,
                height,
                submenu,
                checked: info.fState & MFS_CHECKED != 0,
                disabled: info.fState & MFS_DISABLED != 0,
                key,
                accessible,
            });
        }
    }
    Some((rows.into_boxed_slice(), levels))
}

impl Menu {
    pub(super) fn mnemonic(&self, level: HMENU, unit: u16) -> Option<isize> {
        if !self.levels.iter().any(|&(h, _)| h == level) {
            return None;
        }
        let pressed = char::from_u32(unit as u32)?;
        let mut matches = self.rows.iter().filter(|row| {
            row.parent == level
                && !row.disabled
                && !row.separator()
                && row.key.is_some_and(|c| c.eq_ignore_ascii_case(&pressed))
        });
        let first = matches.next()?;
        let (index, verb) = if let Some(second) = matches.next() {
            let mut previous = first;
            let mut index = first.index;
            for item in std::iter::once(second).chain(matches) {
                if unsafe { GetMenuState(level, previous.index, MF_BYPOSITION) } & MF_HILITE != 0 {
                    index = item.index;
                    break;
                }
                previous = item;
            }
            (index, MNC_SELECT)
        } else {
            (first.index, MNC_EXECUTE)
        };
        Some((index | (verb << 16)) as isize)
    }
}
