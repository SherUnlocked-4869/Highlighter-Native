//! Read-only inspection and import of original Highlighter ZIP backups.
//! Only plain screenshots in standard ZIP32 containers are imported; the
//! source archive is never modified, and Native single-file backups keep
//! their existing account-bound path.
use super::*;
use flate2::read::DeflateDecoder;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::time::{SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Storage::FileSystem::MoveFileW;

const EOCD: [u8; 4] = [0x50, 0x4b, 0x05, 0x06];
const CENTRAL: [u8; 4] = [0x50, 0x4b, 0x01, 0x02];
const LOCAL: [u8; 4] = [0x50, 0x4b, 0x03, 0x04];
const MAX_ZIP_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_CENTRAL_BYTES: u64 = 16 * 1024 * 1024;
const MAX_ENTRIES: usize = 5000;
const MAX_ENTRY_BYTES: u64 = 140 * 1024 * 1024;
const MAX_PIXELS: u64 = 33_554_432;
const SAMPLE_NAMES: usize = 8;
const INVALID_PNG: &str = "PNG 无效或超出限制";
const UNSAFE_PATH: &str = "路径不安全";
const READ_FAILED: &str = "读取失败";
const ENCRYPTED_ENTRY: &str = "加密条目（需原版密码）";
const NON_PNG: &str = "非 PNG 文件（未映射）";
const DIRECTORY: &str = "目录条目";
const UNSUPPORTED_ZIP: &str = "ZIP64 或压缩方式不支持";
const TOO_LARGE: &str = "条目过大";
const TARGET_EXISTS: &str = "目标文件已存在";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    NativeDirectory,
    NativeArchive,
    LegacyZip,
    Unknown,
}

/// Distinguish Native folder backups, account-bound `.hnbackup` files and
/// original Highlighter ZIP archives without opening encrypted payloads.
pub fn classify(path: &Path) -> SourceKind {
    let Ok(meta) = fs::symlink_metadata(path) else { return SourceKind::Unknown };
    if meta.is_dir() {
        return if path.join(super::MANIFEST).is_file() {
            SourceKind::NativeDirectory
        } else {
            SourceKind::Unknown
        };
    }
    if !meta.is_file() {
        return SourceKind::Unknown;
    }
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
    if name.ends_with(".hnbackup") {
        SourceKind::NativeArchive
    } else if name.ends_with(".zip") {
        SourceKind::LegacyZip
    } else {
        SourceKind::Unknown
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegacyStatus {
    Supported,
    Conflict,
    Skipped,
}

#[derive(Clone, Debug)]
pub struct LegacyEntry {
    pub name: String,
    pub bytes: u64,
    pub status: LegacyStatus,
    pub reason: Option<&'static str>,
}

#[derive(Clone, Debug)]
pub struct LegacyPreview {
    pub path: PathBuf,
    pub entries: usize,
    pub supported: usize,
    pub conflicts: usize,
    pub skipped: usize,
    pub supported_bytes: u64,
    pub encrypted: bool,
    pub reasons: Vec<(&'static str, usize)>,
    pub supported_names: Vec<String>,
    pub conflict_names: Vec<String>,
    pub skipped_names: Vec<String>,
    pub target_available: bool,
}

#[derive(Clone, Debug)]
pub struct LegacyImport {
    pub imported: usize,
    pub conflicts: usize,
    pub skipped: usize,
    pub imported_bytes: u64,
}

#[derive(Clone)]
struct ZipEntry {
    name: String,
    flags: u16,
    method: u16,
    crc: u32,
    compressed: u64,
    size: u64,
    offset: u64,
    time: u16,
    date: u16,
    directory: bool,
    zip64: bool,
}

struct ZipArchive {
    file: fs::File,
    len: u64,
    entries: Vec<ZipEntry>,
}

fn le16(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?))
}
fn le32(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

fn safe_name(raw: &[u8]) -> Option<String> {
    let name = String::from_utf8_lossy(raw).replace('\\', "/");
    if name.is_empty() || name.len() > 1024 || name.chars().any(char::is_control) {
        return None;
    }
    let trimmed = name.trim_end_matches('/');
    if trimmed.is_empty() || trimmed.starts_with('/') || trimmed.contains(':') {
        return None;
    }
    if trimmed.split('/').any(|part| part.is_empty() || part == "." || part == "..") {
        return None;
    }
    Some(name)
}

impl ZipArchive {
    fn open(path: &Path) -> Result<Self, &'static str> {
        let meta = fs::symlink_metadata(path).map_err(|_| "请选择有效的原版备份 ZIP 文件。")?;
        if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err("请选择有效的原版备份 ZIP 文件。");
        }
        if meta.len() > MAX_ZIP_BYTES {
            return Err("原版 ZIP 过大，未导入。");
        }
        let mut file = fs::File::open(path).map_err(|_| "无法读取原版 ZIP 文件。")?;
        let len = meta.len();
        let tail_len = len.min(22 + 65_535) as usize;
        file.seek(SeekFrom::Start(len - tail_len as u64)).map_err(|_| "原版 ZIP 损坏或不是有效的 ZIP 文件，未导入。")?;
        let mut tail = vec![0u8; tail_len];
        file.read_exact(&mut tail).map_err(|_| "原版 ZIP 损坏或不是有效的 ZIP 文件，未导入。")?;
        let eocd = (0..tail.len().saturating_sub(21))
            .rev()
            .find(|&i| tail[i..i + 4] == EOCD)
            .ok_or("原版 ZIP 损坏或不是有效的 ZIP 文件，未导入。")?;
        let disk = le16(&tail, eocd + 4).unwrap_or(1);
        let cd_disk = le16(&tail, eocd + 6).unwrap_or(1);
        let count_disk = le16(&tail, eocd + 8).unwrap_or(0);
        let count = le16(&tail, eocd + 10).unwrap_or(0);
        let cd_size = le32(&tail, eocd + 12).unwrap_or(u32::MAX);
        let cd_offset = le32(&tail, eocd + 16).unwrap_or(u32::MAX);
        let comment = le16(&tail, eocd + 20).unwrap_or(u16::MAX) as usize;
        if disk != 0
            || cd_disk != 0
            || count_disk != count
            || count == u16::MAX
            || cd_size == u32::MAX
            || cd_offset == u32::MAX
            || cd_size as usize > MAX_CENTRAL_BYTES as usize
            || eocd + 22 + comment > tail.len()
            || u64::from(cd_offset) + u64::from(cd_size) > len
        {
            return Err("原版 ZIP 损坏或使用了不支持的 ZIP64 格式，未导入。");
        }
        let count = count as usize;
        if count > MAX_ENTRIES {
            return Err("原版 ZIP 条目过多，未导入。");
        }
        file.seek(SeekFrom::Start(u64::from(cd_offset))).map_err(|_| "原版 ZIP 损坏或不是有效的 ZIP 文件，未导入。")?;
        let mut central = vec![0u8; cd_size as usize];
        file.read_exact(&mut central).map_err(|_| "原版 ZIP 损坏或不是有效的 ZIP 文件，未导入。")?;
        let mut entries = Vec::with_capacity(count);
        let mut pos = 0usize;
        for _ in 0..count {
            if central.get(pos..pos + 4) != Some(&CENTRAL) {
                return Err("原版 ZIP 损坏或不是有效的 ZIP 文件，未导入。");
            }
            let flags = le16(&central, pos + 8).ok_or("原版 ZIP 损坏或不是有效的 ZIP 文件，未导入。")?;
            let method = le16(&central, pos + 10).ok_or("原版 ZIP 损坏或不是有效的 ZIP 文件，未导入。")?;
            let time = le16(&central, pos + 12).ok_or("原版 ZIP 损坏或不是有效的 ZIP 文件，未导入。")?;
            let date = le16(&central, pos + 14).ok_or("原版 ZIP 损坏或不是有效的 ZIP 文件，未导入。")?;
            let crc = le32(&central, pos + 16).ok_or("原版 ZIP 损坏或不是有效的 ZIP 文件，未导入。")?;
            let compressed = le32(&central, pos + 20).ok_or("原版 ZIP 损坏或不是有效的 ZIP 文件，未导入。")?;
            let size = le32(&central, pos + 24).ok_or("原版 ZIP 损坏或不是有效的 ZIP 文件，未导入。")?;
            let name_len = le16(&central, pos + 28).ok_or("原版 ZIP 损坏或不是有效的 ZIP 文件，未导入。")? as usize;
            let extra_len = le16(&central, pos + 30).ok_or("原版 ZIP 损坏或不是有效的 ZIP 文件，未导入。")? as usize;
            let comment_len = le16(&central, pos + 32).ok_or("原版 ZIP 损坏或不是有效的 ZIP 文件，未导入。")? as usize;
            let external = le32(&central, pos + 38).ok_or("原版 ZIP 损坏或不是有效的 ZIP 文件，未导入。")?;
            let offset = le32(&central, pos + 42).ok_or("原版 ZIP 损坏或不是有效的 ZIP 文件，未导入。")?;
            let next = pos + 46 + name_len + extra_len + comment_len;
            if next > central.len() {
                return Err("原版 ZIP 损坏或不是有效的 ZIP 文件，未导入。");
            }
            let raw_name = &central[pos + 46..pos + 46 + name_len];
            let name = String::from_utf8_lossy(raw_name).replace('\\', "/");
            let zip64 = compressed == u32::MAX || size == u32::MAX || offset == u32::MAX;
            let directory = name.ends_with('/') || (external >> 16) & 0x10 != 0;
            entries.push(ZipEntry {
                name,
                flags,
                method,
                crc,
                compressed: u64::from(compressed),
                size: u64::from(size),
                offset: u64::from(offset),
                time,
                date,
                directory,
                zip64,
            });
            pos = next;
        }
        Ok(Self { file, len, entries })
    }

    fn data_start(&mut self, entry: &ZipEntry) -> Result<u64, &'static str> {
        if entry.offset + 30 > self.len {
            return Err(READ_FAILED);
        }
        self.file.seek(SeekFrom::Start(entry.offset)).map_err(|_| READ_FAILED)?;
        let mut header = [0u8; 30];
        self.file.read_exact(&mut header).map_err(|_| READ_FAILED)?;
        if header[..4] != LOCAL {
            return Err(READ_FAILED);
        }
        let name_len = le16(&header, 26).ok_or(READ_FAILED)? as u64;
        let extra_len = le16(&header, 28).ok_or(READ_FAILED)? as u64;
        let start = entry.offset + 30 + name_len + extra_len;
        if start.checked_add(entry.compressed).is_none_or(|end| end > self.len) {
            return Err(READ_FAILED);
        }
        Ok(start)
    }

    fn prefix(&mut self, entry: &ZipEntry, limit: usize) -> Result<Vec<u8>, &'static str> {
        if entry.flags & 1 != 0 || entry.zip64 || entry.directory || !matches!(entry.method, 0 | 8) {
            return Err(READ_FAILED);
        }
        let start = self.data_start(entry)?;
        self.file.seek(SeekFrom::Start(start)).map_err(|_| READ_FAILED)?;
        let mut out = Vec::new();
        match entry.method {
            0 => {
                let take = entry.size.min(limit as u64) as usize;
                out.resize(take, 0);
                self.file.read_exact(&mut out).map_err(|_| READ_FAILED)?;
            }
            8 => {
                let decoder = DeflateDecoder::new((&mut self.file).take(entry.compressed));
                decoder.take(limit as u64).read_to_end(&mut out).map_err(|_| READ_FAILED)?;
            }
            _ => return Err(READ_FAILED),
        }
        Ok(out)
    }

    fn read_full(&mut self, entry: &ZipEntry) -> Result<Vec<u8>, &'static str> {
        if entry.flags & 1 != 0 || entry.zip64 || entry.directory || !matches!(entry.method, 0 | 8) {
            return Err(READ_FAILED);
        }
        if entry.size > MAX_ENTRY_BYTES {
            return Err(TOO_LARGE);
        }
        let start = self.data_start(entry)?;
        self.file.seek(SeekFrom::Start(start)).map_err(|_| READ_FAILED)?;
        let mut out = Vec::new();
        match entry.method {
            0 => {
                out.resize(entry.size as usize, 0);
                self.file.read_exact(&mut out).map_err(|_| READ_FAILED)?;
            }
            8 => {
                let decoder = DeflateDecoder::new((&mut self.file).take(entry.compressed));
                decoder
                    .take(entry.size.saturating_add(1))
                    .read_to_end(&mut out)
                    .map_err(|_| READ_FAILED)?;
            }
            _ => return Err(READ_FAILED),
        }
        if out.len() as u64 != entry.size {
            return Err(INVALID_PNG);
        }
        let mut crc = flate2::Crc::new();
        crc.update(&out);
        if crc.sum() != entry.crc {
            return Err(INVALID_PNG);
        }
        Ok(out)
    }
}

fn png_dimensions(header: &[u8]) -> Option<(u32, u32)> {
    if header.len() < 24
        || header[..8] != *b"\x89PNG\r\n\x1a\n"
        || header[8..12] != [0, 0, 0, 13]
        || header[12..16] != *b"IHDR"
    {
        return None;
    }
    let width = u32::from_be_bytes(header[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(header[20..24].try_into().ok()?);
    if width == 0
        || height == 0
        || width > 262_144
        || height > 33_554_432
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        return None;
    }
    Some((width, height))
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &byte in bytes {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
    }
    hash
}

fn dos_local(date: u16, time: u16) -> String {
    let year = 1980 + u32::from((date >> 9) & 0x7f);
    let month = u32::from((date >> 5) & 0x0f);
    let day = u32::from(date & 0x1f);
    let hour = u32::from((time >> 11) & 0x1f);
    let minute = u32::from((time >> 5) & 0x3f);
    let second = u32::from(time & 0x1f) * 2;
    if (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && hour <= 23
        && minute <= 59
        && second <= 58
    {
        format!("{year:04}{month:02}{day:02}{hour:02}{minute:02}{second:02}")
    } else {
        "19800101000000".to_owned()
    }
}

fn target_key(entry: &ZipEntry, index: usize, width: u32, height: u32) -> String {
    let seed = format!("{index}\0{}\0{}\0{}", entry.name, entry.crc, entry.size);
    let stamp = fnv1a(seed.as_bytes());
    format!(
        "{stamp:020}-{}-region-{width}-{height}",
        dos_local(entry.date, entry.time)
    )
}

fn target_exists(dir: &Path, prefix: &str, key: &str) -> bool {
    let path = dir.join(format!("{prefix}{key}.png"));
    ["png", "thumb", "tags", "ocr"].into_iter().any(|ext| {
        !matches!(fs::symlink_metadata(path.with_extension(ext)), Err(e) if e.kind() == io::ErrorKind::NotFound)
    })
}

struct PlanEntry {
    status: LegacyStatus,
    key: Option<String>,
    index: usize,
}

struct Plan {
    preview: LegacyPreview,
    items: Vec<PlanEntry>,
}

fn build_plan(path: &Path, target: Option<&(PathBuf, String)>) -> Result<Plan, &'static str> {
    let mut archive = ZipArchive::open(path)?;
    let entries = archive.entries.len();
    let mut items = Vec::with_capacity(entries);
    let mut reasons: std::collections::BTreeMap<&'static str, usize> = std::collections::BTreeMap::new();
    let mut supported = 0usize;
    let mut conflicts = 0usize;
    let mut skipped = 0usize;
    let mut supported_bytes = 0u64;
    let mut encrypted = false;
    let mut supported_names = Vec::new();
    let mut conflict_names = Vec::new();
    let mut skipped_names = Vec::new();
    for index in 0..entries {
        let raw = archive.entries[index].clone();
        let name = raw.name.clone();
        let mut status = LegacyStatus::Skipped;
        let mut reason: Option<&'static str> = None;
        let mut key = None;
        if safe_name(raw.name.as_bytes()).is_none() {
            reason = Some(UNSAFE_PATH);
        } else if raw.directory {
            reason = Some(DIRECTORY);
        } else if raw.flags & 1 != 0 {
            encrypted = true;
            reason = Some(ENCRYPTED_ENTRY);
        } else if raw.zip64 || !matches!(raw.method, 0 | 8) {
            reason = Some(UNSUPPORTED_ZIP);
        } else if raw.size > MAX_ENTRY_BYTES {
            reason = Some(TOO_LARGE);
        } else if !name.to_ascii_lowercase().ends_with(".png") {
            reason = Some(NON_PNG);
        } else {
            match archive.prefix(&raw, 33).ok().and_then(|header| png_dimensions(&header)) {
                Some((w, h)) => {
                    let candidate = target_key(&raw, index, w, h);
                    if target.is_some_and(|(dir, prefix)| target_exists(dir, prefix, &candidate)) {
                        status = LegacyStatus::Conflict;
                        reason = Some(TARGET_EXISTS);
                        conflicts += 1;
                        if conflict_names.len() < SAMPLE_NAMES {
                            conflict_names.push(name.clone());
                        }
                    } else {
                        status = LegacyStatus::Supported;
                        key = Some(candidate);
                        supported += 1;
                        supported_bytes = supported_bytes.saturating_add(raw.size);
                        if supported_names.len() < SAMPLE_NAMES {
                            supported_names.push(name.clone());
                        }
                    }
                }
                None => reason = Some(INVALID_PNG),
            }
        }
        if status == LegacyStatus::Skipped {
            skipped += 1;
            let label = reason.unwrap_or(READ_FAILED);
            *reasons.entry(label).or_default() += 1;
            if skipped_names.len() < SAMPLE_NAMES {
                skipped_names.push(name.clone());
            }
        }
        items.push(PlanEntry {
            status,
            key,
            index,
        });
    }
    let preview = LegacyPreview {
        path: path.to_owned(),
        entries,
        supported,
        conflicts,
        skipped,
        supported_bytes,
        encrypted,
        reasons: reasons.into_iter().collect(),
        supported_names,
        conflict_names,
        skipped_names,
        target_available: target.is_some(),
    };
    Ok(Plan { preview, items })
}

/// Inspect an original ZIP read-only. Nothing is extracted or created in the
/// destination; conflicts are checked against the active captures folder.
pub fn preview(path: &Path) -> Result<LegacyPreview, &'static str> {
    if !path
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.to_ascii_lowercase().ends_with(".zip"))
    {
        return Err("请选择有效的原版备份 ZIP 文件。");
    }
    let target = gallery::legacy_target(false)?;
    match build_plan(path, target.as_ref()) {
        Ok(plan) => Ok(plan.preview),
        Err(error) if error.starts_with("原版加密备份") || error.starts_with("原版 ZIP") || error.starts_with("无法读取原版") || error.starts_with("请选择") => {
            if path
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.to_ascii_lowercase().ends_with(".hlbackup.zip"))
            {
                Err("原版加密备份（.hlbackup.zip）暂不支持直接解密，请先在原版导出未加密数据或手动迁移；原数据未改动。")
            } else {
                Err(error)
            }
        }
        Err(error) => Err(error),
    }
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), &'static str> {
    use std::os::windows::ffi::OsStrExt;
    let temp = path.with_extension(format!(
        "{}.{}.import",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let mut file = fs::File::create_new(&temp).map_err(|_| "无法写入截图历史")?;
    let result = file.write_all(bytes).and_then(|_| file.sync_all());
    drop(file);
    if result.is_err() {
        let _ = fs::remove_file(&temp);
        return Err("无法写入截图历史");
    }
    let wide = |path: &Path| path.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    if unsafe { MoveFileW(wide(&temp).as_ptr(), wide(path).as_ptr()) } == 0 {
        let _ = fs::remove_file(&temp);
        return Err("无法写入截图历史，目标文件可能已存在");
    }
    Ok(())
}

fn decode_thumbnail(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), &'static str> {
    use png::{BitDepth, ColorType};
    let mut decoder = png::Decoder::new_with_limits(
        Cursor::new(bytes),
        png::Limits {
            bytes: MAX_ENTRY_BYTES as usize,
        },
    );
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    let mut reader = decoder.read_info().map_err(|_| INVALID_PNG)?;
    let (width, height) = {
        let info = reader.info();
        (info.width, info.height)
    };
    if width == 0
        || height == 0
        || width > 262_144
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        return Err(INVALID_PNG);
    }
    let (color, depth) = reader.output_color_type();
    if depth != BitDepth::Eight {
        return Err(INVALID_PNG);
    }
    let channels = match color {
        ColorType::Rgb => 3usize,
        ColorType::Rgba => 4,
        ColorType::Grayscale => 1,
        ColorType::GrayscaleAlpha => 2,
        _ => return Err(INVALID_PNG),
    };
    let ratio = (280.0 / width as f64).min(160.0 / height as f64).min(1.);
    let dw = ((width as f64 * ratio).round() as usize).max(1);
    let dh = ((height as f64 * ratio).round() as usize).max(1);
    let mut thumb = Vec::with_capacity(8 + dw * dh * 4);
    thumb.extend((dw as u32).to_le_bytes());
    thumb.extend((dh as u32).to_le_bytes());
    thumb.resize(8 + dw * dh * 4, 0);
    let mut next_row = 0usize;
    let mut y = 0u32;
    while y < height {
        let row = reader.next_row().map_err(|_| INVALID_PNG)?.ok_or(INVALID_PNG)?;
        let data = row.data();
        if data.len() != width as usize * channels {
            return Err(INVALID_PNG);
        }
        while next_row < dh && (next_row * height as usize / dh) as u32 == y {
            let base = 8 + next_row * dw * 4;
            for x in 0..dw {
                let sx = x * width as usize / dw;
                let (r, g, b, a) = match channels {
                    1 => {
                        let v = data[sx];
                        (v, v, v, 255u32)
                    }
                    2 => {
                        let v = data[sx * 2];
                        (v, v, v, u32::from(data[sx * 2 + 1]))
                    }
                    3 => {
                        let i = sx * 3;
                        (data[i], data[i + 1], data[i + 2], 255u32)
                    }
                    _ => {
                        let i = sx * 4;
                        (data[i], data[i + 1], data[i + 2], u32::from(data[i + 3]))
                    }
                };
                let mix = |c: u8, a: u32| -> u8 {
                    (255 - (255 - u32::from(c)) * a / 255) as u8
                };
                let p = base + x * 4;
                thumb[p] = mix(r, a);
                thumb[p + 1] = mix(g, a);
                thumb[p + 2] = mix(b, a);
                thumb[p + 3] = 255;
            }
            next_row += 1;
        }
        y += 1;
    }
    reader.finish().map_err(|_| INVALID_PNG)?;
    if next_row != dh {
        return Err(INVALID_PNG);
    }
    Ok((width, height, thumb))
}

fn import_with_target(
    path: &Path,
    target: Option<&(PathBuf, String)>,
    cancel: &AtomicBool,
) -> Result<LegacyImport, &'static str> {
    let plan = build_plan(path, target)?;
    let (dir, prefix) = target.ok_or("截图历史目录不可用，无法导入原版截图。")?;
    if plan.preview.supported == 0 {
        return Ok(LegacyImport {
            imported: 0,
            conflicts: plan.preview.conflicts,
            skipped: plan.preview.skipped,
            imported_bytes: 0,
        });
    }
    let mut archive = ZipArchive::open(path)?;
    let mut created: Vec<PathBuf> = Vec::new();
    let result = (|| -> Result<LegacyImport, &'static str> {
        let mut imported = 0usize;
        let mut imported_bytes = 0u64;
        for item in &plan.items {
            if item.status != LegacyStatus::Supported {
                continue;
            }
            if cancel.load(Ordering::Relaxed) {
                return Err("导入已取消，已回退本次新建文件。");
            }
            let entry = archive.entries[item.index].clone();
            let key = item.key.as_deref().ok_or(READ_FAILED)?;
            let bytes = archive.read_full(&entry)?;
            let (width, height, thumb) = decode_thumbnail(&bytes)?;
            if target_key(&entry, item.index, width, height) != key {
                return Err(READ_FAILED);
            }
            let png_path = dir.join(format!("{prefix}{key}.png"));
            let thumb_path = png_path.with_extension("thumb");
            write_new(&png_path, &bytes)?;
            created.push(png_path);
            write_new(&thumb_path, &thumb)?;
            created.push(thumb_path);
            imported += 1;
            imported_bytes = imported_bytes.saturating_add(bytes.len() as u64);
        }
        Ok(LegacyImport {
            imported,
            conflicts: plan.preview.conflicts,
            skipped: plan.preview.skipped,
            imported_bytes,
        })
    })();
    if result.is_err() {
        for path in created.into_iter().rev() {
            let _ = fs::remove_file(path);
        }
    }
    result
}

/// Import supported original ZIP screenshots into the active Native history
/// directory. Existing targets are skipped as conflicts; newly created files
/// are removed if the operation fails or is cancelled.
pub fn import(path: &Path, cancel: &AtomicBool) -> Result<LegacyImport, &'static str> {
    if !path
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.to_ascii_lowercase().ends_with(".zip"))
    {
        return Err("请选择有效的原版备份 ZIP 文件。");
    }
    let target = gallery::legacy_target(true)?;
    if target.is_none() {
        return Err("截图历史目录不可用，无法导入原版截图。");
    }
    match import_with_target(path, target.as_ref(), cancel) {
        Ok(result) => Ok(result),
        Err(error) if error.starts_with("原版加密备份") || error.starts_with("原版 ZIP") || error.starts_with("无法读取原版") || error.starts_with("请选择") => {
            if path
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.to_ascii_lowercase().ends_with(".hlbackup.zip"))
            {
                Err("原版加密备份（.hlbackup.zip）暂不支持直接解密，请先在原版导出未加密数据或手动迁移；原数据未改动。")
            } else {
                Err(error)
            }
        }
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::DeflateEncoder;
    use flate2::Compression;
    use std::sync::atomic::AtomicU64;

    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(label: &str) -> PathBuf {
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hl-legacy-test-{label}-{}-{serial}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn png_bytes(width: u32, height: u32) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, width, height);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            let mut data = Vec::with_capacity((width * height * 3) as usize);
            for y in 0..height {
                for x in 0..width {
                    data.extend([(x * 40) as u8, (y * 60) as u8, 128]);
                }
            }
            writer.write_image_data(&data).unwrap();
        }
        out
    }

    fn make_zip(entries: &[(&str, &[u8], bool, bool)]) -> Vec<u8> {
        // (name, data, compress, encrypted flag)
        let mut out = Vec::new();
        let mut central = Vec::new();
        for &(name, data, compress, encrypted) in entries {
            let mut crc = flate2::Crc::new();
            crc.update(data);
            let stored;
            let payload: &[u8] = if compress {
                let mut encoder = DeflateEncoder::new(Vec::new(), Compression::fast());
                encoder.write_all(data).unwrap();
                stored = encoder.finish().unwrap();
                &stored
            } else {
                data
            };
            let flags = if encrypted { 1u16 } else { 0 };
            let method = if compress { 8u16 } else { 0 };
            let offset = out.len() as u32;
            out.extend_from_slice(&LOCAL);
            for value in [20u16, flags, method, 0, 33] {
                out.extend_from_slice(&value.to_le_bytes());
            }
            out.extend_from_slice(&crc.sum().to_le_bytes());
            out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(payload);

            central.extend_from_slice(&CENTRAL);
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            for value in [flags, method, 0, 33] {
                central.extend_from_slice(&value.to_le_bytes());
            }
            central.extend_from_slice(&crc.sum().to_le_bytes());
            central.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let offset = out.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&EOCD);
        out.extend_from_slice(&[0u8; 4]);
        for _ in 0..2 {
            out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        }
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    fn valid_capture_stem(stem: &str) -> bool {
        let parts: Vec<&str> = stem.split('-').collect();
        if parts.len() != 5 {
            return false;
        }
        parts[0].len() == 20 && parts[0].bytes().all(|b| b.is_ascii_digit())
            && parts[1].len() == 14 && parts[1].bytes().all(|b| b.is_ascii_digit())
            && parts[2] == "region"
            && parts[3].parse::<u32>().is_ok()
            && parts[4].parse::<u32>().is_ok()
    }

    #[test]
    fn classifies_sources_without_touching_account_bound_archives() {
        let dir = temp_dir("classify");
        assert_eq!(classify(&dir), SourceKind::Unknown);
        fs::write(dir.join(super::super::MANIFEST), b"x").unwrap();
        assert_eq!(classify(&dir), SourceKind::NativeDirectory);
        let archive = dir.join("old.hnbackup");
        fs::write(&archive, b"HNARCH01").unwrap();
        assert_eq!(classify(&archive), SourceKind::NativeArchive);
        let legacy = dir.join("old.hlbackup.zip");
        fs::write(&legacy, b"PK\x05\x06").unwrap();
        assert_eq!(classify(&legacy), SourceKind::LegacyZip);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn previews_supported_conflicts_and_skips_then_imports_without_overwrite() {
        let root = temp_dir("import");
        let target = root.join("captures");
        fs::create_dir_all(&target).unwrap();
        let png = png_bytes(8, 6);
        let corrupt = b"\x89PNG\r\n\x1a\nbroken".to_vec();
        let zip = make_zip(&[
            ("capture/a.png", &png, false, false),
            ("capture/b.png", &png, true, false),
            ("capture/notes.json", b"{}", false, false),
            ("capture/dir/", b"", false, false),
            ("../evil.png", &png, false, false),
            ("capture/encrypted.png", &png, false, true),
            ("capture/corrupt.png", &corrupt, false, false),
        ]);
        let zip_path = root.join("backup.zip");
        fs::write(&zip_path, &zip).unwrap();
        let target_info = (target.clone(), "HN1-".to_owned());
        let first = build_plan(&zip_path, Some(&target_info)).unwrap();
        assert_eq!(first.preview.entries, 7);
        assert_eq!(first.preview.supported, 2);
        assert_eq!(first.preview.conflicts, 0);
        assert_eq!(first.preview.skipped, 5);
        assert!(first.preview.encrypted);
        assert!(first.preview.reasons.iter().any(|(reason, count)| *reason == ENCRYPTED_ENTRY && *count == 1));
        assert!(first.preview.reasons.iter().any(|(reason, count)| *reason == UNSAFE_PATH && *count == 1));

        let imported = import_with_target(&zip_path, Some(&target_info), &AtomicBool::new(false)).unwrap();
        assert_eq!((imported.imported, imported.conflicts), (2, 0));
        let files: Vec<_> = fs::read_dir(&target).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(files.iter().filter(|name| name.ends_with(".png")).count(), 2);
        assert_eq!(files.iter().filter(|name| name.ends_with(".thumb")).count(), 2);
        for name in &files {
            assert!(name.starts_with("HN1-"));
            if name.ends_with(".png") {
                let stem = name.trim_start_matches("HN1-").trim_end_matches(".png");
                assert!(valid_capture_stem(stem), "invalid target {name}");
            }
        }

        let second = build_plan(&zip_path, Some(&target_info)).unwrap();
        assert_eq!((second.preview.supported, second.preview.conflicts), (0, 2));
        let again = import_with_target(&zip_path, Some(&target_info), &AtomicBool::new(false)).unwrap();
        assert_eq!((again.imported, again.conflicts), (0, 2));

        // Cancellation before work succeeds without adding files.
        let other = root.join("other").join("captures");
        fs::create_dir_all(&other).unwrap();
        let cancelled = import_with_target(&zip_path, Some(&(other.clone(), "HN1-".to_owned())), &AtomicBool::new(true));
        assert!(cancelled.is_err());
        assert_eq!(fs::read_dir(&other).unwrap().count(), 0);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn rejects_non_zip_and_encrypted_legacy_names() {
        let root = temp_dir("errors");
        let bad = root.join("not.zip");
        fs::write(&bad, b"hello").unwrap();
        assert!(preview(&bad).is_err());
        let encrypted = root.join("old.hlbackup.zip");
        fs::write(&encrypted, b"not a zip").unwrap();
        let error = preview(&encrypted).unwrap_err();
        assert!(error.contains("加密"), "{error}");
        let _ = fs::remove_dir_all(root);
    }
}
