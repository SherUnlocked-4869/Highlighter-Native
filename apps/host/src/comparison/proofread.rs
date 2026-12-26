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

/// The purpose is explicit on the wire. Older or untagged requests cannot
/// fall through to translation when a user only asks for a local draft.
#[derive(Serialize, Deserialize)]
pub enum Submission {
    Translate(Selection),
    Todo(Selection),
}

#[derive(Serialize, Deserialize)]
pub struct Recheck {
    pub revision: u64,
    pub recipient: String,
    pub message: String,
}

frame!(Open, 2 * 1024 * 1024);
frame!(Submission, 256 * 1024);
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
    let expected = selection.items.clone();
    Submission::Todo(selection).send(&mut wire).unwrap();
    let Submission::Todo(mut selection) = Submission::receive(&mut wire.as_slice()).unwrap() else {
        panic!("local review entered the translation route");
    };
    assert!(selection.items == expected);
    assert_eq!(selection.revision, 18);
    wire.clear();
    Submission::Translate(Selection {
        revision: 18,
        items: expected,
    })
    .send(&mut wire)
    .unwrap();
    let Submission::Translate(approved) = Submission::receive(&mut wire.as_slice()).unwrap() else {
        panic!("approved translation entered the local route");
    };
    assert!(approved.items == selection.items);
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
    assert!(Submission::receive(&mut u32::MAX.to_le_bytes().as_slice()).is_err());
    assert!(
        serde_json::from_slice::<Submission>(&serde_json::to_vec(&selection).unwrap()).is_err()
    );
}
