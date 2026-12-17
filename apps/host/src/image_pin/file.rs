//! The one-shot file picker owns the path and decoder. Only validated pixels
//! cross the inherited pipe, never file names, temporary files or clipboard data.
use super::*;
use std::sync::mpsc::{self, Receiver};

pub(crate) const COMMAND: usize = 110;
pub(crate) const READY: u32 = WM_APP + 93;
const FAILURE: &str = "无法打开图片，请选择 PNG、JPEG、WebP 或 BMP";

struct Image {
    width: u32,
    height: u32,
    point: POINT,
    alpha: bool,
    pixels: Vec<u8>,
}
type Reply = Result<Option<Image>, &'static str>;
struct Picker {
    child: UiChild,
    receiver: Receiver<Reply>,
}
thread_local! {static ACTIVE:RefCell<Option<Picker>>=const{RefCell::new(None)};}

pub(crate) fn append(menu: HMENU, game: bool) -> bool {
    unsafe {
        let tools = CreatePopupMenu();
        if tools.is_null() {
            return false;
        }
        if AppendMenuW(
            tools,
            if game { MF_GRAYED } else { MF_STRING },
            COMMAND,
            crate::caption("固定图片到屏幕").as_ptr(),
        ) == 0
            || AppendMenuW(menu, MF_POPUP, tools as usize, crate::caption("工具").as_ptr()) == 0
        {
            DestroyMenu(tools);
            return false;
        }
    }
    true
}

fn receive(mut input: impl Read) -> Reply {
    let mut tag = [0u8];
    input.read_exact(&mut tag).map_err(|_| FAILURE)?;
    let alpha = match tag[0] {
        0 => return Ok(None),
        1 => false,
        2 => true,
        3 => return Err("图片过大，请选择不超过 3355 万像素且文件不超过 128 MiB 的图片"),
        _ => return Err(FAILURE),
    };
    let mut word = || {
        let mut b = [0; 4];
        input.read_exact(&mut b).map_err(|_| FAILURE)?;
        Ok::<_, &'static str>(u32::from_le_bytes(b))
    };
    let (width, height) = (word()?, word()?);
    if width == 0
        || height == 0
        || width.max(height) > 65535
        || u64::from(width) * u64::from(height) > 33_554_432
    {
        return Err(FAILURE);
    }
    let point = POINT {
        x: word()? as i32,
        y: word()? as i32,
    };
    let size = width as usize * height as usize * 4;
    let mut pixels = Vec::new();
    pixels
        .try_reserve_exact(size)
        .map_err(|_| "图片过大，无法分配贴图内存")?;
    pixels.resize(size, 0);
    input.read_exact(&mut pixels).map_err(|_| FAILURE)?;
    Ok(Some(Image {
        width,
        height,
        point,
        alpha,
        pixels,
    }))
}

fn launch(host: HWND) -> std::io::Result<Picker> {
    let path = std::env::current_exe()?.with_file_name("highlighter-native.exe");
    let mut child = UiChild::spawn(&path, &["--pin-file"], true)?;
    let pid = child.id();
    let (Some(mut pipe), Some(reply)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(std::io::Error::other("image picker pipe"));
    };
    unsafe {
        AllowSetForegroundWindow(pid);
    }
    pipe.write_all(b"HLPF1")?;
    drop(pipe);
    let (send, receiver) = mpsc::sync_channel(1);
    let window = host as usize;
    std::thread::Builder::new()
        .name("file-pin".into())
        .spawn(move || {
            if send.send(receive(reply)).is_ok() {
                unsafe {
                    PostMessageW(window as HWND, READY, pid as usize, 0);
                }
            }
        })?;
    Ok(Picker { child, receiver })
}

pub(crate) fn open(host: HWND) {
    if ACTIVE.with_borrow(|a| a.is_some()) {
        tools::surface_notice("请先完成当前图片选择");
        return;
    }
    match launch(host) {
        Ok(picker) => ACTIVE.set(Some(picker)),
        Err(_) => tools::surface_notice("无法启动图片选择窗口"),
    }
}

pub(crate) fn finish(host: HWND, pid: u32) {
    let result = ACTIVE.with_borrow_mut(|active| {
        let picker = active.as_ref().filter(|p| p.child.id() == pid)?;
        let reply = match picker.receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(_) => Err(FAILURE),
        };
        active.take();
        Some(reply)
    });
    if !STATE.with_borrow(|s| s.tools.is_some() && !s.game_mode) {
        return;
    }
    match result {
        Some(Ok(Some(img))) => {
            if !surface::pin_file(
                host,
                img.point,
                img.width as i32,
                img.height as i32,
                &img.pixels,
                img.alpha,
            ) {
                tools::surface_notice("无法创建文件贴图");
            }
        }
        Some(Err(message)) => tools::surface_notice(message),
        _ => {}
    }
}
