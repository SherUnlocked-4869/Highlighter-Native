//! Video-recording workbench preferences. Recorded pixels and output paths are
//! never stored here; only the current user's chosen controls are persisted.
use crate::preferences;
use serde::{Deserialize, Serialize};

pub const KEY: &str = "RecordingSettingsV1";
const LAST_OUTPUT_KEY: &str = "RecordingLastOutput";
pub const MAX_BYTES: usize = 16 * 1024;
pub const LOAD_ERROR: &str = "无法读取录屏设置，未开始录制。请重新检查声音设置。";
pub const FRAME_RATES: [u32; 5] = [5, 16, 24, 30, 60];
pub const QUALITY_LEVELS: [&str; 3] = ["standard", "high", "ultra"];
pub const COUNTDOWNS: [u32; 3] = [0, 3, 5];
pub const GAIN_LEVELS: [u32; 6] = [50, 75, 100, 125, 150, 200];
pub const MODES: [&str; 3] = ["display", "window", "region"];
pub const DEFAULT_FRAME_RATE: u32 = 24;
pub const DEFAULT_QUALITY: &str = "standard";
pub const DEFAULT_COUNTDOWN: u32 = 3;
pub const DEFAULT_MODE: &str = "display";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordingSettings {
    pub frame_rate: u32,
    pub quality: String,
    pub countdown: u32,
    #[serde(default = "default_audio_system")]
    pub audio_system: bool,
    /// Applies only to the playback track of an explicit window recording.
    #[serde(default)]
    pub audio_window_only: bool,
    #[serde(default = "default_audio_microphone")]
    pub audio_microphone: bool,
    #[serde(default = "default_gain")]
    pub audio_system_gain: u32,
    #[serde(default = "default_gain")]
    pub audio_microphone_gain: u32,
    #[serde(default)]
    pub audio_microphone_device_id: String,
    #[serde(default)]
    pub cursor_highlight: bool,
    #[serde(default = "default_mode")]
    pub last_mode: String,
    pub save_directory: String,
    pub last_display_id: String,
}
fn default_audio_system() -> bool {
    true
}
fn default_audio_microphone() -> bool {
    false
}
fn default_gain() -> u32 {
    100
}
fn default_mode() -> String {
    DEFAULT_MODE.to_owned()
}
impl Default for RecordingSettings {
    fn default() -> Self {
        Self {
            frame_rate: DEFAULT_FRAME_RATE,
            quality: DEFAULT_QUALITY.to_owned(),
            countdown: DEFAULT_COUNTDOWN,
            audio_system: true,
            audio_window_only: false,
            audio_microphone: false,
            audio_system_gain: 100,
            audio_microphone_gain: 100,
            audio_microphone_device_id: String::new(),
            cursor_highlight: false,
            last_mode: DEFAULT_MODE.to_owned(),
            save_directory: String::new(),
            last_display_id: String::new(),
        }
    }
}
fn validate(value: RecordingSettings) -> Option<RecordingSettings> {
    if !FRAME_RATES.contains(&value.frame_rate)
        || !QUALITY_LEVELS.contains(&value.quality.as_str())
        || !COUNTDOWNS.contains(&value.countdown)
        || !GAIN_LEVELS.contains(&value.audio_system_gain)
        || !GAIN_LEVELS.contains(&value.audio_microphone_gain)
        || value.audio_microphone_device_id.len() > 512
        || value.audio_microphone_device_id.contains('\0')
        || !MODES.contains(&value.last_mode.as_str())
        || value.save_directory.len() > 1024
        || value.save_directory.contains('\0')
        || value.last_display_id.len() > 128
        || value.last_display_id.contains('\0')
    {
        return None;
    }
    Some(value)
}
impl RecordingSettings {
    pub fn application_audio(&self) -> bool {
        self.audio_system && self.audio_window_only
    }

    pub fn load() -> Self {
        // Reading a page is harmless. Even its fallback must not turn on
        // playback after a failed read, or be sent as recording consent.
        Self::load_for_recording().unwrap_or_else(|_| Self {
            audio_system: false,
            ..Self::default()
        })
    }

    pub fn load_for_recording() -> Result<Self, &'static str> {
        Self::decode(preferences::binary(KEY, MAX_BYTES))
    }

    fn decode(read: Result<Option<Vec<u8>>, ()>) -> Result<Self, &'static str> {
        // A clean install has no saved settings. An unreadable or malformed
        // value must never be treated as a clean install at startup.
        let Some(bytes) = read.map_err(|_| LOAD_ERROR)? else {
            return Ok(Self::default());
        };
        serde_json::from_slice::<RecordingSettings>(&bytes)
            .ok()
            .map(|mut value| {
                if !MODES.contains(&value.last_mode.as_str()) {
                    value.last_mode = DEFAULT_MODE.to_owned();
                }
                value
            })
            .and_then(validate)
            .ok_or(LOAD_ERROR)
    }
    pub fn save(&self) -> bool {
        let Some(value) = validate(self.clone()) else {
            return false;
        };
        let Ok(bytes) = serde_json::to_vec(&value) else {
            return false;
        };
        bytes.len() <= MAX_BYTES && preferences::set_binary(KEY, &bytes)
    }
    pub fn save_changes(&self, next: RecordingSettings) -> Option<RecordingSettings> {
        // Do not replace a newer source choice with a stale UI snapshot
        // when changing an unrelated option such as the display.
        if Self::load_for_recording().as_ref() != Ok(self) {
            return None;
        }
        let value = validate(next)?;
        value.save().then_some(value)
    }
}
/// Last completed output path for display in the workbench. Kept out of
/// settings backups because it describes one local file, not a preference.
pub fn last_output() -> Option<String> {
    let bytes = preferences::binary(LAST_OUTPUT_KEY, 4096).ok()??;
    let text = String::from_utf8(bytes).ok()?;
    (!text.trim().is_empty()).then_some(text)
}
pub fn set_last_output(path: &std::path::Path) -> bool {
    let text = path.to_string_lossy();
    text.len() <= 4096 && preferences::set_binary(LAST_OUTPUT_KEY, text.as_bytes())
}

pub fn quality_key(quality: &str) -> &'static str {
    match quality {
        "high" => "高质量",
        "ultra" => "极高画质",
        _ => "标准画质",
    }
}
pub fn frame_rate_key(frame_rate: u32) -> &'static str {
    match frame_rate {
        5 => "5 帧/秒",
        16 => "16 帧/秒",
        30 => "30 帧/秒",
        60 => "60 帧/秒",
        _ => "24 帧/秒",
    }
}
pub fn countdown_key(seconds: u32) -> &'static str {
    match seconds {
        0 => "无倒计时",
        5 => "5 秒倒计时",
        _ => "3 秒倒计时",
    }
}
pub fn gain_key(gain: u32) -> &'static str {
    match gain {
        50 => "50%",
        75 => "75%",
        125 => "125%",
        150 => "150%",
        200 => "200%",
        _ => "100%",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_absent_recording_preferences_use_first_run_defaults() {
        let decode = RecordingSettings::decode;
        assert_eq!(decode(Ok(None)), Ok(RecordingSettings::default()));
        assert_eq!(decode(Err(())), Err(LOAD_ERROR));
        assert_eq!(decode(Ok(Some(b"broken".to_vec()))), Err(LOAD_ERROR));
        let mut muted = RecordingSettings { audio_system: false, audio_window_only: true, ..Default::default() };
        assert_eq!(decode(Ok(Some(serde_json::to_vec(&muted).unwrap()))), Ok(muted.clone()));
        muted.frame_rate = 99;
        assert_eq!(decode(Ok(Some(serde_json::to_vec(&muted).unwrap()))), Err(LOAD_ERROR));
    }

    #[test]
    fn defaults_validation_and_keys_follow_original_recording_options() {
        let value = RecordingSettings::default();
        assert_eq!(value.frame_rate, 24);
        assert_eq!(value.quality, "standard");
        assert_eq!(value.countdown, 3);
        assert!(value.audio_system);
        assert!(!value.application_audio());
        assert!(!value.audio_microphone);
        assert_eq!(value.audio_system_gain, 100);
        assert_eq!(value.audio_microphone_gain, 100);
        assert!(validate(value.clone()).is_some());
        let mut bad = value.clone();
        bad.frame_rate = 99;
        assert!(validate(bad).is_none());
        let mut bad = value.clone();
        bad.quality = "lossless".into();
        assert!(validate(bad).is_none());
        let mut bad = value.clone();
        bad.countdown = 4;
        assert!(validate(bad).is_none());
        let mut bad = value.clone();
        bad.audio_microphone_gain = 999;
        assert!(validate(bad).is_none());
        assert_eq!(quality_key("standard"), "标准画质");
        assert_eq!(quality_key("high"), "高质量");
        assert_eq!(quality_key("ultra"), "极高画质");
        assert_eq!(frame_rate_key(60), "60 帧/秒");
        assert_eq!(countdown_key(0), "无倒计时");
        assert_eq!(gain_key(150), "150%");
        let legacy: RecordingSettings = serde_json::from_str(
            r#"{"frame_rate":30,"quality":"high","countdown":0,"save_directory":"","last_display_id":""}"#,
        )
        .unwrap();
        assert!(legacy.audio_system);
        assert!(!legacy.application_audio());
        assert!(!legacy.audio_microphone);
        assert_eq!(legacy.audio_system_gain, 100);
        assert_eq!(legacy.audio_microphone_gain, 100);
        assert_eq!(legacy.frame_rate, 30);
    }
}
