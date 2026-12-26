//! Private, one-session text-only exchange. The child may return corrected
//! passages but never a provider, a path, geometry or a model instruction.
use super::*;

pub const MAX_ITEMS: usize = 500;
pub const MAX_UNITS: usize = 32_768;
pub const MAX_CORRECTIONS: usize = 3 * MAX_UNITS;

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Passage {
    pub id: usize,
    pub text: String,
}

#[derive(Serialize, Deserialize)]
pub struct Open {
    pub owner: usize,
    pub revision: u64,
    pub recipient: String,
    pub items: Vec<Passage>,
    /// Existing corrections are a local starting point, never consent to
    /// send anything to a newly chosen destination.
    pub corrections: Vec<Passage>,
    pub reselecting: bool,
    pub omitted: usize,
}

#[derive(Serialize, Deserialize)]
pub struct Selection {
    pub revision: u64,
    pub items: Vec<Passage>,
}

#[derive(Serialize, Deserialize)]
pub struct Recheck {
    pub revision: u64,
    pub recipient: String,
    pub message: String,
}

frame!(Open, 2 * 1024 * 1024);
frame!(Selection, 256 * 1024);
frame!(Recheck, 32 * 1024);

impl Selection {
    pub fn valid(&self) -> bool {
        let mut ids = std::collections::HashSet::new();
        !self.items.is_empty()
            && self.items.len() <= MAX_ITEMS
            && self.items.iter().all(|item| {
                ids.insert(item.id) && !item.text.trim().is_empty() && !item.text.contains('\0')
            })
            && self
                .items
                .iter()
                .map(|p| p.text.encode_utf16().count())
                .sum::<usize>()
                <= MAX_UNITS
    }
}

#[test]
fn only_explicit_bounded_nonempty_passages_cross_the_selection_pipe() {
    let mut selection = Selection {
        revision: 18,
        items: vec![],
    };
    assert!(!selection.valid());
    selection.items.push(Passage {
        id: 7,
        text: "校对后\n第 2 行".into(),
    });
    assert!(selection.valid());
    let mut wire = Vec::new();
    selection.send(&mut wire).unwrap();
    let parsed = Selection::receive(&mut wire.as_slice()).unwrap();
    assert!(parsed.items == selection.items);
    assert_eq!(parsed.revision, 18);
    selection.items.push(selection.items[0].clone());
    assert!(!selection.valid());
    selection.items.pop();
    for text in [
        "\t\n".to_owned(),
        "a\0b".to_owned(),
        "🟨".repeat(MAX_UNITS / 2 + 1),
    ] {
        selection.items[0].text = text;
        assert!(!selection.valid());
    }
    assert!(Selection::receive(&mut u32::MAX.to_le_bytes().as_slice()).is_err());
}
