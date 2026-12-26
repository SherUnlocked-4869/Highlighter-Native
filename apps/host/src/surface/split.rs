//! The source stays recoverable until the dedicated editor has opened.
//! Source pixels travel on inherited handles, never on the clipboard or disk.
use super::*;
use crate::ui_process::UiChild;
use platform_win::session::document as transfer;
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
use windows_sys::Win32::System::{IO::CancelSynchronousIo, SystemInformation::GetTickCount64};

pub(crate) const READY: u32 = WM_APP + 60;
pub(crate) const DEADLINE: usize = 0x5350;
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Split,
    Qr,
    Document,
    ImageTranslation,
}
impl Kind {
    fn snapshot(self, canvas: &Canvas) -> Option<Snapshot> {
        match self {
            // A user may cover information using ordinary ink as well as
            // masks. Keep both in the one flattened crop sent for translation.
            Self::ImageTranslation | Self::Split => Snapshot::render(canvas),
            Self::Document | Self::Qr => Snapshot::recognition(canvas),
        }
    }
}
struct EditorProcess {
    child: UiChild,
    kind: Kind,
    opened: bool,
    transfer: Option<std::thread::JoinHandle<()>>,
    outcome: Arc<AtomicU8>,
    pending: Option<(HWND, HBITMAP, bool, u64)>,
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
pub(super) fn image_translation(hwnd: HWND) {
    launch(hwnd, Kind::ImageTranslation);
}
pub(super) fn documents() -> Option<Vec<u32>> {
    EDITORS.with(|editors| {
        let editors = editors.try_borrow().ok()?;
        Some(editors.iter()
            .filter(|e| e.kind == Kind::Document && e.opened && !e.child.exited())
            .map(|e| e.child.id()).collect())
    })
}

pub(crate) fn owns_translation(pid: u32) -> bool {
    EDITORS.with_borrow(|editors| {
        editors.iter().any(|p| {
            p.kind == Kind::ImageTranslation && p.opened && p.child.id() == pid && !p.child.exited()
        })
    })
}

fn document_pipes(child: &UiChild) -> Option<(std::io::PipeWriter, std::io::PipeReader)> {
    Some((
        child.stdin.as_ref()?.try_clone().ok()?,
        child.stdout.as_ref()?.try_clone().ok()?,
    ))
}

// Reuse only an existing document review. Do not tear down an edited
// document when another screenshot cannot be attached.
fn append(hwnd: HWND, host: HWND, image: Snapshot, bitmap: HBITMAP, pinned: bool, epoch: u64) {
    let started = EDITORS.with_borrow_mut(|editors| {
        let editor = editors
            .iter_mut()
            .find(|e| e.kind == Kind::Document && e.opened && e.pending.is_none())?;
        let (mut pipe, mut reply) = document_pipes(&editor.child)?;
        let pid = editor.child.id();
        let dest = host as usize;
        let result = Arc::new(AtomicU8::new(0));
        let outcome = result.clone();
        // Both steps share one monotonic deadline, including the time
        // waiting in the editor's message queue. Leave room for the reply.
        let deadline = unsafe { GetTickCount64() } + 12000;
        unsafe {
            AllowSetForegroundWindow(pid);
            if SetTimer(host, DEADLINE, 15000, None) == 0 {
                return None;
            }
        }
        let Ok(worker) = std::thread::Builder::new()
            .name("document-append".into())
            .spawn(move || {
                let send = || -> std::io::Result<u8> {
                    let (width, height, pixels) = image.frame();
                    let ready = transfer::offer(&mut pipe, &mut reply, width, height, deadline)?;
                    if ready != transfer::ACCEPTED {
                        return Ok(ready);
                    }
                    if unsafe { GetTickCount64() } >= deadline {
                        return Ok(transfer::BROKEN);
                    }
                    pipe.write_all(pixels)?;
                    drop(image);
                    transfer::response(&mut reply)
                };
                let status = send().unwrap_or(transfer::BROKEN);
                result.store(status, Ordering::Release);
                unsafe {
                    PostMessageW(dest as HWND, READY, pid as usize, 0);
                }
            })
        else {
            unsafe {
                KillTimer(host, DEADLINE);
            }
            return None;
        };
        editor.transfer = Some(worker);
        editor.outcome = outcome;
        editor.pending = Some((hwnd, bitmap, pinned, epoch));
        Some(())
    });
    if started.is_none() {
        failure(hwnd, "无法追加源图，原图已保留");
    } else if !pinned {
        unsafe {
            ShowWindow(hwnd, SW_HIDE);
        }
    }
}

fn launch(hwnd: HWND, kind: Kind) {
    if kind == Kind::ImageTranslation
        && CANVASES.with_borrow(|all| {
            all.get(&hwnd).is_some_and(|c| {
                let Area { w, h, .. } = c.selection;
                // A very long strip would shrink small text beyond recognition.
                w.max(h) > 4096 && w.max(h) > w.min(h).saturating_mul(4)
            })
        })
    {
        return failure(hwnd, "图片过长，请分段框选翻译");
    }
    let (pending, existing) = EDITORS.with_borrow_mut(|editors| {
        editors.retain(|p| p.pending.is_some() || !p.child.exited());
        (
            editors.iter().any(|p| p.pending.is_some()),
            editors.iter().any(|p| p.kind == kind),
        )
    });
    if pending || (existing && kind != Kind::Document) {
        failure(
            hwnd,
            match kind {
                Kind::Qr => "请先关闭已打开的二维码识别窗口",
                Kind::Document => "图片正在传输，请稍后再试",
                Kind::Split => "请先关闭已打开的拆图编辑器",
                Kind::ImageTranslation => "请先关闭已打开的图片翻译窗口",
            },
        );
        return;
    }
    let Some((image, bitmap, pinned, epoch)) = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        let image = kind.snapshot(c)?;
        Some((image, c.bmp, c.pinned, reannotate::epoch(c)))
    }) else {
        failure(hwnd, "无法生成选区图片");
        return;
    };
    let host = crate::STATE.with_borrow(|s| s.icon.hWnd);
    if existing {
        append(hwnd, host, image, bitmap, pinned, epoch);
        return;
    }
    let launched = std::env::current_exe().and_then(|exe| {
        UiChild::spawn(
            &exe.with_file_name("highlighter-native.exe"),
            &[match kind {
                Kind::Qr => "--qr-ui",
                Kind::Document => "--document-ui",
                Kind::Split => "--split-ui",
                Kind::ImageTranslation => "--image-translation",
            }],
            true,
        )
    });
    let Ok(mut child) = launched else {
        failure(hwnd, "无法打开图片处理窗口");
        return;
    };
    let pipes = if kind == Kind::Document {
        document_pipes(&child)
    } else {
        child.stdin.take().zip(child.stdout.take())
    };
    let Some((mut pipe, mut reply)) = pipes else {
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
                pipe.write_all(if kind == Kind::ImageTranslation {
                    platform_win::session::IMAGE_TRANSLATION_PROTOCOL
                } else {
                    b"HLS1"
                })?;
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
            opened: false,
            transfer: None,
            outcome,
            pending: Some((hwnd, bitmap, pinned, epoch)),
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
        let item = editor.pending.take()?;
        let append = editor.opened;
        if let Some(worker) = editor.transfer.take()
            && result == 0
        {
            unsafe {
                CancelSynchronousIo(worker.as_raw_handle());
            }
        }
        if result == transfer::ACCEPTED {
            editor.opened = true;
        } else if !append {
            e.swap_remove(i);
        } else if matches!(result, 0 | transfer::BROKEN) {
            // A late reply cannot be allowed to acknowledge a later image.
            editor.child.stdin.take();
            editor.child.stdout.take();
        }
        Some((item, result, append))
    });
    let Some(((hwnd, bmp, pinned, epoch), result, append)) = pending else {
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
    if CANVASES.with_borrow(|map| {
        map.get(&hwnd)
            .is_some_and(|c| reannotate::epoch(c) != epoch)
    }) {
        // A completed hand-off cannot close an editor that changed monitors.
        reannotate::reflow::reveal(hwnd);
        return;
    }
    if result == transfer::ACCEPTED {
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
        failure(
            hwnd,
            match result {
                transfer::FINISHED => "文档已结束预览，请关闭文档窗口后新建",
                transfer::LIMIT => "文档已达源图、选区或内存上限，原图已保留",
                transfer::BUSY => "请先完成文档中的框选或调整",
                transfer::EXPIRED => "追加源图超时，原图已保留",
                _ if append => "无法追加源图，原图已保留",
                _ => "未能打开窗口，原图已保留",
            },
        );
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

#[test]
fn image_translation_transfers_only_visible_crop_with_ink_and_masks() {
    let screen = Area {
        x: 0,
        y: 0,
        w: 120,
        h: 90,
    };
    let mut canvas = Canvas::allocate_dib(screen, BitmapSource::Fill(255)).unwrap();
    canvas.selection = Area {
        x: 10,
        y: 10,
        w: 80,
        h: 50,
    };
    canvas.editing = true;
    canvas.editor.tool = Tool::Pen;
    canvas.editor.begin((15, 20));
    canvas.editor.extend((60, 20), true);
    canvas.editor.tool = Tool::Mask;
    canvas.editor.begin((36, 30));
    canvas.editor.extend((62, 45), true);
    let image = Kind::ImageTranslation.snapshot(&canvas).unwrap();
    let (w, h, data) = image.frame();
    assert_eq!((w, h, data.len()), (80, 50, 80 * 50 * 4));
    let rgb = |x: usize, y: usize| {
        let at = ((49 - y) * 80 + x) * 4;
        &data[at..at + 3]
    };
    assert_eq!(rgb(0, 0), &[255; 3]);
    assert_ne!(rgb(20, 10), &[255; 3]);
    assert_eq!(rgb(30, 25), &[0; 3]);
    assert_ne!(data, Kind::Document.snapshot(&canvas).unwrap().frame().2);
}
