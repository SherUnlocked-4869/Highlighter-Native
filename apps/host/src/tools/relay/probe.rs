//! One disposable child and two synthetic items, without starting the tray,
//! capturing a display, accessing UIA or changing the user's clipboard.
use super::*;

fn panel_window(pid: u32) -> Result<HWND, &'static str> {
    let screen = secondary().ok_or("no secondary")?;
    let mut window = null_mut();
    unsafe {
        loop {
            window = FindWindowExW(null_mut(), window, null_mut(), w!("Highlighter · 剪贴板"));
            if window.is_null() {
                return Err("panel missing");
            }
            let mut actual = 0;
            if GetWindowThreadProcessId(window, &mut actual) != 0 && actual == pid {
                break;
            }
        }
        let mut r = RECT::default();
        if GetWindowRect(window, &mut r) == 0
            || IsWindowVisible(window) == 0
            || !(screen.left..screen.right).contains(&((r.left + r.right) / 2))
            || !(screen.top..screen.bottom).contains(&((r.top + r.bottom) / 2))
            || GetForegroundWindow() == window
        {
            return Err("panel placement or activation");
        }
    }
    Ok(window)
}

pub fn session_probe() -> Result<(), &'static str> {
    let mut tools = Tools::default();
    let (pid, _) = tools.ensure_panel(true)?;
    let link = tools.relay.panel.take().ok_or("launch")?;
    let mut pipe = link.connect().map_err(|_| "panel handshake")?;
    let ack = pipe
        .offer_text("  副屏\r\nPanel 🙂  ")
        .map_err(|_| "text exchange")?;
    if ack != Ack::Stored {
        return Err("text not stored");
    }
    let window = panel_window(pid)?;
    println!("text=stored secondary=true passive=true");
    let mut dib = vec![0u8; 40 + 128 * 64 * 4];
    for (offset, field) in [
        (0, 40u32),
        (4, 128),
        (8, 64),
        (12, (32 << 16) | 1),
        (20, 128 * 64 * 4),
    ] {
        dib[offset..offset + 4].copy_from_slice(&field.to_le_bytes());
    }
    dib[40..].fill(255);
    for row in 12..52 {
        let x = 40 + (row * 128 + 30) * 4;
        dib[x..x + 24].fill(0);
    }
    if pipe.offer_dib(&dib).map_err(|_| "image exchange")? != Ack::Stored
        || panel_window(pid)? != window
    {
        return Err("image not stored in same window");
    }
    println!("image=stored ocr=dispatched same_window=true");
    let child = tools.clipboard.as_ref().ok_or("owner")?;
    if child.exited()
        || unsafe { PostMessageW(window, WM_CLOSE, 0, 0) } == 0
        || !child.wait_ms(4000)
    {
        return Err("child shutdown");
    }
    println!("panel=closed");
    Ok(())
}
