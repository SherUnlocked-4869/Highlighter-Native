//! Necessary conditions for the exact substring search. Collisions and
//! saturated masks may cost a read, but can never confirm a match.
use super::*;

const WORDS: usize = 4;
pub(super) type Pairs = [u64; WORDS];
pub(super) const PAIR_BYTES: usize = std::mem::size_of::<Pairs>();

#[derive(Default)]
pub(in crate::clipboard) struct SearchMask {
    pub(super) letters: u128,
    pub(super) pairs: Pairs,
}

impl SearchMask {
    pub(in crate::clipboard) fn query(text: &str) -> Self {
        let mut mask = Self::default();
        mask.include(text);
        mask
    }

    pub(super) fn of(content: &Content) -> Self {
        match content {
            Content::Text(text) => Self::query(text),
            Content::Files(paths) => {
                let mut mask = Self::default();
                for path in paths {
                    // The exact matcher never spans two entries in a file list.
                    mask.include(path);
                }
                mask
            }
            _ => Self {
                letters: u128::MAX,
                pairs: [u64::MAX; WORDS],
            },
        }
    }

    fn include(&mut self, text: &str) {
        let mut previous = None;
        for c in text.chars().flat_map(char::to_lowercase) {
            // Contextual lowercasing in str::to_lowercase can emit either
            // sigma. Fold both here, including inside pairs. Keep expansions
            // such as capital dotted I in order, including the combining dot.
            let c = if c == 'ς' { 'σ' } else { c } as u32;
            self.letters |= 1u128 << (c.wrapping_mul(0x9e37_79b9) >> 25);
            if let Some(last) = previous {
                let pair: u64 = (last << 21) | u64::from(c);
                let bit = (pair.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 54) as usize;
                self.pairs[(bit >> 6) % WORDS] |= 1 << (bit & 63);
            }
            previous = Some(u64::from(c));
            if self.letters == u128::MAX && self.pairs == [u64::MAX; WORDS] {
                break;
            }
        }
    }

    pub(super) fn possible(&self, letters: Option<&u128>, pairs: Option<&Pairs>) -> bool {
        letters.is_none_or(|bits| self.letters & *bits == self.letters)
            && pairs.is_none_or(|bits| {
                self.pairs
                    .iter()
                    .zip(bits)
                    .all(|(&needle, &row)| needle & row == needle)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_unicode_substring_including_context_and_expansions_survives() {
        for original in [
            "A.B\tC\r\n 下\u{301}一行",
            "ΟΣ ΟΣΑ Σς οσ ςΣ",
            "İΩİßẞIıi\u{307}Σ",
            "💡👩🏽‍💻🎨🇨🇳",
            "ＸＹＺ ＡＢＣ Ｉ",
            "Z:\\目录\\Σ\tİ.png",
        ] {
            let mask = SearchMask::query(original);
            let text = original.to_lowercase();
            for (start, _) in text.char_indices() {
                for (last, c) in text[start..].char_indices() {
                    let query = &text[start..start + last + c.len_utf8()];
                    let search = SearchMask::query(query);
                    assert!(
                        search.possible(Some(&mask.letters), Some(&mask.pairs)),
                        "{query:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn missing_single_saturated_and_distributed_pairs_require_exact_checks() {
        let needle = SearchMask::query("稀有目标");
        let row = SearchMask::query("标有目稀");
        assert!(needle.possible(None, None));
        assert!(needle.possible(Some(&row.letters), None));
        assert!(!needle.possible(Some(&row.letters), Some(&row.pairs)));
        assert!(needle.possible(Some(&u128::MAX), Some(&[u64::MAX; WORDS])));
        assert!(SearchMask::query("稀").possible(Some(&row.letters), Some(&Pairs::default())));
        let split = SearchMask::query("稀有/有目/目标");
        assert!(needle.possible(Some(&split.letters), Some(&split.pairs)));
        let paths = SearchMask::of(&Content::Files(vec!["稀有".into(), "目标".into()]));
        assert!(!needle.possible(Some(&paths.letters), Some(&paths.pairs)));
    }
}
