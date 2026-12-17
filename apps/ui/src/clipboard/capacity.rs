//! Only numeric totals cross the settings window boundary. The archive writer
//! publishes its last committed size, so refreshing neither reads nor decodes files.
use super::Panel;
use std::cell::RefCell;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};

pub(crate) const REASONS: [&str; 8] = [
    "来源应用已排除或无法识别",
    "Windows 标记为敏感的内容",
    "单项超出容量上限",
    "格式未启用或不支持",
    "文本或文件路径无效",
    "图片无效或无法解码",
    "存储空间不足",
    "剪贴板正忙或复制事件已过期",
];

#[derive(Default, Clone, Copy)]
pub(crate) struct Capacity {
    pub ordinary: usize,
    pub pinned: usize,
    pub payload: usize,
    pub thumbnails: usize,
    pub disk: Option<usize>,
    pub listening: bool,
    pub skipped: [u32; REASONS.len()],
    pub last: Option<usize>,
}
#[derive(Default)]
struct Metrics {
    value: Capacity,
    disk: Option<Arc<AtomicUsize>>,
    counts: usize,
    revision: u32,
}
thread_local! {
    static METRICS: RefCell<Metrics> = RefCell::default();
}

fn update(f: impl FnOnce(&mut Metrics)) {
    METRICS.with_borrow_mut(|m| {
        f(m);
        m.revision = m.revision.wrapping_add(1);
    });
}

pub(super) fn publish(panel: &Panel) {
    update(|m| {
        m.value.payload = panel.history.payload_bytes();
        m.value.listening = panel.recording.is_some();
        m.counts = panel.history.counts();
        m.disk = panel.archive.is_some().then(|| panel.history.disk.clone());
    });
}

// The status rail reads the same counters as Settings, without contacting
// the archive worker or materializing the pinned records.
pub(super) fn offer_pinned_filter(panel: &Panel) -> bool {
    if !panel.session || panel.pinned_only || (panel.history.counts() >> 16) & 0xffff == 0 {
        return false;
    }
    let history = &panel.history;
    let near_limit = |bytes: usize, mib: usize| mib > 0 && bytes >= (mib << 20) * 9 / 10;
    let disk = history.disk.load(Ordering::Relaxed);
    near_limit(history.payload_bytes(), history.storage.payload_mib)
        || (disk != usize::MAX && near_limit(disk, history.storage.disk_mib))
        || METRICS.with_borrow(|metrics| metrics.value.skipped[6] > 0)
}

pub(super) fn cache_image(image: &gpui::RenderImage, add: bool) {
    let size = image.size(0);
    let bytes = usize::from(size.width) * usize::from(size.height) * 4;
    update(|m| {
        let used = &mut m.value.thumbnails;
        *used = if add {
            *used + bytes
        } else {
            used.saturating_sub(bytes)
        };
    });
}
pub(super) fn skipped(reason: &str) {
    let index = match reason {
        "已跳过排除应用的内容" | "剪贴板来源无法识别，已跳过" => 0,
        "内容标记为私密，已跳过" => 1,
        "文件列表超过 256 KiB" | "图片数据过大" | "图片超过 900 万像素" => 2,
        "已跳过未开启的类型"
        | "没有可收录的文字、图片或文件列表"
        | "仅支持 Unicode 文件列表"
        | "仅支持未压缩的 DIB 图片"
        | "剪贴板中没有文本"
        | "不支持此格式" => 3,
        "已跳过空白文字"
        | "文件列表无效或超出上限"
        | "文本格式无效或长度超限"
        | "剪贴板文本为空" => 4,
        "图片格式不支持或数据不完整" => 5,
        s if s.starts_with("容量不足") || s.starts_with("磁盘软上限") => 6,
        _ => 7,
    };
    update(|m| {
        m.value.skipped[index] = m.value.skipped[index].saturating_add(1);
        m.value.last = Some(index);
    });
}

const MAGIC: usize = 0x434c << 48;
pub(super) fn word(index: usize) -> isize {
    METRICS
        .try_with(|metrics| {
            let Ok(m) = metrics.try_borrow() else {
                return 0;
            };
            let v = &m.value;
            let result = match index {
                0 => m.counts,
                1 => {
                    MAGIC
                        | m.revision as usize
                        | ((v.listening as usize) << 32)
                        | (v.last.map_or(0, |i| i + 1) << 33)
                }
                2 => v.payload | (v.thumbnails << 32),
                3 => m
                    .disk
                    .as_ref()
                    .map_or(usize::MAX, |n| n.load(Ordering::Relaxed)),
                4..=7 => {
                    let i = 2 * (index - 4);
                    v.skipped[i] as usize | ((v.skipped[i + 1] as usize) << 32)
                }
                _ => 0,
            };
            result as isize
        })
        .unwrap_or(0)
}

pub(crate) fn read(panel: HWND) -> Option<Capacity> {
    if panel.is_null() {
        return None;
    }
    let start = std::time::Instant::now();
    let get = |index| {
        let remaining = 80u32
            .checked_sub(start.elapsed().as_millis() as u32)?
            .max(1);
        let mut result = 0;
        let ok = unsafe {
            SendMessageTimeoutW(
                panel,
                highlighter_host::home::CLIP_STATS,
                index,
                0,
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                remaining,
                &mut result,
            )
        };
        (ok != 0).then_some(result)
    };
    let version = get(1)?;
    if version >> 48 != MAGIC >> 48 {
        return None;
    }
    let counts = get(0)?;
    if counts >> 32 != 1 {
        return None;
    }
    let bytes = get(2)?;
    let disk = get(3)?;
    let mut skipped = [0; REASONS.len()];
    for (i, pair) in skipped.chunks_exact_mut(2).enumerate() {
        let packed = get(i + 4)?;
        pair[0] = packed as u32;
        pair[1] = (packed >> 32) as u32;
    }
    if version != get(1)? {
        return None;
    }
    Some(Capacity {
        ordinary: counts & 65535,
        pinned: (counts >> 16) & 65535,
        payload: bytes & 0xffff_ffff,
        thumbnails: bytes >> 32,
        disk: (disk != usize::MAX).then_some(disk),
        listening: version & (1 << 32) != 0,
        skipped,
        last: ((version >> 33) & 15)
            .checked_sub(1)
            .filter(|&i| i < REASONS.len()),
    })
}
