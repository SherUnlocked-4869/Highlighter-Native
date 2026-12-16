//! Volatile session history. Never persist content, source apps or queries.
const MAX_ITEMS: usize = 80;
const MAX_BYTES: usize = 1024 * 1024;

pub(super) struct Item {
    pub id: usize,
    pub text: String,
    pub pinned: bool,
    pub preview: String,
    pub count: usize,
}

#[derive(Default)]
pub(super) struct History {
    items: Vec<Item>,
    next: usize,
    bytes: usize,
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
            .filter(|item| query.is_empty() || item.text.to_lowercase().contains(&query))
            .map(|v| v.id)
            .collect()
    }
    pub fn remove(&mut self, id: usize) -> Option<Item> {
        let index = self.items.iter().position(|item| item.id == id)?;
        let item = self.items.remove(index);
        self.bytes -= item.text.len();
        Some(item)
    }
    fn place(&mut self, item: Item) {
        let index = if item.pinned {
            0
        } else {
            self.items.partition_point(|v| v.pinned)
        };
        self.bytes += item.text.len();
        self.items.insert(index, item);
    }
    pub fn pin(&mut self, id: usize) {
        if let Some(mut item) = self.remove(id) {
            item.pinned = !item.pinned;
            self.place(item);
        }
    }
    pub fn clear_unpinned(&mut self) {
        self.items.retain(|item| item.pinned);
        self.bytes = self.items.iter().map(|v| v.text.len()).sum();
    }
    pub fn add(&mut self, text: String) -> Result<usize, &'static str> {
        if text.trim().is_empty() {
            return Err("已跳过空白文字");
        }
        if let Some(id) = self
            .items
            .iter()
            .find(|v| v.text == text)
            .map(|item| item.id)
        {
            let item = self.remove(id).unwrap();
            self.place(item);
            return Ok(id);
        }
        // Check pinned capacity before evicting anything. A refused insertion
        // must not partially clear an existing session.
        let kept = self.items.partition_point(|v| v.pinned);
        let reserved: usize = self.items[..kept].iter().map(|v| v.text.len()).sum();
        if kept >= MAX_ITEMS || text.len() > MAX_BYTES - reserved {
            return Err("已达容量上限，请先取消部分置顶");
        }
        while self.items.len() >= MAX_ITEMS || self.bytes + text.len() > MAX_BYTES {
            self.bytes -= self.items.pop().unwrap().text.len();
        }
        self.next += 1;
        let preview = text
            .chars()
            .take(110)
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        let count = text.chars().count();
        let id = self.next;
        self.place(Item {
            id,
            text,
            pinned: false,
            preview,
            count,
        });
        Ok(id)
    }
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
    assert_eq!(data.get(id).unwrap().text, "  中文\r\nOne😀 ");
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
