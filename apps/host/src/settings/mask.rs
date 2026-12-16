//! CSS-compatible capture mask. Store the editor's text so decimal alpha
//! values round-trip; convert to GDI COLORREF once at capture creation.
use super::preferences;
const KEY: &str = "SelectionMask";
const DEFAULT: &str = "rgba(0,0,0,.46)";

pub struct Overlay {
    pub(crate) color: u32,
    pub(crate) original: u8,
    pub(crate) outline: u32,
}
fn bgr(rgb: u32) -> u32 {
    (rgb & 0xff00) | ((rgb & 255) << 16) | ((rgb >> 16) & 255)
}

fn decode(value: &str) -> Option<(u32, u8)> {
    let value = value.trim().to_ascii_lowercase();
    if value == "transparent" {
        return Some((0, 0));
    }
    if let Some(hex) = value.strip_prefix('#') {
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let full = match hex.len() {
            3 | 4 => hex.chars().flat_map(|c| [c, c]).collect::<String>(),
            6 | 8 => hex.to_owned(),
            _ => return None,
        };
        let color = u32::from_str_radix(&full[..6], 16).ok()?;
        let alpha = if full.len() == 8 {
            u8::from_str_radix(&full[6..], 16).ok()?
        } else {
            255
        };
        return Some((bgr(color), alpha));
    }
    let (args, opacity) = if let Some(args) = value.strip_prefix("rgba(") {
        (args, true)
    } else {
        (value.strip_prefix("rgb(")?, false)
    };
    let mut it = args.strip_suffix(')')?.split(',').map(str::trim);
    let mut component = || it.next()?.parse::<u8>().ok().map(u32::from);
    let color = component()? | component()? << 8 | component()? << 16;
    let alpha = if opacity {
        let item = it.next()?;
        let v = if let Some(p) = item.strip_suffix('%') {
            p.parse::<f32>().ok()? / 100.
        } else {
            item.parse::<f32>().ok()?
        };
        if !(0.0..=1.).contains(&v) {
            return None;
        }
        (v * 255.).round() as u8
    } else {
        255
    };
    it.next().is_none().then_some((color, alpha))
}
pub fn text() -> String {
    preferences::binary(KEY, 96)
        .ok()
        .flatten()
        .and_then(|b| String::from_utf8(b).ok())
        .filter(|s| decode(s).is_some())
        .unwrap_or_else(|| DEFAULT.to_owned())
}
pub fn save(value: &str) -> Result<(), &'static str> {
    let value = value.trim();
    if value.len() > 96 || decode(value).is_none() {
        return Err("请输入 rgba(0,0,0,.46)、#RRGGBBAA 或 transparent。");
    }
    preferences::set_binary(KEY, value.as_bytes())
        .then_some(())
        .ok_or("无法保存截图选区遮罩")
}
impl Default for Overlay {
    fn default() -> Self {
        let (color, opacity) = decode(&text()).unwrap_or((0, 117));
        let outline = preferences::get("MainColor").map(bgr).unwrap_or(0x00ad64);
        Self {
            color,
            original: 255 - opacity,
            outline,
        }
    }
}
