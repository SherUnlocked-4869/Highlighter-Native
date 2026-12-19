//! The packaging script passes one stamp to both crates. Only this restricted
//! ASCII representation may enter a PE resource or a diagnostics bundle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BuildId<'a> {
    pub number: &'a str,
    pub revision: u16,
    pub commit: &'a str,
    pub state: &'a str,
}

pub const UNKNOWN: &str = "unknown";

impl<'a> BuildId<'a> {
    pub fn parse(version: &str, stamp: &'a str) -> Option<Self> {
        let mut fields = stamp.split('|');
        if fields.next()? != version {
            return None;
        }
        let (number, commit, state) = (fields.next()?, fields.next()?, fields.next()?);
        if fields.next().is_some()
            || number.len() != 19
            || !number.bytes().enumerate().all(|(i, c)| match i {
                8 | 13 => c == b'.',
                _ => c.is_ascii_digit(),
            })
            || !matches!(state, "clean" | "dirty" | UNKNOWN)
            || !(commit == UNKNOWN && state == UNKNOWN
                || (7..=12).contains(&commit.len())
                    && commit
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
        {
            return None;
        }
        let revision = number[14..].parse::<u16>().ok()?;
        if revision == 0 || &number[9..11] > "23" || &number[11..13] > "59" {
            return None;
        }
        Some(Self {
            number,
            revision,
            commit,
            state,
        })
    }
}

pub fn current() -> BuildId<'static> {
    option_env!("HL_NATIVE_BUILD")
        .and_then(|stamp| BuildId::parse(env!("CARGO_PKG_VERSION"), stamp))
        .unwrap_or(BuildId {
            number: UNKNOWN,
            revision: 0,
            commit: UNKNOWN,
            state: UNKNOWN,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_build_uses_only_the_compile_time_receipt() {
        let id = current();
        if let Some(stamp) = option_env!("HL_NATIVE_BUILD") {
            assert_eq!(
                format!(
                    "{}|{}|{}|{}",
                    env!("CARGO_PKG_VERSION"),
                    id.number,
                    id.commit,
                    id.state
                ),
                stamp
            );
            assert_eq!(id.number[14..].parse::<u16>(), Ok(id.revision));
        } else {
            assert_eq!(
                (id.number, id.revision, id.commit, id.state),
                (UNKNOWN, 0, UNKNOWN, UNKNOWN)
            );
        }
    }

    #[test]
    fn same_minute_rebuild_has_a_distinct_revision_and_may_lack_git() {
        let parse = |stamp| BuildId::parse("0.9.3", stamp).unwrap();
        let first = parse("0.9.3|20261219.1800.00001|330b67a|clean");
        let second = parse("0.9.3|20261219.1800.00002|330b67a|dirty");
        assert_ne!(first.number, second.number);
        assert_eq!((first.revision, second.revision), (1, 2));
        assert_eq!(
            parse("0.9.3|20261219.1800.65535|unknown|unknown").revision,
            u16::MAX
        );
    }

    #[test]
    fn reject_version_drift_non_numeric_revisions_and_free_form_fields() {
        for bad in [
            "0.9.4|20261219.1800.00001|330b67a|clean",
            "0.9.3|20261219.1800.00000|330b67a|dirty",
            "0.9.3|20261219.1800.65536|330b67a|clean",
            "0.9.3|20261219.2400.00001|unknown|unknown",
            "0.9.3|20261219.1800.00001|unknown|clean",
            "0.9.3|20261219.1800.00001|account|clean",
            "0.9.3|20261219.1800.00001|330b67a|clean|extra",
            "0.9.3|20261219.1800.00001|330b67a|untrusted",
        ] {
            assert!(BuildId::parse("0.9.3", bad).is_none());
        }
    }
}
