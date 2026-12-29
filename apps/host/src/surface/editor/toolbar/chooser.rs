//! Capture-only flyout. This is part of the frozen surface, never of the
//! bitmap or its export. No focus transfer, child HWND or extra message loop.
use super::*;
use crate::settings::pinned_tools::Extra;
mod input;
mod layout;
mod paint;
mod shadow;
pub(in crate::surface) use input::event;
const SEARCH_INSET: i32 = 33;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Key {
    Run(Action),
    Slot(usize),
    Assign(Option<Extra>),
    Reset,
    Tab(usize),
    Search,
    Help,
    Back,
    Close,
    Previous,
    Next,
    Heading,
    Label,
}

impl Key {
    fn interactive(self) -> bool {
        !matches!(self, Self::Heading | Self::Label)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    More,
    Options(Choices),
    Pins(usize),
    PinOutput,
    Document,
    Layers,
    Help,
}

struct Cell {
    key: Key,
    rect: Area,
    text: String,
}

#[derive(Clone, Copy)]
struct Source {
    screen: Area,
    anchor: Area,
    strip: Area,
    info: Option<Area>,
    dpi: i32,
    simple: bool,
    compact: bool,
    slots: Slots,
    picker: bool,
    tool: Tool,
}

pub(in crate::surface) struct Panel {
    source: Source,
    pub(super) trigger: Action,
    commands: Vec<(Action, &'static str)>,
    page: Page,
    parent: Option<(Key, usize)>,
    tab: usize,
    query: String,
    high: Option<u16>,
    select_all: bool,
    offset: usize,
    rows: usize,
    limit: usize,
    area: Area,
    cells: Vec<Cell>,
    focus: Option<Key>,
    hover: Option<Key>,
    pressed: Option<Key>,
}

fn group(a: Action) -> usize {
    match a {
        Action::Pick(_)
        | Action::Privacy
        | Action::Sample
        | Action::Measure
        | Action::Param(_)
        | Action::Palette
        | Action::Width(_)
        | Action::Redo
        | Action::Undo => 0,
        Action::RecordRegion
        | Action::Long
        | Action::Qr
        | Action::Table
        | Action::Translate
        | Action::ImageTranslate
        | Action::ConvertMenu
        | Action::Annotate
        | Action::Recognize
        | Action::Todo
        | Action::Ocr => 1,
        _ => 2,
    }
}

fn short(a: Action, label: &'static str) -> &'static str {
    match a {
        Action::Translate => pick(
            "翻译 · 发送文字与指令",
            "Translate · Send text & prompt",
            "翻譯 · 傳送文字與指令",
        ),
        Action::ImageTranslate => pick(
            "图片翻译 · 发送选区图片",
            "Translate · Send image",
            "圖片翻譯 · 傳送選區圖片",
        ),
        Action::ConvertMenu => pick(
            "文档 · 预览或转换",
            "Document · Preview or convert",
            "文件 · 預覽或轉換",
        ),
        Action::Convert(false) => pick(
            "Markdown · 确认后发送图片",
            "Markdown · Confirm image upload",
            "Markdown · 確認後傳送圖片",
        ),
        Action::Convert(true) => pick(
            "HTML · 确认后发送图片",
            "HTML · Confirm image upload",
            "HTML · 確認後傳送圖片",
        ),
        _ => tr(label),
    }
}

fn matches_query(a: Action, title: &'static str, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let alias = match a {
        Action::Privacy => "隐私 遮挡 打码 redact privacy",
        Action::Pick(Tool::Mosaic) => "打码 模糊 mosaic blur",
        Action::Pick(Tool::Pen) => "笔 画笔 f2 draw pen",
        Action::Pick(Tool::Box) => "框 f3 rect",
        Action::Pick(Tool::Arrow) => "f4 arrow",
        Action::Pick(Tool::Mask) => "涂黑 打码 f5 mask",
        Action::Pick(Tool::Text) => "f8 text",
        Action::Sample => "吸管 颜色 hex rgb eyedropper",
        Action::Measure => "距离 像素 ruler measure",
        Action::Long => "滚动 长图 scroll",
        Action::Translate => "文字翻译 ocr",
        Action::ConvertMenu => "markdown html 转文档 多图",
        Action::Qr => "扫码 qr",
        Action::Todo => "待办 任务 ocr todo",
        Action::Ocr | Action::Table | Action::Recognize | Action::Annotate => "ocr 文字识别",
        Action::PinCopy => "复制贴图 pin copy",
        _ => "",
    };
    let (en, tw) = platform_win::locale::search_names(title).unwrap_or_default();
    let haystack = format!("{title} {} {en} {tw} {alias}", short(a, title)).to_lowercase();
    query.split_whitespace().all(|part| haystack.contains(part))
}

fn help() -> [&'static str; 12] {
    [
        pick(
            "Tab 入栏，方向键移动，Enter 执行",
            "Tab to focus · Arrows to move · Enter to run",
            "Tab 進入工具列，方向鍵移動，Enter 執行",
        ),
        pick(
            "Esc 逐层返回，F7 隐藏或恢复工具栏",
            "Esc back · F7 hide or show tools",
            "Esc 逐層返回，F7 隱藏或還原工具列",
        ),
        pick(
            "拖边角调整，Ctrl + 拖动移动选区",
            "Drag edges to resize · Ctrl+drag to move",
            "拖曳邊角調整，Ctrl + 拖曳移動選區",
        ),
        pick(
            "F2 画笔    F3 矩形    F4 箭头    F5 遮挡",
            "F2 pen · F3 rectangle · F4 arrow · F5 mask",
            "F2 畫筆    F3 矩形    F4 箭頭    F5 遮擋",
        ),
        pick(
            "F8 文字，Shift + 单击新增文字",
            "F8 text · Shift+click to add new text",
            "F8 文字，Shift + 按一下新增文字",
        ),
        pick(
            "滚轮调粗细或字号，再点工具回到选择",
            "Wheel changes size · Click a tool twice to leave",
            "滾輪調整粗細或字號，再按工具回到選取",
        ),
        pick(
            "右键选中标注，Delete 删除",
            "Right-click to select · Delete to remove",
            "右鍵選取標註，Delete 刪除",
        ),
        pick(
            "Ctrl+Z 撤销，Ctrl+Y 重做",
            "Ctrl+Z undo · Ctrl+Y redo",
            "Ctrl+Z 復原，Ctrl+Y 重做",
        ),
        pick(
            "F6 重选，Ctrl+A 全屏",
            "F6 reselect · Ctrl+A full screen",
            "F6 重選，Ctrl+A 全螢幕",
        ),
        pick(
            "Enter / Ctrl+C 复制，Ctrl+S 保存",
            "Enter / Ctrl+C copy · Ctrl+S save",
            "Enter / Ctrl+C 複製，Ctrl+S 儲存",
        ),
        pick(
            "长按或右键贴图，可贴图并复制或拆图",
            "Hold or right-click Pin for Pin and copy or Split",
            "長按或右鍵貼圖，可貼圖並複製或拆圖",
        ),
        pick(
            "Ctrl+Shift+I 收图，Ctrl+Shift+O 收录识字",
            "Ctrl+Shift+I collect · Ctrl+Shift+O collect text",
            "Ctrl+Shift+I 收圖，Ctrl+Shift+O 收錄文字",
        ),
    ]
}

impl Panel {
    fn new(c: &Canvas, trigger: Action, shortcuts: bool) -> Option<Self> {
        let editor = &c.editor;
        if !editor.interactive_capture()
            || (!editor.simple_toolbar && shortcuts)
            || c.pinned
            || !c.editing
            || editor.hide_tools
            || editor.busy()
            || editor.composing
            || editor.palette.is_some()
            || c.output_panel.is_some()
        {
            return None;
        }
        let layout = c.strip();
        let r = layout.items.iter().find(|v| v.0 == trigger)?.2;
        let source = Source {
            anchor: Area {
                x: r.left,
                y: r.top,
                w: r.right - r.left,
                h: r.bottom - r.top,
            },
            strip: layout.outer,
            info: layout.info.filter(|_| editor.sampling.is_none()),
            screen: c.screen,
            dpi: c.toolbar_dpi(),
            simple: editor.simple_toolbar,
            compact: editor.toolbar_theme.side == 30,
            slots: editor.pinned_tools,
            picker: editor.show_picker,
            tool: editor.current().map_or(editor.tool, |v| v.tool),
        };
        let page = match trigger {
            Action::More if shortcuts => Page::Help,
            Action::More => Page::More,
            Action::Pin => Page::PinOutput,
            Action::Options(which) => Page::Options(which),
            Action::ConvertMenu => Page::Document,
            Action::Arrange => Page::Layers,
            _ => return None,
        };
        if !source.fits(page) {
            return None;
        }
        let mut panel = Self {
            source,
            trigger,
            commands: layout.overflow.clone(),
            page,
            parent: None,
            tab: 0,
            query: String::new(),
            high: None,
            select_all: false,
            offset: 0,
            rows: 0,
            limit: 0,
            area: Area::default(),
            cells: vec![],
            focus: (page == Page::More).then_some(Key::Search),
            hover: None,
            pressed: None,
        };
        panel.reflow();
        Some(panel)
    }

    fn hit(&self, (x, y): Pt) -> Option<Key> {
        self.cells
            .iter()
            .find(|v| v.key.interactive() && inside(v.rect, (x, y)))
            .map(|v| v.key)
    }

    fn disabled(&self, key: Key, editor: &Editor) -> bool {
        match key {
            Key::Run(a) => editor.disabled(a),
            Key::Reset => self.source.slots == Slots::default(),
            Key::Next => self.offset == self.limit,
            Key::Previous => self.offset == 0,
            _ => false,
        }
    }

    pub(super) fn cursor(&self, at: Pt, editor: &Editor) -> *const u16 {
        match self.hit(at) {
            Some(Key::Search) => IDC_IBEAM,
            Some(key) if self.disabled(key, editor) => IDC_ARROW,
            Some(_) => IDC_HAND,
            None => IDC_ARROW,
        }
    }

    fn invalidate(&self, hwnd: HWND) {
        Canvas::invalidate_bar_area(hwnd, self.damage());
    }

    fn cell(&self, key: Key) -> Option<Area> {
        self.cells.iter().find(|v| v.key == key).map(|v| v.rect)
    }
}

fn inside(r: Area, (x, y): Pt) -> bool {
    (r.x..r.x + r.w).contains(&x) && (r.y..r.y + r.h).contains(&y)
}

pub(super) fn open(hwnd: HWND, action: Action, shortcuts: bool) -> bool {
    if !session::foreground(hwnd) {
        return false;
    }
    let mut opened = false;
    update(hwnd, |c| {
        if let Some(panel) = Panel::new(c, action, shortcuts) {
            let previous = c.editor.hover_tool.take();
            let focus = c.editor.keyboard_tool.take();
            c.invalidate_hover(hwnd, previous);
            c.invalidate_hover(hwnd, focus);
            c.invalidate_hover(hwnd, Some(action));
            panel.invalidate(hwnd);
            c.editor.chooser = Some(Box::new(panel));
            opened = true;
        }
    });
    opened
}
