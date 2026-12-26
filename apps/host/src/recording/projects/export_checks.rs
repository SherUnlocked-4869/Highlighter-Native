//! Decide which components this command actually uses. Check only trusted
//! filter fragments built by media.rs. An annotation can contain filter names,
//! so its text and paths must never be parsed for capabilities or printed.
use super::*;

const CANCELLED: &str = "已取消导出";
const PROBE: &str = "无法读取 FFmpeg 导出组件，请检查 FFmpeg";
const WRITE: &str = "无法写入导出目录，请检查权限和磁盘";
const FULL: &str = "导出磁盘空间不足";
const CONFLICT: &str = "导出文件已存在，未覆盖，请重新导出";
const NO_FILTER: &str = "FFmpeg 缺少导出所需滤镜";
const NO_FORMAT: &str = "FFmpeg 不支持此导出容器";
const INPUT: &str = "无法读取导出素材，请检查原片和分轨";

pub(super) struct Needs<'a> {
    pub format: &'a str,
    pub tracks: usize,
    pub text: bool,
    pub cuts: bool,
    pub video: &'a str,
}

impl Needs<'_> {
    pub fn check(&self, ffmpeg: &Path, cancel: &AtomicBool) -> Result<(), &'static str> {
        self.validate(|option| {
            let raw = encoder::capabilities_cancellable(ffmpeg, option, Some(cancel));
            if cancel.load(Ordering::Acquire) {
                return Err(CANCELLED);
            }
            let bytes = raw.filter(|v| !v.is_empty()).ok_or(PROBE)?;
            Ok(String::from_utf8_lossy(&bytes).into_owned())
        })
    }

    fn validate(
        &self,
        read: impl Fn(&str) -> Result<String, &'static str>,
    ) -> Result<(), &'static str> {
        let muxers = read("-muxers")?;
        if !muxers.lines().any(|line| {
            let mut values = line.split_whitespace();
            values.next() == Some("E")
                && values
                    .next()
                    .is_some_and(|names| names.split(',').any(|name| name == self.format))
        }) {
            return Err(NO_FORMAT);
        }
        let encoders = parse_encoder_names(&read("-encoders")?);
        let has = |name: &str| encoders.iter().any(|encoder| encoder == name);
        match self.format {
            "mp4" if !has("libx264") => return Err("FFmpeg 缺少 MP4 视频编码器（libx264）"),
            "webm" if !has("libvpx") => return Err("FFmpeg 缺少 WebM 视频编码器（libvpx）"),
            "gif" if !has("gif") => return Err("FFmpeg 缺少 GIF 导出编码器（gif）"),
            "mp4" if self.tracks != 0 && !has("aac") => {
                return Err("FFmpeg 缺少 MP4 音频编码器（aac）");
            }
            "webm" if self.tracks != 0 && !has("libvorbis") => {
                return Err("FFmpeg 缺少 WebM 音频编码器（libvorbis）");
            }
            _ => {}
        }

        let names = parse_filter_names(&read("-filters")?);
        let missing = |filters: &[&str]| filters.iter().any(|&n| !names.iter().any(|v| v == n));
        if self.text && missing(&["drawtext"]) {
            return Err("FFmpeg 缺少文字标注滤镜（drawtext）");
        }
        if self.video.contains("zoompan=") && missing(&["zoompan"]) {
            return Err("FFmpeg 缺少局部放大滤镜（zoompan）");
        }
        if self.format == "gif" && missing(&["split", "palettegen", "paletteuse"]) {
            return Err("FFmpeg 缺少 GIF 调色板滤镜");
        }
        if missing(&["scale", "setsar"])
            || (self.video.starts_with("fps=") && missing(&["fps"]))
            || (self.video.contains(",pad=") && missing(&["format", "pad"]))
            || (self.video.contains("overlay=") && missing(&["split", "trim", "geq", "overlay"]))
            || (self.cuts && missing(&["select", "setpts"]))
        {
            return Err("FFmpeg 缺少画面处理滤镜");
        }
        if self.tracks != 0
            && (missing(&["aresample", "aformat", "volume", "alimiter"])
                || (self.tracks > 1 && missing(&["amix"]))
                || (self.cuts && missing(&["anull", "asetnsamples", "aselect", "asetpts"])))
        {
            return Err("FFmpeg 缺少音频处理滤镜");
        }
        Ok(())
    }
}

fn cause(bytes: &[u8]) -> &'static str {
    let text = String::from_utf8_lossy(bytes).to_ascii_lowercase();
    let contains = |tokens: &[&str]| tokens.iter().any(|t| text.contains(t));
    if ffmpeg_disk_failure(&text) {
        FULL
    } else if contains(&["already exists", "file exists", "not overwriting"]) {
        CONFLICT
    } else if contains(&[
        "no such filter",
        "filter not found",
        "error initializing filter",
    ]) {
        NO_FILTER
    } else if contains(&[
        "unknown encoder",
        "encoder not found",
        "error selecting an encoder",
    ]) {
        "FFmpeg 缺少导出所需编码器"
    } else if contains(&[
        "unable to choose an output format",
        "output format is not known",
    ]) {
        NO_FORMAT
    } else if contains(&[
        "error opening input",
        "no such file",
        "invalid data found",
        "matches no streams",
    ]) {
        INPUT
    } else if contains(&[
        "permission denied",
        "access is denied",
        "read-only file system",
        "error opening output",
    ]) {
        WRITE
    } else {
        "导出失败"
    }
}

fn write_error(e: io::Error) -> &'static str {
    match e.kind() {
        io::ErrorKind::AlreadyExists => CONFLICT,
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => FULL,
        _ => WRITE,
    }
}

// An exclusive child directory on the target volume keeps -n and cleanup
// independent of similarly named exports. Never remove the destination.
pub(super) struct Staging {
    dir: PathBuf,
    pub file: PathBuf,
    conflict: bool,
}

impl Staging {
    pub fn create(path: &Path, format: &str) -> Result<Self, &'static str> {
        let dir = path.with_file_name(format!(".{}", unique_id(&[])));
        fs::create_dir(&dir).map_err(write_error)?;
        Ok(Self {
            file: dir.join(format!("part.{format}")),
            dir,
            conflict: false,
        })
    }

    pub fn finish(
        mut self,
        dest: &Path,
        success: bool,
        cancelled: bool,
        tail: &[u8],
    ) -> Result<(), &'static str> {
        let reason = cause(tail);
        self.conflict = !success && reason == CONFLICT;
        if cancelled {
            return Err(CANCELLED);
        }
        if !success
            || !self
                .file
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() > 0)
        {
            return Err(reason);
        }
        if !publish_media(&self.file, dest) {
            let error = io::Error::last_os_error();
            return Err(if dest.exists() {
                CONFLICT
            } else {
                write_error(error)
            });
        }
        // We no longer own anything at the old staging path.
        self.file.clear();
        Ok(())
    }
}
impl Drop for Staging {
    fn drop(&mut self) {
        if !self.conflict && !self.file.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.file);
        }
        let _ = fs::remove_dir(&self.dir);
    }
}

#[cfg(test)]
mod tests;
