//! Native menu objects and memory bitmaps only. Never call track() or
//! create a host window, shell icon, pin or real clipboard item.
use super::*;
use platform_win::appearance::Tones;

struct Sample {
    root: HMENU,
    child: HMENU,
}

impl Sample {
    fn new() -> Self {
        unsafe {
            let root = CreatePopupMenu();
            let child = CreatePopupMenu();
            assert!(!root.is_null() && !child.is_null());
            for (menu, flags, cmd, text) in [
                (root, MF_STRING, 1usize, "复制图片\tCtrl+C"),
                (root, MF_STRING, 2, "保存图片…\tCtrl+S"),
                (root, MF_CHECKED, 3, "窗口置顶"),
                (root, MF_GRAYED, 4, "识字转待办"),
                (root, MF_SEPARATOR, 0, ""),
                (root, MF_POPUP, child as usize, "透明度"),
                (root, MF_STRING, 7, "关闭贴图\tEsc"),
                (child, MF_STRING, 31, "&Alpha && Beta"),
                (child, MF_CHECKED, 32, "Always"),
                (child, MF_DISABLED, 33, "&Disabled"),
                (child, MF_STRING, 34, "E&xit"),
            ] {
                assert_ne!(AppendMenuW(menu, flags, cmd, wide(text).as_ptr()), 0);
            }
            Self { root, child }
        }
    }

    fn style(&self, dpi: i32, dark: bool, compact: bool) -> Rc<Menu> {
        let theme = ToolbarTheme::new(Tones::resolve(dark, 0x165cb8), 12, compact);
        Rc::new(Menu::prepare(null_mut(), self.root, dpi, theme).unwrap())
    }
}

impl Drop for Sample {
    fn drop(&mut self) {
        assert_ne!(unsafe { DestroyMenu(self.root) }, 0);
    }
}

fn info(menu: HMENU, index: u32) -> MENUITEMINFOW {
    let mut i = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as u32,
        fMask: MIIM_DATA | MIIM_FTYPE | MIIM_ID | MIIM_STATE | MIIM_SUBMENU,
        ..Default::default()
    };
    assert_ne!(unsafe { GetMenuItemInfoW(menu, index, 1, &mut i) }, 0);
    i
}

#[test]
fn native_popup_keeps_command_ids_nested_tracking_mnemonics_and_accessible_labels() {
    let menus = Sample::new();
    let style = menus.style(120, false, false);
    assert!(style.install());
    assert_eq!(style.rows.len(), 11);
    assert_eq!(info(menus.root, 5).hSubMenu, menus.child);
    assert_eq!(info(menus.root, 6).wID, 7);
    assert_eq!(info(menus.child, 1).wID, 32);
    assert_ne!(info(menus.child, 1).fState & MFS_CHECKED, 0);
    assert_ne!(info(menus.child, 2).fState & MFS_DISABLED, 0);
    let item = info(menus.child, 0);
    assert_ne!(item.fType & MFT_OWNERDRAW, 0);
    let row = &style.rows[7];
    assert_eq!(item.dwItemData, row.data());
    let access = unsafe { &*(item.dwItemData as *const MSAAMENUINFO) };
    assert_eq!(access.dwMSAASignature, MSAA_MENU_SIG as u32);
    assert_eq!(access.pszWText as *const u16, row.label.as_ptr());
    let label = unsafe { std::slice::from_raw_parts(access.pszWText, access.cchWText as usize) };
    assert_eq!(String::from_utf16(label).unwrap(), "Alpha & Beta");
    assert_eq!(
        style.mnemonic(menus.child, b'a' as u16),
        Some((MNC_SELECT << 16) as isize)
    );
    assert_eq!(
        style.mnemonic(menus.child, b'X' as u16),
        Some(((MNC_EXECUTE << 16) | 3) as isize)
    );
    assert!(style.mnemonic(menus.child, b'd' as u16).is_none());
    assert!(style.mnemonic(menus.root, b'X' as u16).is_none());
    drop(menus);
}

#[test]
fn an_unsupported_or_changed_tree_leaves_the_system_menu_intact() {
    let menus = Sample::new();
    #[cfg(feature = "ui-test-fixtures")]
    assert!(
        Menu::prepare(
            null_mut(),
            menus.root,
            96,
            ToolbarTheme::new(Tones::sample_contrast(true), 12, false)
        )
        .is_none()
    );
    let style = menus.style(96, true, false);
    assert_ne!(unsafe { DeleteMenu(menus.child, 3, MF_BYPOSITION) }, 0);
    assert!(!style.install());
    let first = info(menus.root, 0);
    assert_eq!(
        (first.fType, first.dwItemData, first.wID),
        (MFT_STRING, 0, 1)
    );
    assert_eq!(info(menus.root, 5).hSubMenu, menus.child);
    let mut buf = [0u16; 80];
    let n = unsafe { GetMenuStringW(menus.root, 0, buf.as_mut_ptr(), 80, MF_BYPOSITION) };
    assert_eq!(
        String::from_utf16(&buf[..n as usize]).unwrap(),
        "复制图片\tCtrl+C"
    );
    let other = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as u32,
        fMask: MIIM_DATA,
        dwItemData: 123,
        ..Default::default()
    };
    assert_ne!(unsafe { SetMenuItemInfoW(menus.root, 0, 1, &other) }, 0);
    assert!(Menu::prepare(null_mut(), menus.root, 96, ToolbarTheme::default()).is_none());
    assert_eq!(info(menus.root, 0).dwItemData, 123);
    drop(menus);
}

fn draw(style: &Rc<Menu>, dc: HDC, width: i32, inset: i32) {
    let saved = unsafe { SaveDC(dc) };
    assert_ne!(saved, 0);
    ACTIVE.set(Some(style.clone()));
    let mut y = inset;
    for (n, row) in style.rows[..7].iter().enumerate() {
        let mut measure = MEASUREITEMSTRUCT {
            CtlType: ODT_MENU,
            itemData: row.data(),
            ..Default::default()
        };
        let param = (&raw mut measure) as isize;
        assert_eq!(
            unsafe { message(null_mut(), WM_MEASUREITEM, 0, param) },
            Some(1)
        );
        assert_eq!(
            (measure.itemWidth as i32, measure.itemHeight as i32),
            (row.width, row.height)
        );
        measure.itemData = 1;
        let param = (&raw mut measure) as isize;
        assert_eq!(
            unsafe { message(null_mut(), WM_MEASUREITEM, 0, param) },
            None
        );
        let r = RECT {
            left: inset,
            top: y,
            right: width - inset,
            bottom: y + row.height,
        };
        let item = DRAWITEMSTRUCT {
            CtlType: ODT_MENU,
            hwndItem: row.parent,
            itemState: if n == 1 { ODS_SELECTED } else { 0 },
            itemData: row.data(),
            hDC: dc,
            rcItem: r,
            ..Default::default()
        };
        assert_eq!(
            unsafe { message(null_mut(), WM_DRAWITEM, 0, (&raw const item) as isize) },
            Some(1)
        );
        if n == 1 {
            let sample = |x, y| unsafe { GetPixel(dc, x, y) };
            let t = style.theme.tones;
            assert_eq!(sample(inset, y), colorref(t.surface));
            assert_eq!(
                sample(inset + px(11, style.dpi), y + row.height / 2),
                colorref(t.selected)
            );
            let shades: std::collections::BTreeSet<_> = (0..px(12, style.dpi))
                .flat_map(|x| (0..px(9, style.dpi)).map(move |v| sample(inset + x, r.top + v)))
                .collect();
            assert!(shades.len() > 3, "{}", shades.len());
        }
        y += row.height;
    }
    ACTIVE.set(None);
    unsafe {
        RestoreDC(dc, saved);
    }
}

#[test]
fn native_popup_draws_the_final_row_at_every_dpi_without_touching_neighbors() {
    for (dpi, dark, compact) in [
        (96, false, false),
        (120, true, false),
        (144, false, true),
        (192, true, true),
    ] {
        let menus = Sample::new();
        let style = menus.style(dpi, dark, compact);
        assert!(style.install());
        let inset = px(5, dpi);
        let width = style.rows[..7].iter().map(|r| r.width).max().unwrap() + 2 * inset;
        let height = style.rows[..7].iter().map(|r| r.height).sum::<i32>() + 2 * inset;
        crate::surface::paint_sample(&format!("native-menu-{dpi}"), width, height, |dc| {
            let outside = unsafe { GetPixel(dc, 0, 0) };
            draw(&style, dc, width, inset);
            for (x, y) in [
                (inset - 1, inset),
                (width - inset, inset),
                (inset, height - inset),
                (inset, inset - 1),
            ] {
                assert_eq!(unsafe { GetPixel(dc, x, y) }, outside);
            }
        });
        drop(menus);
    }
}

#[test]
#[ignore = "Release timings of private menu objects and a memory DC. No window or tracking"]
fn popup_paint_times() {
    for dpi in [96, 144] {
        let (frame, _) = unsafe { MemoryBitmap::dib32(null_mut(), 800, 600) }.unwrap();
        let mut samples = [Vec::new(), Vec::new(), Vec::new()];
        for n in 0..180 {
            let menus = Sample::new();
            let start = std::time::Instant::now();
            let style = menus.style(dpi, n % 2 == 1, false);
            assert!(style.install());
            ACTIVE.set(Some(style.clone()));
            let prepare = start.elapsed();
            let width = style.rows[..7].iter().map(|r| r.width).max().unwrap();
            let draw_rows = |range: std::ops::Range<usize>, hot: usize| {
                let mut y = 0;
                for (index, row) in style.rows[range].iter().enumerate() {
                    let item = DRAWITEMSTRUCT {
                        CtlType: ODT_MENU,
                        hwndItem: row.parent,
                        itemState: if index == hot { ODS_SELECTED } else { 0 },
                        itemData: row.data(),
                        hDC: frame.dc(),
                        rcItem: RECT {
                            left: 0,
                            top: y,
                            right: width,
                            bottom: y + row.height,
                        },
                        ..Default::default()
                    };
                    assert_eq!(
                        unsafe { message(null_mut(), WM_DRAWITEM, 0, (&raw const item) as isize) },
                        Some(1)
                    );
                    y += row.height;
                }
                assert_ne!(unsafe { GdiFlush() }, 0);
            };
            let at = std::time::Instant::now();
            draw_rows(0..7, 0);
            let first = at.elapsed();
            let at = std::time::Instant::now();
            draw_rows(0..2, 1);
            let hover = at.elapsed();
            if n >= 20 {
                for (bucket, t) in samples.iter_mut().zip([prepare, first, hover]) {
                    bucket.push(t.as_nanos());
                }
            }
            drop(menus);
            ACTIVE.set(None);
        }
        for (name, values) in ["setup", "first", "hover"]
            .into_iter()
            .zip(samples.iter_mut())
        {
            values.sort_unstable();
            println!(
                "popup_us,{dpi},{name},{},{:.2},{:.2}",
                values.len(),
                values[79] as f64 / 1000.,
                values[151] as f64 / 1000.
            );
        }
    }
}
