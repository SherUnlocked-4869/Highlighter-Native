//! Recording status wire format shared by the host, controls and workbench.
//! Phase, error and audio codes are part of the existing x64 command protocol.

pub const PHASE_IDLE: u8 = 1;
pub const PHASE_STARTING: u8 = 2;
pub const PHASE_RECORDING: u8 = 3;
pub const PHASE_STOPPING: u8 = 4;
pub const PHASE_ERROR: u8 = 5;
pub const PHASE_PAUSED: u8 = 6;
pub const PHASE_SAVED: u8 = 7;
pub const PHASE_PARTIAL: u8 = 8;
pub const PHASE_CANCELLED: u8 = 9;
pub const PHASE_DISCARDED: u8 = 10;
pub const ERROR_CONTROLS: u8 = 14;
pub const ERROR_INDEX: u8 = 15;
pub const ERROR_SLOW: u8 = 16;
pub const ERROR_RECOVERY_MARKER: u8 = 17;
pub const ERROR_MEDIA_CONFLICT: u8 = 18;
pub const ERROR_APP_TARGET: u8 = 19;
pub const ERROR_SETTINGS: u8 = 20;
pub const ERROR_AUDIO_REQUEST: u8 = 21;
pub const ERROR_NO_MONITOR: u8 = 1;
pub const ERROR_NO_ENCODER: u8 = 2;
pub const ERROR_OUTPUT: u8 = 3;
pub const ERROR_CAPTURE: u8 = 4;
pub const ERROR_ENCODER: u8 = 5;
pub const ERROR_REGION: u8 = 6;
pub const ERROR_WINDOW_CLOSED: u8 = 7;
pub const ERROR_WINDOW_MINIMIZED: u8 = 8;
pub const ERROR_WINDOW_RESIZED: u8 = 9;
pub const ERROR_WINDOW_BLOCKED: u8 = 10;
pub const ERROR_DISK: u8 = 11;
pub const ERROR_ENCODER_H264: u8 = 12;
pub const ERROR_ENCODER_AAC: u8 = 13;
pub const AUDIO_TRACK_SYSTEM: u8 = 1;
pub const AUDIO_TRACK_MIC: u8 = 2;
pub const AUDIO_WARNING_SYSTEM_FAILED: u8 = 1;
pub const AUDIO_WARNING_MIC_FAILED: u8 = 2;
pub const AUDIO_WARNING_ALL_FAILED: u8 = 3;
pub const AUDIO_WARNING_MIX_FAILED: u8 = 4;
pub const AUDIO_WARNING_MUX_FAILED: u8 = 5;
pub const AUDIO_WARNING_TRACK_SAVE: u8 = 6;
pub const AUDIO_WARNING_WAVE_LIMIT: u8 = 7;
pub const AUDIO_WARNING_APPLICATION_INTERRUPTED: u8 = 8;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub phase: u8,
    pub elapsed_secs: u32,
    pub error_code: u8,
    pub audio_tracks: u8,
    pub audio_warning: u8,
    pub audio_known: bool,
    pub countdown_secs: u8,
    /// Bit masks for the system source (1) and microphone (2). These are
    /// distinct from the streams actually present in the published video.
    pub capture_failed: u8,
    pub partial_audio: u8,
    pub partial_pending: u8,
    pub application_audio: bool,
}
impl Status {
    pub fn input_warning(&self) -> Option<&'static str> {
        if self.audio_warning == AUDIO_WARNING_WAVE_LIMIT {
            return Some(match self.capture_failed {
                AUDIO_TRACK_MIC => "麦克风达到 WAV 时长上限",
                AUDIO_TRACK_SYSTEM if self.application_audio => "应用声达到 WAV 时长上限",
                AUDIO_TRACK_SYSTEM => "系统声达到 WAV 时长上限",
                _ => "音轨达到 WAV 时长上限",
            });
        }
        match self.capture_failed {
            AUDIO_TRACK_MIC => Some("麦克风采集中断"),
            AUDIO_TRACK_SYSTEM if self.audio_warning == AUDIO_WARNING_APPLICATION_INTERRUPTED => Some("应用声音中断，未改录系统声音"),
            AUDIO_TRACK_SYSTEM if self.application_audio => Some("应用声音不可用，未改录系统声音"),
            3 if self.application_audio => Some("应用声音与麦克风均不可用"),
            AUDIO_TRACK_SYSTEM => Some("系统声音采集中断"),
            3 => Some("系统声与麦克风采集中断"),
            _ => None,
        }
    }

    pub fn fragment_notice(&self) -> Option<&'static str> {
        match self.partial_audio {
            AUDIO_TRACK_MIC => Some("麦克风片段已另存至录制目录下的 PartialAudio，未混入视频。"),
            AUDIO_TRACK_SYSTEM if self.application_audio => Some("应用声音片段已另存至录制目录下的 PartialAudio，未混入视频。"),
            AUDIO_TRACK_SYSTEM => Some("系统声音片段已另存至录制目录下的 PartialAudio，未混入视频。"),
            3 => Some("两条中断音轨已另存至录制目录下的 PartialAudio，未混入视频。"),
            _ => None,
        }
    }

    pub fn active(&self) -> bool {
        matches!(
            self.phase,
            PHASE_STARTING | PHASE_RECORDING | PHASE_PAUSED | PHASE_STOPPING
        )
    }

    pub fn tracks_key(&self) -> &'static str {
        match (self.application_audio, self.audio_tracks) {
            (true, AUDIO_TRACK_SYSTEM) => "实际保留音轨：应用声音",
            (true, 3) => "实际保留音轨：应用声音 + 麦克风",
            _ => audio_tracks_key(self.audio_tracks),
        }
    }

    pub fn warning_key(&self) -> &'static str {
        match (self.application_audio, self.audio_warning) {
            (true, AUDIO_WARNING_SYSTEM_FAILED) => "应用声音不可用，未改录系统声音",
            (true, AUDIO_WARNING_ALL_FAILED) => "应用声音与麦克风均不可用",
            _ => audio_warning_key(self.audio_warning),
        }
    }
}
pub fn audio_tracks_key(tracks: u8) -> &'static str {
    match tracks & (AUDIO_TRACK_SYSTEM | AUDIO_TRACK_MIC) {
        t if t == AUDIO_TRACK_SYSTEM | AUDIO_TRACK_MIC => "实际保留音轨：系统声音 + 麦克风",
        AUDIO_TRACK_SYSTEM => "实际保留音轨：系统声音",
        AUDIO_TRACK_MIC => "实际保留音轨：麦克风",
        _ => "实际保留音轨：无声",
    }
}
pub fn audio_warning_key(code: u8) -> &'static str {
    match code {
        AUDIO_WARNING_SYSTEM_FAILED => "系统声音采集失败（权限或设备不可用），已保留其余可用音轨",
        AUDIO_WARNING_MIC_FAILED => "麦克风采集失败（权限拒绝或设备断开），已保留其余可用音轨",
        AUDIO_WARNING_ALL_FAILED => "系统声音与麦克风均未能采集，已保留无声视频",
        AUDIO_WARNING_MIX_FAILED => "混音失败，已回退为单一音轨",
        AUDIO_WARNING_MUX_FAILED => "音频合并失败，已保留无声视频",
        AUDIO_WARNING_TRACK_SAVE => "视频已保存，分轨未完整保存，请重试恢复",
        AUDIO_WARNING_WAVE_LIMIT => "音轨达到 WAV 时长上限",
        AUDIO_WARNING_APPLICATION_INTERRUPTED => "应用声音中断，未改录系统声音",
        _ => "",
    }
}
pub fn result_label(phase: u8) -> &'static str {
    match phase {
        PHASE_SAVED => "录制已保存",
        PHASE_PARTIAL => "录制中断，已保存部分视频",
        PHASE_ERROR => "录制失败",
        PHASE_DISCARDED => "录制已丢弃",
        PHASE_CANCELLED => "已取消录制",
        _ => "未录制",
    }
}
pub fn error_key(code: u8) -> &'static str {
    match code {
        ERROR_SLOW => "编码速度不足，已提前停止，请降低帧率或缩小录制范围",
        ERROR_CONTROLS => "无法安全显示录制控制条，已取消录制",
        ERROR_INDEX => "视频已保存，项目记录写入失败，请打开保存目录",
        ERROR_RECOVERY_MARKER => "视频和项目已保存，完成标记写入失败，请重试恢复",
        ERROR_MEDIA_CONFLICT => "录制文件冲突，已保留素材，未覆盖已有文件",
        ERROR_NO_MONITOR => "找不到所选的录制显示器",
        ERROR_NO_ENCODER => {
            "未找到可用的 FFmpeg 编码组件（请安装完整版并加入 PATH，或将 ffmpeg.exe 放在程序目录）"
        }
        ERROR_OUTPUT => "无法创建录制保存目录",
        ERROR_CAPTURE => "屏幕捕获启动或读取失败",
        ERROR_ENCODER => "FFmpeg 编码进程异常退出，录制文件可能不完整",
        ERROR_REGION => "区域录制选区已失效，请重新框选",
        ERROR_WINDOW_CLOSED => "录制窗口已关闭或不可见，录制已结束",
        ERROR_WINDOW_MINIMIZED => "录制窗口已最小化；请还原窗口后继续录制或重新开始",
        ERROR_WINDOW_RESIZED => "录制窗口尺寸已变化，录制已结束",
        ERROR_WINDOW_BLOCKED => "所选窗口无法捕获（可能已禁止捕获或受保护）",
        ERROR_DISK => "无法写入录制文件（磁盘空间不足或路径不可写）",
        ERROR_APP_TARGET => "目标应用已变更或无法验证，请重新选择窗口。未改录系统声音。",
        ERROR_SETTINGS => crate::settings::recording::LOAD_ERROR,
        ERROR_AUDIO_REQUEST => "录制目标或声音设置已变更，请确认后重新开始录制。",
        ERROR_ENCODER_H264 => "FFmpeg 缺少 H.264（libx264）视频编码支持，请更换完整版 FFmpeg",
        ERROR_ENCODER_AAC => "FFmpeg 缺少 AAC 音频编码支持，请关闭声音录制或更换完整版 FFmpeg",
        _ => "录制失败",
    }
}
/// Pack phase, elapsed seconds and error code into the usize reply used by
/// the existing host command channel.
pub fn pack(status: &Status) -> usize {
    let phase = usize::from(status.phase.clamp(1, PHASE_DISCARDED));
    let elapsed = (status.elapsed_secs as usize) & 0xffff_ffff;
    let error = usize::from(status.error_code);
    let tracks = usize::from(status.audio_tracks & 3);
    let warning = usize::from(status.audio_warning & 15);
    let known = usize::from(status.audio_known);
    let detail = if status.phase == PHASE_STARTING {
        status.countdown_secs.min(99)
    } else {
        (status.capture_failed & 3) | ((status.partial_audio & 3) << 2)
            | ((status.partial_pending & 3) << 4)
    };
    phase
        | (elapsed << 8)
        | (error << 40)
        | (tracks << 48)
        | (warning << 50)
        | (known << 54)
        | (usize::from(detail) << 55)
        | (usize::from(status.application_audio) << 62)
}
pub fn unpack(value: usize) -> Status {
    let phase = (value & 0xff) as u8;
    let detail = ((value >> 55) & 0x7f) as u8;
    let audio = if phase == PHASE_STARTING { 0 } else { detail };
    Status {
        phase,
        application_audio: (value >> 62) & 1 != 0,
        elapsed_secs: ((value >> 8) & 0xffff_ffff) as u32,
        error_code: ((value >> 40) & 0xff) as u8,
        audio_tracks: ((value >> 48) & 3) as u8,
        audio_warning: ((value >> 50) & 15) as u8,
        audio_known: ((value >> 54) & 1) != 0,
        countdown_secs: if phase == PHASE_STARTING { detail } else { 0 },
        capture_failed: audio & 3,
        partial_audio: (audio >> 2) & 3,
        partial_pending: (audio >> 4) & 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_status_round_trips_and_preserves_nonzero_reply() {
        for (phase, secs, err) in [
            (PHASE_IDLE, 0, 0),
            (PHASE_STARTING, 59, 0),
            (PHASE_RECORDING, 3600, 0),
            (PHASE_PAUSED, 42, 0),
            (PHASE_STOPPING, 12, 0),
            (PHASE_ERROR, 77, ERROR_ENCODER),
        ] {
            let status = Status {
                phase,
                elapsed_secs: secs,
                error_code: err,
                audio_tracks: AUDIO_TRACK_SYSTEM | AUDIO_TRACK_MIC,
                audio_warning: AUDIO_WARNING_MIX_FAILED,
                audio_known: true,
                countdown_secs: 0,
                ..Default::default()
            };
            let packed = pack(&status);
            assert_ne!(packed, 0);
            assert_eq!(unpack(packed), status);
        }
        assert!(
            Status {
                phase: PHASE_STOPPING,
                ..Default::default()
            }
            .active()
        );
        assert!(
            Status {
                phase: PHASE_PAUSED,
                ..Default::default()
            }
            .active()
        );
        assert!(
            !Status {
                phase: PHASE_IDLE,
                ..Default::default()
            }
            .active()
        );
        assert_eq!(unpack(0), Status::default());
    }
}
