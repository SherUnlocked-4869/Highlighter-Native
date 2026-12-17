//! Export the edited block order. A figure is always a rectangle on the
//! confirmed local source; model text is never a file name or an image URL.
use highlighter_host::ai::vision::{self, Block, Kind};
use platform_win::{locale::tr, tr_format, wide};
use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr::null_mut,
    sync::atomic::AtomicBool,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::{BI_RGB, BITMAPINFOHEADER},
    Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom},
    Storage::FileSystem::MoveFileW,
    System::{DataExchange::*, Memory::*, SystemInformation::GetLocalTime},
    UI::{Controls::Dialogs::*, WindowsAndMessaging::*},
};

type Rect = [u32; 4];
const WRITE_FAILED: &str = "写入失败，请重试";
const INVALID: &str = "选区图片无效";
const UNFRAMED: &str = "还有插图未确认范围";

#[derive(Clone, Copy)]
pub(super) enum Action {
    CopyMarkdown,
    ExportMarkdown,
    CopyFigure(Rect),
    SaveFigure(Rect),
}

struct Source<'a> {
    w: u32,
    h: u32,
    pixels: &'a [u8],
}

impl Source<'_> {
    fn valid(&self, [x, y, r, b]: Rect) -> bool {
        x < r && y < b && r <= self.w && b <= self.h
    }

    fn png(&self, file: &File, rect: Rect) -> Result<(), String> {
        let mut out = BufWriter::with_capacity(65536, file);
        vision::write_png(
            &mut out,
            self.w,
            self.h,
            self.pixels,
            rect,
            &AtomicBool::new(false),
        )?;
        out.flush()
            .and_then(|_| file.sync_all())
            .map_err(|_| WRITE_FAILED.into())
    }

    fn copy(&self, owner: HWND, [x, y, r, b]: Rect) -> Result<String, String> {
        let width = r - x;
        let height = b - y;
        let stride = width as usize * 4;
        let header = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: height as i32,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: width * height * 4,
            ..Default::default()
        };
        clipboard(
            owner,
            8,
            header.biSize as usize + header.biSizeImage as usize,
            |dst| {
                let (head, pixels) = dst.split_at_mut(size_of::<BITMAPINFOHEADER>());
                unsafe {
                    head.as_mut_ptr()
                        .cast::<BITMAPINFOHEADER>()
                        .write_unaligned(header);
                }
                // CF_DIB with a positive height uses the source's bottom-up order.
                for (row, line) in pixels.chunks_exact_mut(stride).zip(self.h - b..self.h - y) {
                    let at = (line * self.w + x) as usize * 4;
                    row.copy_from_slice(&self.pixels[at..at + stride]);
                    for pixel in row.chunks_exact_mut(4) {
                        pixel[3] = 255;
                    }
                }
            },
        )
    }
}

fn clipboard(
    owner: HWND,
    format: u32,
    size: usize,
    fill: impl FnOnce(&mut [u8]),
) -> Result<String, String> {
    struct Memory(HGLOBAL);
    impl Drop for Memory {
        fn drop(&mut self) {
            unsafe {
                GlobalFree(self.0);
            }
        }
    }
    unsafe {
        let prior = GetClipboardSequenceNumber();
        let handle = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, size);
        if handle.is_null() {
            return Err("无法准备复制内容".into());
        }
        let memory = Memory(handle);
        let ptr = GlobalLock(handle);
        if ptr.is_null() {
            return Err("无法锁定复制内容".into());
        }
        fill(std::slice::from_raw_parts_mut(ptr.cast(), size));
        SetLastError(0);
        if GlobalUnlock(handle) != 0 || GetLastError() != 0 {
            return Err("无法准备复制内容".into());
        }
        if OpenClipboard(owner) == 0 {
            return Err("无法打开剪贴板".into());
        }
        let valid = GetForegroundWindow() == owner
            && GetOpenClipboardWindow() == owner
            && prior == GetClipboardSequenceNumber();
        let copied = valid && EmptyClipboard() != 0 && !SetClipboardData(format, handle).is_null();
        if copied {
            std::mem::forget(memory);
        }
        let closed = CloseClipboard() != 0;
        if !valid {
            return Err("窗口或剪贴板已变化，未复制".into());
        }
        if !closed || !copied {
            return Err("复制失败".into());
        }
        Ok("已复制".into())
    }
}

fn figure(index: usize) -> String {
    format!("figure-{index:03}.png")
}

fn compose(source: &Source, blocks: &[Block], directory: &str) -> String {
    let mut text = String::new();
    let mut index = 0;
    for block in blocks {
        let body = block.text.trim();
        if body.is_empty() && block.kind != Kind::Figure {
            continue;
        }
        if !text.is_empty() {
            text.push('\n');
        }
        match block.kind {
            Kind::Heading => {
                text.push_str("## ");
                text.push_str(body);
            }
            Kind::Paragraph | Kind::Caption => text.push_str(body),
            Kind::Formula => {
                text.push_str("$$\n");
                text.push_str(body);
                text.push_str("\n$$");
            }
            Kind::Figure => {
                index += 1;
                if block.rect.is_some_and(|rect| source.valid(rect)) {
                    let alt = if body.is_empty() {
                        format!("figure-{index:03}")
                    } else {
                        body.replace('\\', "\\\\")
                            .replace('[', "\\[")
                            .replace(']', "\\]")
                            .replace(['\r', '\n'], " ")
                    };
                    let path = format!("{directory}/{}", figure(index));
                    if directory.contains([' ', '(', ')']) {
                        text.push_str(&format!("![{alt}](<{path}>)"));
                    } else {
                        text.push_str(&format!("![{alt}]({path})"));
                    }
                } else {
                    text.push_str("<!-- figure pending -->");
                }
            }
        }
        text.push('\n');
    }
    text
}

fn choose(owner: HWND, png: Option<String>) -> Result<Option<PathBuf>, String> {
    let mut path = vec![0u16; 32768];
    let (title, filter, ext, name) = if let Some(name) = png {
        ("保存插图 PNG", "PNG 图片", "png", name)
    } else {
        let mut time = SYSTEMTIME::default();
        unsafe {
            GetLocalTime(&mut time);
        }
        (
            "导出 Markdown",
            "Markdown 文档",
            "md",
            format!(
                "Highlighter-{:04}{:02}{:02}-{:02}{:02}{:02}.md",
                time.wYear, time.wMonth, time.wDay, time.wHour, time.wMinute, time.wSecond
            ),
        )
    };
    let name = wide(&name);
    path[..name.len()].copy_from_slice(&name);
    let title = wide(tr(title));
    let filter = wide(&format!("{} (*.{ext})\0*.{ext}\0", tr(filter)));
    let suffix = wide(ext);
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrTitle: title.as_ptr(),
        lpstrFilter: filter.as_ptr(),
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as u32,
        lpstrDefExt: suffix.as_ptr(),
        Flags: OFN_PATHMUSTEXIST | OFN_EXPLORER | OFN_NOCHANGEDIR | OFN_OVERWRITEPROMPT,
        ..Default::default()
    };
    unsafe {
        if GetSaveFileNameW(&mut dialog) == 0 {
            return if CommDlgExtendedError() == 0 {
                Ok(None)
            } else {
                Err("无法打开保存对话框".into())
            };
        }
    }
    let n = path.iter().position(|&v| v == 0).ok_or("无效的文件名")?;
    let chosen = PathBuf::from(std::ffi::OsString::from_wide(&path[..n]));
    if !chosen
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
    {
        return Err(tr_format!(
            "请使用 .{ext} 扩展名", "Use the .{ext} extension", "請使用 .{ext} 副檔名"
        ));
    }
    Ok(Some(chosen))
}

// Use non-replacing moves for PNGs and asset directories. A second export
// of the same Markdown file leaves every older set of figures untouched.
fn publish_new(from: &Path, to: &Path) -> Result<(), String> {
    let wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>()
    };
    if unsafe { MoveFileW(wide(from).as_ptr(), wide(to).as_ptr()) } == 0 {
        return Err("保存失败，文件名已占用或目录不可写".into());
    }
    Ok(())
}

#[derive(Default)]
struct Staging {
    document: Option<PathBuf>,
    images: Option<PathBuf>,
    written: usize,
}
impl Drop for Staging {
    fn drop(&mut self) {
        if let Some(path) = &self.document {
            let _ = fs::remove_file(path);
        }
        if let Some(folder) = &self.images {
            // Only paths exclusively created by this export are ours.
            for i in 1..=self.written {
                let _ = fs::remove_file(folder.join(figure(i)));
            }
            let _ = fs::remove_dir(folder);
        }
    }
}

fn save(
    source: &Source,
    blocks: &[Block],
    path: &Path,
    single: Option<Rect>,
) -> Result<String, String> {
    let parent = path.parent().ok_or("未选择保存位置")?;
    let mut uuid = [0u8; 16];
    if unsafe {
        BCryptGenRandom(
            null_mut(),
            uuid.as_mut_ptr(),
            16,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    } < 0
    {
        return Err(WRITE_FAILED.into());
    }
    let id = format!("{:032x}", u128::from_le_bytes(uuid));
    let temp = parent.join(format!(".document-{id}.tmp"));
    let mut stage = Staging::default();
    let mut file = File::create_new(&temp).map_err(|_| WRITE_FAILED)?;
    stage.document = Some(temp.clone());
    if let Some(rect) = single {
        source.png(&file, rect)?;
        drop(file);
        publish_new(&temp, path)?;
    } else {
        let base = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("document");
        let name = format!("{base}_images-{id}");
        let assets = parent.join(&name);
        let staging = parent.join(format!(".document-images-{id}"));
        for block in blocks.iter().filter(|b| b.kind == Kind::Figure) {
            let rect = block.rect.filter(|&r| source.valid(r)).ok_or(UNFRAMED)?;
            if stage.images.is_none() {
                fs::create_dir(&staging).map_err(|_| WRITE_FAILED)?;
                stage.images = Some(staging.clone());
            }
            let png = File::create_new(staging.join(figure(stage.written + 1)))
                .map_err(|_| WRITE_FAILED)?;
            stage.written += 1;
            source.png(&png, rect)?;
        }
        let relative = name.replace('%', "%25").replace('#', "%23");
        file.write_all(compose(source, blocks, &relative).as_bytes())
            .and_then(|_| file.sync_all())
            .map_err(|_| WRITE_FAILED)?;
        drop(file);
        if stage.images.is_some() {
            publish_new(&staging, &assets)?;
            stage.images = Some(assets);
        }
        // Publish the document last. On failure the previous document and
        // its images remain intact and Staging removes this attempt only.
        fs::rename(&temp, path).map_err(|_| WRITE_FAILED)?;
        stage.images = None;
    }
    stage.document = None;
    Ok(tr_format!(
        "已导出：{}", "Exported · {}", "已匯出：{}",
        path.file_name().unwrap_or_default().to_string_lossy()
    ))
}

pub(super) fn run(
    action: Action,
    owner: usize,
    width: u32,
    height: u32,
    bottom_up_bgra: &[u8],
    blocks: &[Block],
) -> Result<String, String> {
    let owner = owner as HWND;
    let mut pid = 0;
    if owner.is_null()
        || unsafe { GetWindowThreadProcessId(owner, &mut pid) } == 0
        || pid != std::process::id()
    {
        return Err("窗口已关闭".into());
    }
    let count = u64::from(width) * u64::from(height);
    if !(1..=33_554_432).contains(&count) || bottom_up_bgra.len() != count as usize * 4 {
        return Err(INVALID.into());
    }
    let source = Source {
        w: width,
        h: height,
        pixels: bottom_up_bgra,
    };
    match action {
        Action::CopyMarkdown => {
            let markdown = compose(&source, blocks, "document_images");
            if markdown.is_empty() || markdown.contains('\0') {
                return Err("没有可复制的内容".into());
            }
            let text = wide(&markdown);
            clipboard(owner, 13, text.len() * 2, |dst| {
                for (pair, unit) in dst.chunks_exact_mut(2).zip(text) {
                    pair.copy_from_slice(&unit.to_le_bytes());
                }
            })
        }
        Action::CopyFigure(rect) | Action::SaveFigure(rect) => {
            if !source.valid(rect) {
                return Err(INVALID.into());
            }
            if matches!(action, Action::CopyFigure(_)) {
                return source.copy(owner, rect);
            }
            let name = blocks
                .iter()
                .filter(|b| b.kind == Kind::Figure)
                .position(|b| b.rect == Some(rect))
                .map_or_else(|| "figure.png".into(), |i| figure(i + 1));
            let Some(path) = choose(owner, Some(name))? else {
                return Ok(String::new());
            };
            save(&source, blocks, &path, Some(rect))
        }
        Action::ExportMarkdown => {
            if blocks
                .iter()
                .any(|b| b.kind == Kind::Figure && !b.rect.is_some_and(|rect| source.valid(rect)))
            {
                return Err(UNFRAMED.into());
            }
            let Some(path) = choose(owner, None)? else {
                return Ok(String::new());
            };
            save(&source, blocks, &path, None)
        }
    }
}
