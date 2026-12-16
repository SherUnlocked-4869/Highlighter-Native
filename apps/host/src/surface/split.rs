//! The source stays recoverable until the dedicated editor has opened.
//! Source pixels travel on inherited handles, never on the clipboard or disk.
use super::*;
use crate::ui_process::UiChild;
use std::{
    fs::OpenOptions,
    io::{BufWriter, Read, Write},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
};
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_DISPOSITION_INFO, FileDispositionInfo, SetFileInformationByHandle,
};

pub(crate) const READY: u32 = WM_APP + 60;
pub(crate) const DEADLINE: usize = 0x5350;
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Split,
    Qr,
    Document,
}
struct EditorProcess {
    child: UiChild,
    kind: Kind,
    outcome: Arc<AtomicU8>,
    pending: Option<(HWND, HBITMAP, bool)>,
}
thread_local! { static EDITORS:RefCell<Vec<EditorProcess>>=const {RefCell::new(Vec::new())}; }

fn failure(hwnd: HWND, reason: &'static str) {
    update(hwnd, |c| c.editor.status = Some(reason));
    unsafe {
        InvalidateRect(hwnd, null_mut(), 0);
        SetTimer(hwnd, FEEDBACK, 3000, None);
    }
}
pub(super) fn start(hwnd: HWND) {
    launch(hwnd, Kind::Split);
}

pub(super) fn qr(hwnd: HWND) {
    launch(hwnd, Kind::Qr);
}
pub(super) fn document(hwnd: HWND) {
    launch(hwnd, Kind::Document);
}
fn launch(hwnd: HWND, kind: Kind) {
    let unavailable = EDITORS.with_borrow_mut(|editors| {
        editors.retain(|p| p.pending.is_some() || !p.child.exited());
        editors
            .iter()
            .any(|p| p.pending.is_some() || p.kind == kind)
    });
    if unavailable {
        failure(
            hwnd,
            match kind {
                Kind::Qr => "请先关闭已打开的二维码识别窗口",
                Kind::Document => "请先关闭已打开的文档识别窗口",
                Kind::Split => "请先关闭已打开的拆图编辑器",
            },
        );
        return;
    }
    let Some((image, bitmap, pinned)) = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        let image = if kind != Kind::Split {
            Snapshot::recognition(c)
        } else {
            Snapshot::render(c)
        }?;
        Some((image, c.bmp, c.pinned))
    }) else {
        failure(hwnd, "无法生成选区图片");
        return;
    };
    let host = crate::STATE.with_borrow(|s| s.icon.hWnd);
    let launched = std::env::current_exe().and_then(|exe| {
        UiChild::spawn(
            &exe.with_file_name("highlighter-native.exe"),
            &[match kind {
                Kind::Qr => "--qr-ui",
                Kind::Document => "--document-ui",
                Kind::Split => "--split-ui",
            }],
            true,
        )
    });
    let Ok(mut child) = launched else {
        failure(hwnd, "无法打开图片处理窗口");
        return;
    };
    let (Some(mut pipe), Some(mut reply)) = (child.stdin.take(), child.stdout.take()) else {
        failure(hwnd, "图片处理窗口连接失败");
        return;
    };
    let pid = child.id();
    let dest = host as usize;
    unsafe {
        AllowSetForegroundWindow(pid);
        if SetTimer(host, DEADLINE, 15000, None) == 0 {
            failure(hwnd, "图片处理窗口启动失败");
            return;
        }
    }
    let outcome = Arc::new(AtomicU8::new(0));
    let result = outcome.clone();
    let worker = std::thread::Builder::new()
        .name("split-source".into())
        .spawn(move || {
            let send = || -> std::io::Result<()> {
                let (w, h, pixels) = image.frame();
                pipe.write_all(b"HLS1")?;
                pipe.write_all(&w.to_le_bytes())?;
                pipe.write_all(&h.to_le_bytes())?;
                pipe.write_all(pixels)?;
                drop(pipe);
                drop(image);
                Ok(())
            };
            let mut byte = [0u8; 1];
            let ok = send().is_ok() && reply.read_exact(&mut byte).is_ok() && byte[0] == 1;
            result.store(if ok { 1 } else { 2 }, Ordering::Release);
            unsafe {
                PostMessageW(dest as HWND, READY, pid as usize, 0);
            }
        });
    if worker.is_err() {
        unsafe {
            KillTimer(host, DEADLINE);
        }
        failure(hwnd, "无法发送选区图片");
        return;
    }
    EDITORS.with_borrow_mut(|s| {
        s.push(EditorProcess {
            child,
            kind,
            outcome,
            pending: Some((hwnd, bitmap, pinned)),
        })
    });
    if !pinned {
        unsafe {
            ShowWindow(hwnd, SW_HIDE);
        }
    }
}
pub(crate) fn expired(host: HWND) {
    if let Some(pid) =
        EDITORS.with_borrow(|e| e.iter().find(|p| p.pending.is_some()).map(|p| p.child.id()))
    {
        ready(host, pid, true)
    }
}
pub(crate) fn ready(host: HWND, pid: u32, expired: bool) {
    let pending = EDITORS.with_borrow_mut(|e| {
        let i = e
            .iter()
            .position(|p| p.child.id() == pid && p.pending.is_some())?;
        let editor = &mut e[i];
        let result = editor.outcome.load(Ordering::Acquire);
        if result == 0 && !expired {
            return None;
        }
        let ok = result == 1;
        let item = editor.pending.take()?;
        if !ok {
            e.swap_remove(i);
        }
        Some((item, ok))
    });
    let Some(((hwnd, bmp, pinned), ok)) = pending else {
        return;
    };
    unsafe {
        KillTimer(host, DEADLINE);
    }
    if !CANVASES.with_borrow(|map| {
        map.get(&hwnd)
            .is_some_and(|c| c.bmp == bmp && c.pinned == pinned)
    }) {
        return;
    }
    if ok {
        if !pinned {
            unsafe {
                DestroyWindow(hwnd);
            }
        }
    } else {
        if !pinned {
            unsafe {
                ShowWindow(hwnd, SW_SHOWNORMAL);
            }
        }
        failure(hwnd, "未能打开窗口，原图已保留");
    }
}

/// Stream only the selected half-open rectangle. Never overwrite an existing file.
pub fn write_block(
    folder: &Path,
    index: usize,
    rgba: &[u8],
    width: u32,
    height: u32,
    rect: [u32; 4],
) -> Result<(), &'static str> {
    let [x, y, r, b] = rect;
    if x >= r
        || y >= b
        || r > width
        || b > height
        || u64::from(width) * u64::from(height) > 80_000_000
        || rgba.len() != width as usize * height as usize * 4
    {
        return Err("分块超出图片范围");
    }
    let mut target = None;
    for suffix in 0..1000 {
        let more = if suffix == 0 {
            String::new()
        } else {
            format!("-{suffix}")
        };
        let path = folder.join(format!("Highlighter_split_{index:03}{more}.png"));
        match OpenOptions::new()
            .create_new(true)
            .write(true)
            .access_mode(GENERIC_WRITE | DELETE)
            .share_mode(0)
            .open(path)
        {
            Ok(file) => {
                target = Some(file);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err("无法在所选目录写入 PNG"),
        }
    }
    let file = target.ok_or("文件名已占用")?;
    let encode = || -> Result<(), png::EncodingError> {
        let mut out = BufWriter::with_capacity(65536, &file);
        let mut encoder = png::Encoder::new(&mut out, r - x, b - y);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header()?;
        let mut rows = writer.stream_writer()?;
        for line in y..b {
            let at = line as usize * width as usize * 4;
            rows.write_all(&rgba[at + x as usize * 4..at + r as usize * 4])?;
        }
        rows.finish()?;
        writer.finish()?;
        out.flush()?;
        Ok(())
    };
    if encode().is_ok() && file.sync_all().is_ok() {
        return Ok(());
    }
    let discard = FILE_DISPOSITION_INFO { DeleteFile: true };
    unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            (&raw const discard).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        );
    }
    Err("PNG 写入失败")
}
