//! Watermark defaults belong to the current Native account. Only explicit
//! preferences and applied watermark text are saved, never the dated render.
use super::preferences;
use windows_sys::Win32::{Foundation::SYSTEMTIME, System::SystemInformation::GetLocalTime};

const KEY: &str = "ScreenshotWatermark";
pub const MAX_UNITS: usize = 256;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Watermark {
    pub content: String,
    pub opacity: u8,
    pub date: bool,
    pub color: u32,
}

impl Default for Watermark {
    fn default() -> Self {
        Self {
            content: String::new(),
            opacity: 80,
            date: false,
            color: 0xffffff,
        }
    }
}

impl Watermark {
    pub fn read() -> Self {
        preferences::binary(KEY, 2048)
            .ok()
            .flatten()
            .and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok())
            .filter(|w| w.valid())
            .unwrap_or_default()
    }

    fn valid(&self) -> bool {
        self.opacity <= 100
            && self.color <= 0xffffff
            && self.content.encode_utf16().count() <= MAX_UNITS
            && !self.content.chars().any(char::is_control)
    }

    pub fn save(&self) -> Result<(), &'static str> {
        if !self.valid() {
            return Err("水印文字限单行，最多 256 个 UTF-16 单元");
        }
        if serde_json::to_vec(self).is_ok_and(|bytes| preferences::set_binary(KEY, &bytes)) {
            Ok(())
        } else {
            Err("水印设置保存失败")
        }
    }

    pub(crate) fn suffix(&self) -> Vec<u16> {
        if !self.date {
            return Vec::new();
        }
        let mut t = SYSTEMTIME::default();
        unsafe { GetLocalTime(&mut t) };
        format!(
            "{:04}{:02}{:02}{:02}{:02}{:02}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
        )
        .encode_utf16()
        .collect()
    }
}
