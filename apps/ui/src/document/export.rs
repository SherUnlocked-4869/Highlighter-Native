//! Export in edited block order, even when it interleaves several sources.
//! Model text never supplies a file name, an image URL or the source index.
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
    CopyFigure(usize, Rect),
    SaveFigure(usize, Rect),
}

// Bind the absolute rectangle to its own source before encoding or copying.
// Identical coordinates are common on different pages of the same document.
struct Figure<'a> {
    source: &'a super::Source,
    rect: Rect,
}

impl<'a> Figure<'a> {
    fn resolve(sources: &'a [super::Source], (index, block): &(usize, Block)) -> Option<Self> {
        let source = sources.get(*index)?;
        let rect @ [x, y, r, b] = block.rect?;
        (block.kind == Kind::Figure && x < r && y < b && r <= source.width && b <= source.height)
            .then_some(Self { source, rect })
    }

    fn png(&self, file: &File) -> Result<(), String> {
        let mut out = BufWriter::with_capacity(65536, file);
        vision::write_png(
            &mut out,
            self.source.width,
            self.source.height,
            self.source.pixels.as_slice(),
            self.rect,
            &AtomicBool::new(false),
        )?;
        out.flush()
            .and_then(|_| file.sync_all())
            .map_err(|_| WRITE_FAILED.into())
    }

    fn copy(&self, owner: HWND) -> Result<String, String> {
        let [x, y, r, b] = self.rect;
        let source = self.source;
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
                let lines = source.height - b..source.height - y;
                for (row, line) in pixels.chunks_exact_mut(stride).zip(lines) {
                    let at = (line * source.width + x) as usize * 4;
                    row.copy_from_slice(&source.pixels[at..at + stride]);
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

pub(super) fn copy_text(owner: HWND, text: &str) -> Result<String, String> {
    if text.is_empty() || text.contains('\0') {
        return Err("没有可复制的内容".into());
    }
    // Encode directly into the final CF_UNICODETEXT allocation.
    let bytes = (text.encode_utf16().count() + 1) * 2;
    clipboard(owner, 13, bytes, |dst| {
        let units = text.encode_utf16().chain([0]);
        for (pair, unit) in dst.chunks_exact_mut(2).zip(units) {
            pair.copy_from_slice(&unit.to_le_bytes());
        }
    })
}

fn figure(index: usize) -> String {
    format!("figure-{index:03}.png")
}

fn compose(sources: &[super::Source], blocks: &[(usize, Block)], directory: &str) -> String {
    let mut text = String::new();
    let mut index = 0;
    for entry in blocks {
        let block = &entry.1;
        let body = block.text.trim();
        if body.is_empty() && block.kind != Kind::Figure {
            continue;
        }
        if !text.is_empty() {
            text.push('\n');
        }
        match block.kind {
            Kind::Heading => {
                text.push_str(&"######"[..usize::from(block.level.clamp(1, 6))]);
                text.push(' ');
                text.push_str(body);
            }
            Kind::Paragraph | Kind::Caption => text.push_str(body),
            Kind::Formula => {
                let (body, inline) = vision::formula_source(body);
                let inline = inline.unwrap_or(block.inline);
                text.push_str(if inline { "$" } else { "$$\n" });
                text.push_str(body);
                text.push_str(if inline { "$" } else { "\n$$" });
            }
            Kind::Figure => {
                index += 1;
                if Figure::resolve(sources, entry).is_some() {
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
            "请使用 .{ext} 扩展名",
            "Use the .{ext} extension",
            "請使用 .{ext} 副檔名"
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
    sources: &[super::Source],
    blocks: &[(usize, Block)],
    path: &Path,
    single: Option<Figure<'_>>,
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
    if let Some(image) = single {
        image.png(&file)?;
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
        // Stream one crop at a time from the shared BGRA originals. The
        // ordinal is global to the document and matches compose's links.
        for entry in blocks
            .iter()
            .filter(|(_, block)| block.kind == Kind::Figure)
        {
            let image = Figure::resolve(sources, entry).ok_or(UNFRAMED)?;
            if stage.images.is_none() {
                fs::create_dir(&staging).map_err(|_| WRITE_FAILED)?;
                stage.images = Some(staging.clone());
            }
            let png = File::create_new(staging.join(figure(stage.written + 1)))
                .map_err(|_| WRITE_FAILED)?;
            stage.written += 1;
            image.png(&png)?;
        }
        let relative = name.replace('%', "%25").replace('#', "%23");
        file.write_all(compose(sources, blocks, &relative).as_bytes())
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
        "已导出：{}",
        "Exported · {}",
        "已匯出：{}",
        path.file_name().unwrap_or_default().to_string_lossy()
    ))
}

pub(super) fn run(
    action: Action,
    owner: usize,
    sources: &[super::Source],
    blocks: &[(usize, Block)],
) -> Result<String, String> {
    let owner = owner as HWND;
    let mut pid = 0;
    if owner.is_null()
        || unsafe { GetWindowThreadProcessId(owner, &mut pid) } == 0
        || pid != std::process::id()
    {
        return Err("窗口已关闭".into());
    }
    if sources.is_empty()
        || sources.iter().any(|source| {
            let count = u64::from(source.width) * u64::from(source.height);
            !(1..=33_554_432).contains(&count) || source.pixels.len() != count as usize * 4
        })
        || blocks.iter().any(|(index, _)| *index >= sources.len())
    {
        return Err(INVALID.into());
    }
    match action {
        Action::CopyMarkdown => {
            let markdown = compose(sources, blocks, "document_images");
            copy_text(owner, &markdown)
        }
        Action::CopyFigure(source, rect) | Action::SaveFigure(source, rect) => {
            // The initiating row might have changed between render and click.
            // Never crop an arbitrary rectangle or fall back to the active page.
            let (index, entry) = blocks
                .iter()
                .filter(|(_, block)| block.kind == Kind::Figure)
                .enumerate()
                .find(|(_, (id, block))| *id == source && block.rect == Some(rect))
                .ok_or(INVALID)?;
            let image = Figure::resolve(sources, entry).ok_or(INVALID)?;
            if matches!(action, Action::CopyFigure(..)) {
                return image.copy(owner);
            }
            let Some(path) = choose(owner, Some(figure(index + 1)))? else {
                return Ok(String::new());
            };
            save(sources, blocks, &path, Some(image))
        }
        Action::ExportMarkdown => {
            if blocks.iter().any(|entry| {
                entry.1.kind == Kind::Figure && Figure::resolve(sources, entry).is_none()
            }) {
                return Err(UNFRAMED.into());
            }
            let Some(path) = choose(owner, None)? else {
                return Ok(String::new());
            };
            save(sources, blocks, &path, None)
        }
    }
}
