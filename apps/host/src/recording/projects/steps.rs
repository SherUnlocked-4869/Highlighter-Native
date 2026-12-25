//! Export only individually reviewed original frames. The confirmation carries
//! a digest per image. Do not keep a decoded frame or write any working file
//! while the user is still deciding which markers to include.
use super::*;
use crate::{file_identity::Identity, sha256::Sha256};
use std::os::windows::fs::OpenOptionsExt;
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ};

type Result<T> = std::result::Result<T, &'static str>;
const CHANGED: &str = "步骤图片与预览不一致，请返回重新核对";
const FOLDER: &str = "步骤导出目录已变化或不可写，请重新选择";
const WRITE: &str = "写入步骤失败，请检查磁盘空间和目录权限";
const CANCELLED: &str = "已取消导出步骤";

fn digest(bytes: &[u8]) -> Result<[u8; 32]> {
    let mut hash = Sha256::new()?;
    hash.update(bytes)?;
    hash.finish()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct StepProof {
    pub point: FramePoint,
    hash: [u8; 32],
    pub bytes: u64,
}

impl StepProof {
    pub fn preview(point: FramePoint, target: &str) -> Result<(Self, Vec<u8>)> {
        let bytes = point.png(target)?;
        let width = u32::from_be_bytes(bytes[16..20].try_into().map_err(|_| CHANGED)?);
        let height = u32::from_be_bytes(bytes[20..24].try_into().map_err(|_| CHANGED)?);
        if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 9_000_000 {
            return Err("步骤画面超过 900 万像素，请跳过此标记");
        }
        let proof = Self {
            point,
            hash: digest(&bytes)?,
            bytes: bytes.len() as u64,
        };
        Ok((proof, bytes))
    }
}

#[derive(Clone)]
pub struct StepSpec {
    pub proof: StepProof,
    pub description: String,
}

fn frame_name(index: usize) -> String {
    format!("step-{:03}.png", index + 1)
}

fn markdown(steps: &[StepSpec]) -> String {
    use std::fmt::Write;
    let mut doc = format!("# {}\n", platform_win::locale::tr("操作步骤"));
    for (i, step) in steps.iter().enumerate() {
        let t = step.proof.point.time_ms();
        let n = i + 1;
        let _ = writeln!(
            doc,
            "\n## {n:02} · {:02}:{:02}:{:02}.{:03}\n",
            t / 3_600_000,
            t / 60_000 % 60,
            t / 1000 % 60,
            t % 1000
        );
        // Descriptions are user text, not inline HTML, links or image URLs.
        for line in step
            .description
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            for ch in line.chars().filter(|c| !c.is_control()) {
                if "\\`*_{}[]()<>#+-.!|~&=".contains(ch) {
                    doc.push('\\');
                }
                doc.push(ch);
            }
            doc.push_str("\n\n");
        }
        let _ = writeln!(doc, "![{n:02}]({})", frame_name(i));
    }
    doc
}

fn directory(path: &Path) -> Result<(u32, u64)> {
    let id = Identity::directory(path).map_err(|_| FOLDER)?;
    Ok((id.volume, id.index))
}

fn existing(path: &Path) -> Option<(u64, Identity)> {
    let file = fs::File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    Identity::read(&file, false).ok()
}

struct Staged {
    path: PathBuf,
    key: (u32, u64),
    owned: Vec<(PathBuf, (u64, Identity))>,
    published: bool,
}

impl Staged {
    fn create(folder: &Path) -> Result<Self> {
        if !folder.is_absolute() {
            return Err(FOLDER);
        }
        directory(folder)?;
        let path = folder.join(format!(".Highlighter-Steps-{}.partial", unique_id(&[])));
        fs::create_dir(&path).map_err(|_| FOLDER)?;
        let key = directory(&path)?;
        Ok(Self {
            path,
            key,
            owned: vec![],
            published: false,
        })
    }

    fn check(&self) -> Result<()> {
        if self.published
            || directory(&self.path)? != self.key
            || self
                .owned
                .iter()
                .any(|(path, id)| existing(path) != Some(*id))
            || fs::read_dir(&self.path).map_err(|_| FOLDER)?.count() != self.owned.len()
        {
            return Err(FOLDER);
        }
        Ok(())
    }

    fn write(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        if directory(&self.path)? != self.key {
            return Err(FOLDER);
        }
        let path = self.path.join(name);
        let mut out = fs::File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(&path)
            .map_err(|_| WRITE)?;
        let (_, initial) = Identity::read(&out, false).map_err(|_| WRITE)?;
        let result = out.write_all(bytes).and_then(|_| out.sync_all());
        // The modification time is not final until Windows closes the writer.
        drop(out);
        let (len, id) = existing(&path).ok_or(WRITE)?;
        if (id.volume, id.index) != (initial.volume, initial.index) {
            return Err(FOLDER);
        }
        if result.is_err() || len != bytes.len() as u64 {
            let _ = fs::remove_file(path);
            return Err(WRITE);
        }
        self.owned.push((path, (len, id)));
        Ok(())
    }

    fn publish(&mut self, dest: &Path) -> Result<()> {
        self.check()?;
        if !publish_media(&self.path, dest) {
            return Err(FOLDER);
        }
        self.published = true;
        Ok(())
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if self.published || directory(&self.path) != Ok(self.key) {
            return;
        }
        // A foreign or replaced file never becomes ours to delete.
        for (path, id) in &self.owned {
            if existing(path) == Some(*id) {
                let _ = fs::remove_file(path);
            }
        }
        let _ = fs::remove_dir(&self.path);
    }
}

pub struct StepExport {
    target: String,
    steps: Vec<StepSpec>,
    stage: Staged,
    dest: PathBuf,
}

impl StepExport {
    pub fn new(folder: &Path, target: String, steps: Vec<StepSpec>) -> Result<Self> {
        let Some(first) = steps.first() else {
            return Err("请至少选择一个标记");
        };
        if steps.len() > markers::LIMIT
            || steps.iter().any(|s| {
                s.proof.point.source != first.proof.point.source
                    || s.description.chars().count() > 4096
            })
            || steps
                .windows(2)
                .any(|p| p[0].proof.point.time_ms() >= p[1].proof.point.time_ms())
            || FrameSource::read(&target)? != first.proof.point.source
        {
            return Err(CHANGED);
        }
        let stage = Staged::create(folder)?;
        let mut now = SYSTEMTIME::default();
        unsafe {
            GetLocalTime(&mut now);
        }
        let name = format!(
            "Highlighter-Steps-{:04}{:02}{:02}-{:02}{:02}{:02}",
            now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond
        );
        let mut dest = folder.join(&name);
        for n in 2..=1000 {
            if !dest.try_exists().map_err(|_| FOLDER)? {
                break;
            }
            dest = folder.join(format!("{name}-{n}"));
        }
        Ok(Self {
            target,
            steps,
            stage,
            dest,
        })
    }

    pub fn completed(&self) -> usize {
        self.stage.owned.len().min(self.steps.len())
    }

    pub fn run(&mut self, cancel: &AtomicBool, done: &AtomicU32) -> Result<PathBuf> {
        let path = valid_media_path(&self.target)?;
        let (id, _lock) = FrameSource::locked(&path)?;
        if self.steps[0].proof.point.source != id {
            return Err(CHANGED);
        }
        self.write_with(cancel, done, |point, path| point.png(path))
    }

    fn write_with(
        &mut self,
        cancel: &AtomicBool,
        done: &AtomicU32,
        mut extract: impl FnMut(FramePoint, &str) -> Result<Vec<u8>>,
    ) -> Result<PathBuf> {
        self.stage.check()?;
        let check = || {
            if cancel.load(Ordering::Acquire) {
                Err(CANCELLED)
            } else {
                Ok(())
            }
        };
        for index in self.completed()..self.steps.len() {
            check()?;
            let proof = self.steps[index].proof;
            let bytes = extract(proof.point, &self.target)?;
            check()?;
            if bytes.len() as u64 != proof.bytes || digest(&bytes)? != proof.hash {
                return Err(CHANGED);
            }
            self.stage.write(&frame_name(index), &bytes)?;
            done.store((index + 1) as u32, Ordering::Release);
        }
        check()?;
        if self.stage.owned.len() == self.steps.len() {
            self.stage
                .write("steps.md", markdown(&self.steps).as_bytes())?;
        }
        check()?;
        self.stage.publish(&self.dest)?;
        Ok(self.dest.clone())
    }
}

#[cfg(test)]
mod tests;
