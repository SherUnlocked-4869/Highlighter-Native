use std::{
    process::Command,
    ptr::null_mut,
    thread::sleep,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*, Graphics::Gdi::*, Storage::Xps::PrintWindow, UI::WindowsAndMessaging::*,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    platform_win::initialize()?;
    let s = platform_win::secondary().ok_or("no secondary")?;
    let exe = std::env::current_exe()?.with_file_name("highlighter-native.exe");
    let start = Instant::now();
    let mut child = Command::new(exe).arg("--secondary").spawn()?;
    let result = unsafe {
        (|| -> Result<(), Box<dyn std::error::Error>> {
            let title = platform_win::wide("Highlighter");
            let window = loop {
                let mut pid = 0;
                let hwnd = FindWindowW(null_mut(), title.as_ptr());
                if !hwnd.is_null()
                    && GetWindowThreadProcessId(hwnd, &mut pid) != 0
                    && pid == child.id()
                    && IsWindowVisible(hwnd) != 0
                {
                    break hwnd;
                }
                if start.elapsed() > Duration::from_secs(8) || child.try_wait()?.is_some() {
                    return Err("no visible window".into());
                }
                sleep(Duration::from_millis(5))
            };
            let mut r = RECT::default();
            if GetWindowRect(window, &mut r) == 0
                || r.left < s.left
                || r.right > s.right
                || r.top < s.top
                || r.bottom > s.bottom
            {
                return Err("outside secondary".into());
            }
            let (width, height) = (r.right - r.left, r.bottom - r.top);
            println!(
                "visible_ms={} origin={},{} size={}x{}",
                start.elapsed().as_millis(),
                r.left,
                r.top,
                width,
                height
            );
            sleep(Duration::from_millis(400));
            for unit in "中文".encode_utf16() {
                PostMessageW(window, WM_CHAR, unit.into(), 1);
            }
            sleep(Duration::from_millis(300));
            let dc = CreateCompatibleDC(null_mut());
            let mut bits = null_mut();
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as _,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bmp.is_null() {
                DeleteDC(dc);
                return Err("DIB".into());
            }
            let old = SelectObject(dc, bmp);
            let ok = PrintWindow(window, dc, 2);
            GdiFlush();
            let mut pixels =
                std::slice::from_raw_parts(bits.cast::<u8>(), (width * height * 4) as usize)
                    .to_vec();
            SelectObject(dc, old);
            DeleteObject(bmp);
            DeleteDC(dc);
            if ok == 0 {
                return Err("PrintWindow failed".into());
            }
            for p in pixels.as_chunks_mut::<4>().0 {
                p.swap(0, 2);
                p[3] = 255;
            }
            std::fs::create_dir_all(".tmp-ui")?;
            let mut out = png::Encoder::new(
                std::fs::File::create(".tmp-ui/window.png")?,
                width as _,
                height as _,
            );
            out.set_color(png::ColorType::Rgba);
            out.write_header()?.write_image_data(&pixels)?;
            PostMessageW(window, WM_CLOSE, 0, 0);
            Ok(())
        })()
    };
    let until = Instant::now() + Duration::from_secs(3);
    while child.try_wait()?.is_none() {
        if result.is_err() || Instant::now() > until {
            child.kill()?;
            child.wait()?;
            result?;
            return Err("exit timeout".into());
        }
        sleep(Duration::from_millis(10));
    }
    result
}
