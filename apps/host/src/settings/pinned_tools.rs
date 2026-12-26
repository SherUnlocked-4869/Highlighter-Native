//! Stable identifiers for the two optional screenshot slots. Selection toolbar
//! order, command shortcuts and transient layout indices are unrelated.
use super::preferences;

pub(super) const KEY: &str = "ScreenshotPinnedToolsV1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Extra {
    Table = 1,
    Mosaic = 2,
    Privacy = 3,
    Pen = 4,
    Highlighter = 5,
    Ellipse = 6,
    Line = 7,
    Number = 8,
    Watermark = 9,
    Lens = 10,
    Picker = 11,
    Palette = 12,
    Long = 13,
    RegionVideo = 14,
    Qr = 15,
    Annotate = 16,
    DocumentMenu = 17,
    Pdf = 18,
    Style = 19,
    LivePin = 20,
    Translate = 21,
    ImageTranslate = 22,
    Redo = 23,
}

impl Extra {
    pub const CHOICES: [(Self, &'static str); 23] = [
        (Self::Table, "表格"),
        (Self::Mosaic, "马赛克"),
        (Self::Privacy, "一键隐私涂抹"),
        (Self::Pen, "画笔"),
        (Self::Highlighter, "高亮"),
        (Self::Ellipse, "椭圆"),
        (Self::Line, "直线"),
        (Self::Number, "序号"),
        (Self::Watermark, "水印"),
        (Self::Lens, "放大镜"),
        (Self::Picker, "取色"),
        (Self::Palette, "颜色"),
        (Self::Redo, "重做"),
        (Self::Long, "长截图"),
        (Self::RegionVideo, "区域录制"),
        (Self::Qr, "二维码识别"),
        (Self::Annotate, "文字标注"),
        (Self::DocumentMenu, "文档 · 预览或快速转换…"),
        (Self::Pdf, "导出 PDF"),
        (Self::Style, "成品样式"),
        (Self::LivePin, "实时贴图"),
        (Self::Translate, "翻译 · 发送识别文字和指令"),
        (Self::ImageTranslate, "图片翻译 · 发送选区图片"),
    ];

    pub fn from_id(id: u8) -> Option<Self> {
        Self::CHOICES
            .iter()
            .find(|(tool, _)| *tool as u8 == id)
            .map(|v| v.0)
    }

    pub fn label(self) -> &'static str {
        Self::CHOICES
            .iter()
            .find(|(tool, _)| *tool == self)
            .unwrap()
            .1
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Slots([Option<Extra>; 2]);

impl Slots {
    pub fn get(self, slot: usize) -> Option<Extra> {
        self.0.get(slot).copied().flatten()
    }

    pub fn replace(mut self, slot: usize, value: Option<Extra>) -> Option<Self> {
        if slot >= self.0.len() || value.is_some() && self.0[1 - slot] == value {
            return None;
        }
        self.0[slot] = value;
        Some(self)
    }

    pub fn tools(self) -> impl Iterator<Item = Extra> {
        self.0.into_iter().flatten()
    }

    pub(super) fn decode(value: u32) -> Option<Self> {
        let [a, b, 0, 0] = value.to_le_bytes() else {
            return None;
        };
        let mut slots = Self::default();
        for (i, id) in [a, b].into_iter().enumerate() {
            if id != 0 {
                slots = slots.replace(i, Some(Extra::from_id(id)?))?;
            }
        }
        Some(slots)
    }

    fn encode(self) -> u32 {
        let [a, b] = self.0.map(|tool| tool.map_or(0, |v| v as u8));
        u32::from_le_bytes([a, b, 0, 0])
    }

    pub fn load() -> Self {
        preferences::get(KEY)
            .and_then(Self::decode)
            .unwrap_or_default()
    }

    pub fn save(self) -> bool {
        preferences::set(KEY, self.encode())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_replace_remove_and_reset_keep_stable_ids_and_slot_order() {
        let empty = Slots::default();
        assert_eq!(Slots::decode(0), Some(empty));
        let one = empty.replace(1, Some(Extra::Table)).unwrap();
        assert_eq!(one.encode(), 0x0100);
        let two = one.replace(0, Some(Extra::Mosaic)).unwrap();
        assert_eq!(
            two.tools().collect::<Vec<_>>(),
            [Extra::Mosaic, Extra::Table]
        );
        assert_eq!(two.replace(0, None), Some(one));
        assert!(two.replace(0, Some(Extra::Table)).is_none());
        assert!(two.replace(2, None).is_none());
        for (tool, name) in Extra::CHOICES {
            assert_eq!(tool.label(), name);
            let slots = empty.replace(0, Some(tool)).unwrap();
            assert_eq!(Slots::decode(slots.encode()), Some(slots));
        }
        for invalid in [0x0101, 0xff, 0x10000, u32::MAX] {
            assert!(Slots::decode(invalid).is_none());
        }
    }
}
