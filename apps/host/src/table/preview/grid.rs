//! A virtual grid. Paint only visible cells, keeping headers fixed on both axes.
use super::*;

struct Layout {
    width: i32,
    height: i32,
    row: i32,
    col: i32,
    gutter: i32,
    page: Pos,
}

impl Layout {
    fn new(width: i32, height: i32, d: i32) -> Self {
        let row = scale(32, d);
        let col = scale(156, d);
        let gutter = scale(54, d);
        let page = Pos {
            row: ((height - row) / row).max(1) as usize,
            col: ((width - gutter) / col).max(1) as usize,
        };
        Self {
            width,
            height,
            row,
            col,
            gutter,
            page,
        }
    }

    fn read(hwnd: HWND) -> Self {
        let mut rect = RECT::default();
        unsafe {
            GetClientRect(hwnd, &mut rect);
        }
        Self::new(rect.right, rect.bottom, dpi(hwnd))
    }

    fn guide(&self, enabled: bool, focused: bool, start: Pos, selection: Selection) -> Option<Pos> {
        if !enabled || !focused || selection.kind != Kind::Cells {
            return None;
        }
        let p = selection.tip;
        let row = p.row.checked_sub(start.row)? as i32;
        let col = p.col.checked_sub(start.col)? as i32;
        ((row + 1) * self.row < self.height && self.gutter + col * self.col < self.width)
            .then_some(p)
    }

    fn hit(&self, start: Pos, x: i32, y: i32) -> (Kind, Pos) {
        let kind = match (x < self.gutter, y < self.row) {
            (true, true) => Kind::All,
            (true, false) => Kind::Rows,
            (false, true) => Kind::Columns,
            (false, false) => Kind::Cells,
        };
        (
            kind,
            Pos {
                row: start.row + ((y - self.row).max(0) / self.row) as usize,
                col: start.col + ((x - self.gutter).max(0) / self.col) as usize,
            },
        )
    }

    fn clamp(&self, v: &mut View) {
        v.start.row = v
            .start
            .row
            .min(v.table.rows.len().saturating_sub(self.page.row));
        v.start.col = v
            .start
            .col
            .min(v.table.columns.saturating_sub(self.page.col));
    }

    fn reveal(&self, v: &mut View) {
        let p = v.selection.tip;
        v.start.row = v
            .start
            .row
            .min(p.row)
            .max((p.row + 1).saturating_sub(self.page.row));
        v.start.col = v
            .start
            .col
            .min(p.col)
            .max((p.col + 1).saturating_sub(self.page.col));
        self.clamp(v);
    }
}

fn visible(text: &str, limit: usize) -> String {
    let mut chars = text.chars();
    let mut shown: String = chars
        .by_ref()
        .take(limit)
        .map(|c| match c {
            '\r' | '\n' => '↵',
            '\t' => '⇥',
            _ => c,
        })
        .collect();
    if chars.next().is_some() {
        shown.push('…');
    }
    shown
}

pub(super) fn refresh(grid: HWND, changed: bool) {
    if grid.is_null() {
        return;
    }
    let layout = Layout::read(grid);
    let Some((dialog, bars, detail)) = edit(grid, |v| {
        layout.clamp(v);
        let bars = [
            (SB_HORZ, v.start.col, v.table.columns, layout.page.col),
            (SB_VERT, v.start.row, v.table.rows.len(), layout.page.row),
        ];
        let detail = changed.then(|| {
            let selected = v.selection.range(&v.table);
            let cell = visible(v.table.get(v.selection.tip), 512);
            let label = checks::reason(v);
            format!(
                "{}    ·    {label}{} × {}      {cell}",
                selected.address(),
                selected.last.row - selected.first.row + 1,
                selected.last.col - selected.first.col + 1
            )
        });
        (v.dialog, bars, detail)
    }) else {
        return;
    };
    unsafe {
        for (bar, start, len, page) in bars {
            let data = SCROLLINFO {
                cbSize: size_of::<SCROLLINFO>() as u32,
                fMask: SIF_RANGE | SIF_PAGE | SIF_POS | SIF_DISABLENOSCROLL,
                nMax: len as i32 - 1,
                nPage: page as u32,
                nPos: start as i32,
                ..Default::default()
            };
            SetScrollInfo(grid, bar, &data, 1);
        }
        if let Some(detail) = detail {
            notice(dialog, &detail);
            let sample = GetDlgItem(dialog, SAMPLE);
            if !sample.is_null() {
                InvalidateRect(sample, null_mut(), 1);
            }
        }
        InvalidateRect(grid, null_mut(), 0);
    }
}

pub(super) fn jump(grid: HWND, pos: Pos) {
    let layout = Layout::read(grid);
    edit(grid, |v| {
        v.selection.start(Kind::Cells, pos, false);
        layout.reveal(v);
    });
    refresh(grid, true);
}

fn scroll(grid: HWND, horizontal: bool, command: i32, track: usize) {
    let layout = Layout::read(grid);
    edit(grid, |v| {
        let (start, page) = if horizontal {
            (&mut v.start.col, layout.page.col)
        } else {
            (&mut v.start.row, layout.page.row)
        };
        *start = match command {
            SB_TOP => 0,
            SB_BOTTOM => usize::MAX,
            SB_LINEUP => start.saturating_sub(1),
            SB_LINEDOWN => start.saturating_add(1),
            SB_PAGEUP => start.saturating_sub(page),
            SB_PAGEDOWN => start.saturating_add(page),
            SB_THUMBTRACK | SB_THUMBPOSITION => track,
            _ => return,
        };
        layout.clamp(v);
    });
    refresh(grid, false);
}

fn select(grid: HWND, lp: isize, begin: bool) {
    let layout = Layout::read(grid);
    let (x, y) = (lp as i16 as i32, (lp >> 16) as i16 as i32);
    let extend = key(VK_SHIFT);
    let changed = edit(grid, |v| {
        if !begin && !v.dragging {
            return false;
        }
        let (kind, mut p) = layout.hit(v.start, x, y);
        if begin && (p.row >= v.table.rows.len() || p.col >= v.table.columns) {
            return false;
        }
        if !begin {
            if x < 0 {
                p.col = p.col.saturating_sub(1);
            }
            if y < 0 {
                p.row = p.row.saturating_sub(1);
            }
            p.row = p.row.min(v.table.rows.len() - 1);
            p.col = p.col.min(v.table.columns - 1);
        }
        if begin {
            v.dragging = true;
            v.selection.start(kind, p, extend);
        } else {
            match v.selection.kind {
                Kind::Rows => p.col = v.selection.tip.col,
                Kind::Columns => p.row = v.selection.tip.row,
                Kind::All => return false,
                _ => {}
            }
            if v.selection.tip == p {
                return false;
            }
            v.selection.tip = p;
        }
        // Do not scroll under a stationary pointer on a partially visible cell.
        if !begin && (x < 0 || x >= layout.width || y < 0 || y >= layout.height) {
            layout.reveal(v);
        }
        true
    })
    .unwrap_or(false);
    if changed {
        if begin {
            unsafe {
                SetCapture(grid);
            }
        }
        refresh(grid, true);
    }
}

fn keyboard(grid: HWND, vk: u16) {
    let ctrl = key(VK_CONTROL);
    let shift = key(VK_SHIFT);
    let layout = Layout::read(grid);
    if ctrl && matches!(vk, VK_C | VK_S) {
        edit(grid, |v| v.pressed = None);
        command(
            unsafe { GetParent(grid) },
            if vk == VK_C {
                COPY
            } else if shift {
                SAVE_SELECTED
            } else {
                SAVE
            },
        );
        return;
    }
    if edit(grid, |v| {
        let mut p = v.selection.tip;
        let rows = v.table.rows.len();
        let cols = v.table.columns;
        match vk {
            VK_A if ctrl => {
                v.selection.start(Kind::All, p, false);
                return true;
            }
            VK_HOME => {
                p.col = 0;
                if ctrl {
                    p.row = 0;
                }
            }
            VK_END => {
                p.col = cols - 1;
                if ctrl {
                    p.row = rows - 1;
                }
            }
            VK_PRIOR => p.row = p.row.saturating_sub(layout.page.row),
            VK_NEXT => p.row = (p.row + layout.page.row).min(rows - 1),
            VK_LEFT => p.col = p.col.saturating_sub(1),
            VK_RIGHT => p.col = (p.col + 1).min(cols - 1),
            VK_UP => p.row = p.row.saturating_sub(1),
            VK_DOWN => p.row = (p.row + 1).min(rows - 1),
            _ => return false,
        }
        let kind = if shift
            && matches!(
                (v.selection.kind, vk),
                (Kind::Columns, VK_LEFT | VK_RIGHT) | (Kind::Rows, VK_UP | VK_DOWN)
            ) {
            v.selection.kind
        } else {
            Kind::Cells
        };
        v.selection.start(kind, p, shift);
        layout.reveal(v);
        true
    }) == Some(true)
    {
        refresh(grid, true);
    }
}

fn paint(grid: HWND, dc: HDC, layout: &Layout, v: &View) {
    let range = v.selection.range(&v.table);
    unsafe {
        let focused = GetFocus() == grid;
        let guide = layout.guide(v.follow, focused, v.start, v.selection);
        let line = (layout.row / 32).max(1);
        let saved = SaveDC(dc);
        if !v.font.is_null() {
            SelectObject(dc, v.font);
        }
        SetBkMode(dc, TRANSPARENT as i32);
        let bounds = RECT {
            left: 0,
            top: 0,
            right: layout.width,
            bottom: layout.height,
        };
        FillRect(dc, &bounds, GetSysColorBrush(COLOR_WINDOW));
        let mut top = 0;
        let mut row = v.start.row;
        while top < layout.height && (top == 0 || row < v.table.rows.len()) {
            let mut left = 0;
            let mut col = v.start.col;
            while left < layout.width && (left == 0 || col < v.table.columns) {
                let right = left + if left == 0 { layout.gutter } else { layout.col };
                let mut rect = RECT {
                    left,
                    top,
                    right,
                    bottom: top + layout.row,
                };
                let header = top == 0 || left == 0;
                let p = Pos { row, col };
                let selected = !header
                    && (range.first.row..=range.last.row).contains(&row)
                    && (range.first.col..=range.last.col).contains(&col);
                let (bg, fg, text) = match (top == 0, left == 0) {
                    (true, true) => (COLOR_BTNFACE, COLOR_BTNTEXT, "◩".to_string()),
                    (true, false) => (COLOR_BTNFACE, COLOR_BTNTEXT, xlsx::column(col)),
                    (false, true) => (COLOR_BTNFACE, COLOR_BTNTEXT, (row + 1).to_string()),
                    (false, false) if selected => (
                        COLOR_HIGHLIGHT,
                        COLOR_HIGHLIGHTTEXT,
                        visible(v.table.get(p), 100),
                    ),
                    _ => (COLOR_WINDOW, COLOR_WINDOWTEXT, visible(v.table.get(p), 100)),
                };
                FillRect(dc, &rect, GetSysColorBrush(bg));
                FrameRect(dc, &rect, GetSysColorBrush(COLOR_3DLIGHT));
                if let Some(tip) = guide {
                    let same_row = top > 0 && tip.row == row;
                    let same_col = left > 0 && tip.col == col;
                    // Mark the edge, not the content. The header has a thicker
                    // rule, and selected cells retain their own contrast.
                    let pen = GetSysColorBrush(if selected {
                        COLOR_HIGHLIGHTTEXT
                    } else {
                        COLOR_HIGHLIGHT
                    });
                    let thickness = line * if header { 3 } else { 1 };
                    if same_row {
                        let edge = RECT {
                            top: rect.bottom - thickness - 1,
                            bottom: rect.bottom - 1,
                            ..rect
                        };
                        FillRect(dc, &edge, pen);
                    }
                    if same_col {
                        let edge = RECT {
                            left: rect.left + 1,
                            right: rect.left + 1 + thickness,
                            ..rect
                        };
                        FillRect(dc, &edge, pen);
                    }
                    if header && (same_row || same_col) {
                        FrameRect(dc, &rect, pen);
                    }
                }
                if !header && p == v.selection.tip && focused {
                    InflateRect(&mut rect, -2, -2);
                    DrawFocusRect(dc, &rect);
                }
                InflateRect(&mut rect, -6, 0);
                SetTextColor(dc, GetSysColor(fg));
                DrawTextW(
                    dc,
                    wide(&text).as_ptr(),
                    -1,
                    &mut rect,
                    DT_NOPREFIX
                        | DT_VCENTER
                        | DT_SINGLELINE
                        | DT_END_ELLIPSIS
                        | if header { DT_CENTER } else { DT_LEFT },
                );
                if left != 0 {
                    col += 1;
                }
                left = right;
            }
            if top != 0 {
                row += 1;
            }
            top += layout.row;
        }
        RestoreDC(dc, saved);
    }
}

pub(super) unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    unsafe {
        match msg {
            WM_GETDLGCODE => return (DLGC_WANTARROWS | DLGC_WANTCHARS) as isize,
            WM_SIZE => refresh(hwnd, false),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let layout = Layout::read(hwnd);
                edit(hwnd, |v| paint(hwnd, dc, &layout, v));
                EndPaint(hwnd, &ps);
            }
            WM_ERASEBKGND => return 1,
            WM_KILLFOCUS | WM_SETFOCUS => {
                InvalidateRect(hwnd, null_mut(), 0);
            }
            WM_LBUTTONDOWN => {
                SetFocus(hwnd);
                select(hwnd, lp, true);
            }
            WM_MOUSEMOVE if GetCapture() == hwnd => select(hwnd, lp, false),
            WM_LBUTTONUP if GetCapture() == hwnd => {
                select(hwnd, lp, false);
                ReleaseCapture();
            }
            WM_CAPTURECHANGED => {
                edit(hwnd, |v| v.dragging = false);
            }
            WM_KEYDOWN => keyboard(hwnd, wp as u16),
            WM_VSCROLL | WM_HSCROLL => scroll(
                hwnd,
                msg == WM_HSCROLL,
                (wp & 0xffff) as i32,
                (wp >> 16) & 0xffff,
            ),
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let horizontal = msg == WM_MOUSEHWHEEL || key(VK_SHIFT);
                let back = ((wp >> 16) as i16 > 0) != (msg == WM_MOUSEHWHEEL);
                scroll(
                    hwnd,
                    horizontal,
                    if back { SB_LINEUP } else { SB_LINEDOWN },
                    0,
                );
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    0
}

#[test]
fn guide_follows_the_active_end_only_when_visible_and_focused() {
    let start = Pos { row: 30, col: 4 };
    let tip = Pos { row: 32, col: 6 };
    let mut s = Selection::default();
    s.start(Kind::Cells, Pos { row: 38, col: 7 }, false);
    s.start(Kind::Cells, tip, true);
    for d in [96, 120, 144, 192] {
        let layout = Layout::new(scale(660, d), scale(400, d), d);
        assert_eq!(layout.guide(true, true, start, s), Some(tip));
        assert_eq!(layout.guide(false, true, start, s), None);
        assert_eq!(layout.guide(true, false, start, s), None);
        assert_eq!(layout.guide(true, true, Pos { row: 33, ..start }, s), None);
        assert_eq!(layout.guide(true, true, Pos { col: 7, ..start }, s), None);
        assert_eq!(layout.guide(true, true, Pos::default(), s), None);
        for kind in [Kind::All, Kind::Rows, Kind::Columns] {
            let mut entire = s;
            entire.start(kind, tip, false);
            assert_eq!(layout.guide(true, true, start, entire), None);
        }
    }
}

#[test]
fn header_and_scrolled_cell_hits_follow_the_same_dpi_as_paint() {
    for d in [96, 120, 144, 192, 240] {
        let layout = Layout::new(scale(660, d), scale(400, d), d);
        let start = Pos { row: 90, col: 20 };
        assert_eq!(layout.hit(start, 1, 1).0, Kind::All);
        assert_eq!(layout.hit(start, 1, layout.row).0, Kind::Rows);
        assert_eq!(layout.hit(start, layout.gutter, 1).0, Kind::Columns);
        assert_eq!(
            layout.hit(start, layout.gutter + layout.col, 3 * layout.row),
            (Kind::Cells, Pos { row: 92, col: 21 })
        );
        assert!(layout.page.row > 0 && layout.page.col > 0);
    }
    let tiny = Layout::new(0, 0, 480);
    assert_eq!(tiny.page, Pos { row: 1, col: 1 });
}
