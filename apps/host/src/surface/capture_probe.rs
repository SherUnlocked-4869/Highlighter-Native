//! One synthetic editor window. Never call open(), dispatch real input, or read a display.
use super::*;
use std::{
    fs,
    io::BufReader,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

const WIDTH: i32 = 672;
const HEIGHT: i32 = 340;
const CROP: Area = Area {
    x: 21,
    y: 16,
    w: 636,
    h: 318,
};
const SAVING: &str = "正在保存 PNG…";

pub(super) fn staging() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .join(format!(".tmp-capture-{}", std::process::id()))
}

struct Output(PathBuf);
impl Drop for Output {
    fn drop(&mut self) {
        let screenshots = self.0.join("Screenshots");
        if fs::symlink_metadata(&screenshots)
            .is_ok_and(|m| m.is_dir() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
        {
            if let Ok(entries) = fs::read_dir(&screenshots) {
                for file in entries.flatten() {
                    let name = file.file_name();
                    let name = name.to_string_lossy();
                    if name.starts_with("Highlighter-") && name.ends_with(".png") {
                        let _ = fs::remove_file(file.path());
                    }
                }
            }
            let _ = fs::remove_dir(screenshots);
        }
        let _ = fs::remove_dir(&self.0);
    }
}

// Each source pixel identifies its original coordinate, including high bits.
// Blue is nonzero throughout, so an opaque mask cannot match the base image.
fn marker(x: i32, y: i32) -> [u8; 4] {
    [
        x as u8,
        y as u8,
        0x70 | (x >> 8) as u8 | ((y >> 8) as u8) << 2,
        255,
    ]
}

fn synthetic(screen: Area) -> Canvas {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: WIDTH,
            biHeight: -HEIGHT,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        assert!(!dc.is_null());
        let mut bits = null_mut();
        let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        assert!(!bmp.is_null() && !bits.is_null());
        let old = SelectObject(dc, bmp);
        assert!(!old.is_null());
        for i in 0..WIDTH * HEIGHT {
            let [r, g, b, a] = marker(i % WIDTH, i / WIDTH);
            bits.cast::<[u8; 4]>().add(i as usize).write([b, g, r, a]);
        }
        // DIB coordinates are local. Only the finished canvas gets a screen position.
        let result = Canvas::allocate(
            Area {
                x: 0,
                y: 0,
                ..screen
            },
            Some(dc),
        );
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
        let mut canvas = result.unwrap();
        canvas.screen = screen;
        canvas
    }
}

#[test]
fn live_tools_positioned_labels_and_redaction_survive_flattening() {
    // Synthetic DIBs only. Exercise an offset crop, two labels and one mask.
    let mut c = synthetic(Area {
        x: 0,
        y: 0,
        w: WIDTH,
        h: HEIGHT,
    });
    c.selection = CROP;
    c.editing = true;
    c.editor.tool = Tool::Text;
    let pixels = |c: &Canvas| {
        dib::Packed::render(c)
            .unwrap()
            .inspect(|bytes| bytes[40..].to_vec())
            .unwrap()
    };
    let base = pixels(&c);
    c.type_label('甲' as usize);
    let initial = pixels(&c);
    assert!(initial != base);
    let place = |c: &mut Canvas, start, p, another| {
        c.editor.begin_text(CROP, start, another);
        assert!(c.editor.place_text(CROP, p, false, &mut c.caption));
        assert!(c.editor.place_text(CROP, p, true, &mut c.caption));
    };
    let caret = c.text_caret().unwrap();
    let inside = (caret.left - 1, caret.top + 1);
    // Starting in blank space sets the next insertion point, without moving 甲.
    place(&mut c, (88, 69), (112, 74), false);
    assert!(c.caption.is_empty() && pixels(&c) == initial);
    place(&mut c, inside, (112, 74), false);
    let first = pixels(&c);
    assert!(first != initial);
    c.editor.revise(false, &mut c.caption);
    assert!(pixels(&c) == initial);
    c.editor.revise(true, &mut c.caption);
    let covered = (318, 154);
    place(&mut c, covered, covered, true);
    assert!(c.caption.is_empty() && pixels(&c) == first);
    c.type_label('乙' as usize);
    let both = pixels(&c);
    assert!(both != first);
    c.editor.revise(false, &mut c.caption);
    assert!(pixels(&c) == first);
    c.editor.revise(true, &mut c.caption);
    assert_eq!(c.caption, ['乙' as u16]);
    assert!(pixels(&c) == both);
    c.editor.begin_text(CROP, (625, 320), false);
    c.editor.cancel();
    assert!(pixels(&c) == both);
    c.editor.pick(Tool::Mask);
    c.editor.begin((432, 208));
    c.editor.extend((300, 140), true);
    let masked = pixels(&c);
    assert!(masked != both);
    c.editor.tool = Tool::Text;
    place(&mut c, covered, covered, true);
    c.type_label('丙' as usize);
    assert_eq!(c.caption, ['丙' as u16]);
    assert!(pixels(&c) == masked);
    let offset = ((CROP.h - 1 - (155 - CROP.y)) * CROP.w + (319 - CROP.x)) as usize * 4;
    assert_eq!(&masked[offset..offset + 4], &[0, 0, 0, 255]);
    let mut pin = Canvas::allocate(CROP, Some(c.dc)).unwrap();
    pin.selection = Area { x: 0, y: 0, ..CROP };
    assert!(c.editor.paint(pin.dc, CROP, true, &c.caption));
    pin.pinned = true;
    assert!(pixels(&pin) == masked);
}

struct Window(HWND);
impl Drop for Window {
    fn drop(&mut self) {
        if CANVASES.with_borrow(|m| m.contains_key(&self.0)) {
            unsafe {
                DestroyWindow(self.0);
            }
        }
        finish_export();
    }
}

impl Window {
    fn read<T>(&self, f: impl FnOnce(&Canvas) -> T) -> T {
        CANVASES.with_borrow(|m| f(&m[&self.0]))
    }

    fn check(&self) {
        let mut pid = 0;
        unsafe {
            assert_ne!(GetWindowThreadProcessId(self.0, &mut pid), 0);
            assert_eq!(pid, std::process::id());
            assert_ne!(IsWindowVisible(self.0), 0);
            assert_ne!(
                GetWindowLongW(self.0, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE,
                0
            );
            assert_ne!(GetForegroundWindow(), self.0);
            assert_ne!(GetCapture(), self.0);
        }
        assert!(placement::ready(self.0, self.read(|c| c.screen)));
    }

    fn send(&self, msg: u32, key: u16, (x, y): Pt) {
        self.check();
        unsafe {
            SendMessageW(self.0, msg, key as usize, x as isize | ((y as isize) << 16));
            UpdateWindow(self.0);
        }
    }

    fn click(&self, action: Action) {
        let p = self.read(|c| {
            let (_, _, r) = editor::buttons(c).find(|(a, _, _)| *a == action).unwrap();
            // Deliberately overlap the saved region so a leaked toolbar changes the PNG.
            assert!(r.left >= CROP.x && r.right <= CROP.x + CROP.w);
            assert!(r.top >= CROP.y && r.bottom <= CROP.y + CROP.h);
            let p = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
            assert!(c.button(p) == Some(action));
            p
        });
        self.send(WM_LBUTTONDOWN, 0, p);
        self.send(WM_LBUTTONUP, 0, p);
    }

    fn save(&self) {
        self.check();
        // The normal Save command requires the foreground. Keep that guard intact.
        export::start(self.0);
        assert_eq!(self.read(|c| c.editor.status), Some(SAVING));
        let deadline = Instant::now() + Duration::from_secs(5);
        unsafe {
            UpdateWindow(self.0);
            while self.read(|c| c.editor.status) == Some(SAVING) {
                assert!(
                    Instant::now() < deadline,
                    "PNG result did not arrive"
                );
                let mut msg = MSG::default();
                if PeekMessageW(&mut msg, self.0, export::READY, export::READY, PM_REMOVE) != 0
                    || PeekMessageW(&mut msg, self.0, WM_TIMER, WM_TIMER, PM_REMOVE) != 0
                {
                    assert_eq!(msg.hwnd, self.0);
                    if msg.message == WM_TIMER {
                        assert_eq!((msg.wParam, msg.lParam), (export::TIMER, 0));
                    } else {
                        assert_eq!(msg.message, export::READY);
                        assert_ne!(msg.wParam, 0);
                    }
                    DispatchMessageW(&msg);
                    UpdateWindow(self.0);
                } else {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
        assert_eq!(
            self.read(|c| c.editor.status),
            Some("PNG 已保存")
        );
        self.check();
    }
}

fn verify(directory: &Path) {
    let files = fs::read_dir(directory)
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(files.len(), 1);
    assert!(files[0].file_type().unwrap().is_file());
    let path = files[0].path();
    assert!(
        files[0]
            .file_name()
            .to_str()
            .unwrap()
            .starts_with("Highlighter-")
    );
    assert_eq!(path.extension().unwrap(), "png");
    let file = fs::File::open(&path).unwrap();
    let length = file.metadata().unwrap().len();
    let mut reader = png::Decoder::new(BufReader::new(file)).read_info().unwrap();
    let mut rgba = vec![0; (CROP.w * CROP.h * 4) as usize];
    let frame = reader.next_frame(&mut rgba).unwrap();
    reader.finish().unwrap();
    drop(reader);
    assert_eq!((frame.width, frame.height), (CROP.w as u32, CROP.h as u32));
    assert_eq!(
        (frame.color_type, frame.bit_depth),
        (png::ColorType::Rgba, png::BitDepth::Eight)
    );
    let mut masked = 0;
    for (i, pixel) in rgba.as_chunks::<4>().0.iter().enumerate() {
        let x = CROP.x + i as i32 % CROP.w;
        let y = CROP.y + i as i32 / CROP.w;
        let expected = if (260..=416).contains(&x) && (105..=218).contains(&y) {
            masked += 1;
            [0, 0, 0, 255]
        } else {
            marker(x, y)
        };
        assert_eq!(*pixel, expected, "source ({x},{y})");
    }
    println!(
        "PNG {}x{} bytes={length} exact_pixels={} mask={masked}",
        frame.width,
        frame.height,
        rgba.len() / 4
    );
}

#[test]
#[ignore = "requires a real secondary monitor and a fresh isolated directory"]
fn isolated_capture_gesture() {
    platform_win::initialize().unwrap();
    let monitor = secondary().expect("secondary required");
    let screen = Area {
        x: monitor.left + (monitor.right - monitor.left - WIDTH) / 2,
        y: monitor.top + (monitor.bottom - monitor.top - HEIGHT) / 2,
        w: WIDTH,
        h: HEIGHT,
    };
    assert!(placement::on_secondary(screen));
    assert!(CANVASES.with_borrow(|m| m.is_empty()));
    fs::create_dir(staging()).expect("require a fresh probe directory");
    let output = Output(staging());
    show(null_mut(), true, synthetic(screen));
    let window = Window(CANVASES.with_borrow(|m| *m.keys().next().expect("quiet editor")));
    let paints = window.read(|c| c.paints);
    window.send(WM_LBUTTONDOWN, 0, (656, 334));
    window.send(WM_MOUSEMOVE, 0, (20, 16));
    assert!(window.read(|c| c.anchor.is_some() && c.paints > paints));
    window.send(WM_LBUTTONUP, 0, (20, 16));
    assert_eq!(window.read(|c| c.selection), Area { x: 20, ..CROP });
    window.send(WM_KEYDOWN, VK_RIGHT, (0, 0));
    assert_eq!(window.read(|c| c.selection), CROP);
    window.send(WM_KEYDOWN, VK_F7, (0, 0));
    assert!(window.read(|c| c.editor.hide_tools));
    window.send(WM_KEYDOWN, VK_F7, (0, 0));
    window.click(Action::Pick(Tool::Mask));
    assert!(window.read(|c| c.editor.tool == Tool::Mask));
    window.send(WM_LBUTTONDOWN, 0, (416, 218));
    window.send(WM_MOUSEMOVE, 0, (324, 163));
    window.send(WM_LBUTTONUP, 0, (260, 105));
    assert!(window.read(|c| c.editor.marked() && !c.editor.busy()));
    window.click(Action::Undo);
    assert!(!window.read(|c| c.editor.marked()));
    window.click(Action::Redo);
    assert!(window.read(|c| c.editor.marked()));
    window.send(WM_KEYDOWN, VK_LEFT, (0, 0));
    assert_eq!(window.read(|c| c.selection), CROP);
    assert!(window.read(|c| c.editor.status.is_some()));
    window.save();
    println!(
        "secondary editor={screen:?} paints={} save_feedback=ok",
        window.read(|c| c.paints)
    );
    let hwnd = window.0;
    drop(window);
    assert_eq!(unsafe { IsWindow(hwnd) }, 0);
    assert!(CANVASES.with_borrow(|m| m.is_empty()));
    verify(&output.0.join("Screenshots"));
    drop(output);
    assert!(!staging().try_exists().unwrap());
}
