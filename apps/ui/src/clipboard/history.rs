//! Volatile session history. Never persist content, source apps or queries.
use super::formats::{Bitmap, Content};
use gpui::RenderImage;
use std::sync::Arc;

const MAX_ITEMS: usize = 80;
const MAX_BYTES: usize = 1024 * 1024;
const MAX_PIXELS: usize = 64 * 1024 * 1024;

// GPUI's RenderImage consumes top-down BGRA. Only sample pixels needed
// for display, including when the source is a large 4K bitmap.
pub(super) fn scaled(image: &Bitmap, edge: u32) -> Arc<RenderImage> {
    let (w, h) = (image.width(), image.height());
    let divisor = w.max(h).max(edge);
    let scale = |v: u32| (u64::from(v) * u64::from(edge) / u64::from(divisor)).max(1) as u32;
    let (width, height) = (scale(w), scale(h));
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    let at = |n: u32, dim: u32, full: u32| {
        ((u64::from(n) * 2 + 1) * u64::from(full) / (u64::from(dim) * 2)) as usize
    };
    for y in 0..height {
        let row = at(y, height, h) * w as usize;
        for x in 0..width {
            let i = 4 * (row + at(x, width, w));
            pixels.extend_from_slice(&image.pixels()[i..i + 4]);
        }
    }
    let data = image::RgbaImage::from_raw(width, height, pixels).expect("one BGRA tuple per pixel");
    Arc::new(RenderImage::new([image::Frame::new(data)]))
}

fn title(text: &str) -> String {
    text.chars()
        .take(110)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

pub(super) struct Item {
    pub id: usize,
    pub content: Content,
    pub pinned: bool,
    pub preview: String,
    pub detail: String,
    pub thumbnail: Option<Arc<RenderImage>>,
    cost: usize,
}
impl Item {
    pub fn new(content: Content) -> Result<Self, &'static str> {
        let (cost, preview, detail, thumbnail) = match &content {
            Content::Text(text) => {
                if text.trim().is_empty() {
                    return Err("已跳过空白文字");
                }
                (
                    text.len(),
                    title(text),
                    format!("文字  ·  {} 字符", text.chars().count()),
                    None,
                )
            }
            Content::Files(paths) => {
                let head = paths.first().ok_or("未找到文件路径")?;
                let name = head
                    .rsplit(['\\', '/'])
                    .next()
                    .filter(|v| !v.is_empty())
                    .unwrap_or(head);
                (
                    paths.iter().map(String::len).sum(),
                    title(name),
                    format!("文件列表  ·  {} 项", paths.len()),
                    None,
                )
            }
            Content::Image(img) => {
                let bytes = img.pixels().len();
                (
                    bytes,
                    format!("图片  {} × {}", img.width(), img.height()),
                    format!("位图  ·  {:.1} MiB", bytes as f64 / 1048576.),
                    Some(scaled(img, 116)),
                )
            }
        };
        Ok(Self {
            id: 0,
            content,
            pinned: false,
            preview,
            detail,
            thumbnail,
            cost,
        })
    }
    fn matches(&self, q: &str) -> bool {
        q.is_empty()
            || self.detail.to_lowercase().contains(q)
            || match &self.content {
                Content::Text(t) => t.to_lowercase().contains(q),
                Content::Image(_) => self.preview.contains(q),
                Content::Files(paths) => paths.iter().any(|s| s.to_lowercase().contains(q)),
            }
    }
}

#[derive(Default)]
pub(super) struct History {
    items: Vec<Item>,
    next: usize,
    bytes: usize,
    pixels: usize,
    pub retired: Vec<Arc<RenderImage>>,
}

impl History {
    pub fn get(&self, id: usize) -> Option<&Item> {
        self.items.iter().find(|v| v.id == id)
    }
    pub fn len(&self) -> usize {
        self.items.len()
    }
    pub fn filtered(&self, query: &str) -> Vec<usize> {
        let query = query.trim().to_lowercase();
        self.items
            .iter()
            .filter(|item| item.matches(&query))
            .map(|v| v.id)
            .collect()
    }
    fn take(&mut self, id: usize) -> Option<Item> {
        let index = self.items.iter().position(|item| item.id == id)?;
        let item = self.items.remove(index);
        *self.used(item.thumbnail.is_some()) -= item.cost;
        Some(item)
    }
    pub fn remove(&mut self, id: usize) -> Option<Item> {
        let mut item = self.take(id)?;
        if let Some(thumb) = item.thumbnail.take() {
            self.retired.push(thumb);
        }
        Some(item)
    }
    fn used(&mut self, image: bool) -> &mut usize {
        if image {
            &mut self.pixels
        } else {
            &mut self.bytes
        }
    }
    fn place(&mut self, item: Item) {
        let index = if item.pinned {
            0
        } else {
            self.items.partition_point(|v| v.pinned)
        };
        *self.used(item.thumbnail.is_some()) += item.cost;
        self.items.insert(index, item);
    }
    pub fn pin(&mut self, id: usize) {
        if let Some(mut item) = self.take(id) {
            item.pinned = !item.pinned;
            self.place(item);
        }
    }
    pub fn clear_unpinned(&mut self) {
        while let Some(id) = self.items.last().filter(|v| !v.pinned).map(|v| v.id) {
            self.remove(id);
        }
    }
    #[cfg(any(test, feature = "input-probe"))]
    pub fn add(&mut self, text: String) -> Result<usize, &'static str> {
        self.insert(Item::new(Content::Text(text))?)
    }
    #[cfg(any(test, feature = "input-probe"))]
    pub fn insert(&mut self, incoming: Item) -> Result<usize, &'static str> {
        self.insert_preserving(incoming, None)
    }
    pub fn insert_preserving(
        &mut self,
        incoming: Item,
        preserve: Option<usize>,
    ) -> Result<usize, &'static str> {
        self.store(
            incoming,
            |v| v.pinned || Some(v.id) == preserve,
            "已达容量上限，请先取消部分置顶",
        )
    }
    // A direct offer must be immediately visible and must never evict data
    // the user already has in the panel, even if it is not pinned.
    pub(super) fn insert_direct(
        &mut self,
        incoming: Item,
        query: &str,
    ) -> Result<usize, &'static str> {
        if !incoming.matches(&query.trim().to_lowercase()) {
            return Err("不符合当前搜索，清除搜索词后请重新发送");
        }
        self.store(incoming, |_| true, "面板已满，移除部分条目后请重新发送")
    }
    fn store(
        &mut self,
        mut incoming: Item,
        kept: impl Fn(&Item) -> bool,
        full: &'static str,
    ) -> Result<usize, &'static str> {
        if let Some(id) = self
            .items
            .iter()
            .find(|v| v.cost == incoming.cost && v.content == incoming.content)
            .map(|item| item.id)
        {
            let item = self.take(id).unwrap();
            self.place(item);
            return Ok(id);
        }
        // Check pinned capacity before evicting anything. A refused insertion
        // must not partially clear an existing session.
        let image = incoming.thumbnail.is_some();
        let limit = if image { MAX_PIXELS } else { MAX_BYTES };
        let reserved: usize = self
            .items
            .iter()
            .filter(|v| kept(v) && v.thumbnail.is_some() == image)
            .map(|v| v.cost)
            .sum();
        if self.items.len() >= MAX_ITEMS && self.items.iter().all(&kept)
            || incoming.cost > limit - reserved
        {
            return Err(full);
        }
        while *self.used(image) + incoming.cost > limit {
            let old = self
                .items
                .iter()
                .rev()
                .find(|v| !kept(v) && v.thumbnail.is_some() == image)
                .unwrap()
                .id;
            self.remove(old);
        }
        if self.items.len() >= MAX_ITEMS {
            self.remove(self.items.iter().rev().find(|v| !kept(v)).unwrap().id);
        }
        self.next += 1;
        let id = self.next;
        incoming.id = id;
        self.place(incoming);
        Ok(id)
    }
}

#[test]
fn session_pipe_direct_offers_preserve_search_and_existing_entries() {
    let mut history = History::default();
    let entry = |text: &str| Item::new(Content::Text(text.to_owned())).unwrap();
    let original = "  原文\r\nAbc😀 ";
    let id = history.insert_direct(entry(original), " ABC ").unwrap();
    assert_eq!(history.filtered("abc"), [id]);
    assert_eq!(
        history.get(id).unwrap().content,
        Content::Text(original.into())
    );
    assert!(history.insert_direct(entry("无关"), "abc").is_err());
    assert_eq!(history.len(), 1);
    for n in 1..MAX_ITEMS {
        history.add(n.to_string()).unwrap();
    }
    let before = history.filtered("");
    assert!(history.insert_direct(entry("超额"), "").is_err());
    assert_eq!(history.filtered(""), before);
    assert_eq!(history.insert_direct(entry(original), "").unwrap(), id);
    assert_eq!(history.len(), MAX_ITEMS);
    assert_eq!(history.filtered("")[0], id);
}

#[test]
fn media_clip_mixed_history_and_preview_pixels() {
    let mut bytes = vec![0; 40];
    bytes[0] = 40;
    bytes[4] = 2;
    bytes[8] = 1;
    bytes[12] = 1;
    bytes[14] = 32;
    bytes.extend([3, 2, 1, 0, 255, 13, 8, 0]);
    let photo = Content::Image(Bitmap::from_dib(&bytes).unwrap());
    let mut history = History::default();
    let add = |h: &mut History, value: Content| h.insert(Item::new(value).unwrap()).unwrap();
    let id = add(&mut history, photo.clone());
    let thumb = history.get(id).unwrap().thumbnail.as_ref().unwrap().clone();
    assert_eq!(
        thumb.as_bytes(0),
        Some(&[3, 2, 1, 255, 255, 13, 8, 255][..])
    );
    let files = add(
        &mut history,
        Content::Files(vec![
            "Z:\\样本\\README.MD".into(),
            "Z:\\样本\\备用.txt".into(),
        ]),
    );
    assert_eq!(history.filtered("readme"), [files]);
    assert_eq!(history.filtered("备用"), [files]);
    assert_eq!(history.filtered("图片"), [id]);
    assert_eq!(add(&mut history, photo), id);
    assert_eq!(history.pixels, 8);
    history.pin(files);
    for n in 0..MAX_ITEMS - 2 {
        history.add(n.to_string()).unwrap();
    }
    let receipt = history
        .insert_preserving(Item::new(Content::Text("识别".into())).unwrap(), Some(id))
        .unwrap();
    assert!(history.get(receipt).is_some() && history.get(id).is_some());
    history.clear_unpinned();
    assert_eq!(history.filtered(""), [files]);
    assert!(
        history.pixels == 0
            && history.retired.len() == 1
            && Arc::ptr_eq(&history.retired[0], &thumb)
    );
}

#[test]
fn session_preserves_pins_ids_and_original_content() {
    let mut data = History::default();
    let id = data.add("  中文\r\nOne😀 ".into()).unwrap();
    data.pin(id);
    for n in 0..MAX_ITEMS + 5 {
        data.add(n.to_string()).unwrap();
    }
    assert_eq!(data.len(), MAX_ITEMS);
    assert_eq!(data.filtered("onE😀"), vec![id]);
    assert_eq!(data.add("  中文\r\nOne😀 ".into()).unwrap(), id);
    assert_eq!(data.filtered("")[0], id);
    data.clear_unpinned();
    assert_eq!(data.len(), 1);
    assert!(matches!(&data.get(id).unwrap().content,Content::Text(t) if t=="  中文\r\nOne😀 "));
    assert!(data.remove(id).is_some());
    assert!(data.get(id).is_none());
    assert_eq!(data.bytes, 0);
}

#[test]
fn pinned_capacity_rejects_without_partial_eviction() {
    let mut data = History::default();
    for i in 0..32 {
        let id = data.add(format!("{i:02}{}", "a".repeat(32765))).unwrap();
        data.pin(id);
    }
    let last = data.add("keep".into()).unwrap();
    assert!(data.add("b".repeat(64)).is_err());
    assert!(data.get(last).is_some());
    assert!(data.bytes <= MAX_BYTES);
}
