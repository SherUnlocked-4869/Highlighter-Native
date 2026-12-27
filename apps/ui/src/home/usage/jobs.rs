//! The usage page owns one file operation at a time. A reply must belong
//! to the current store and must not unlock a newer operation.
use super::husage::{PriceVersion, Store, StoreError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Operation {
    Prices,
}

#[derive(Default)]
pub(super) struct Jobs {
    generation: u64,
    active: Option<Operation>,
}

impl Jobs {
    pub fn active(&self) -> Option<Operation> {
        self.active
    }

    pub fn busy(&self) -> bool {
        self.active.is_some()
    }

    pub fn begin(&mut self, action: Operation) -> Option<u64> {
        if self.busy() {
            return None;
        }
        self.generation = self.generation.wrapping_add(1);
        self.active = Some(action);
        Some(self.generation)
    }

    pub fn invalidate(&mut self) {
        self.active = None;
    }

    pub fn finish(&mut self, ticket: u64) -> bool {
        self.generation == ticket && self.active.take().is_some()
    }
}

pub(super) fn write_prices(
    store: &Store,
    expected: &[PriceVersion],
    next: Vec<PriceVersion>,
) -> Result<Vec<PriceVersion>, StoreError> {
    store.update(|data| {
        if data.prices != expected {
            return Err(StoreError::Changed);
        }
        data.prices.clone_from(&next);
        Ok(next)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_completion_never_cancels_the_current_job() {
        let mut jobs = Jobs::default();
        let old = jobs.begin(Operation::Prices).unwrap();
        assert!(jobs.begin(Operation::Prices).is_none());
        jobs.invalidate();
        let current = jobs.begin(Operation::Prices).unwrap();
        assert!(!jobs.finish(old));
        assert!(jobs.busy());
        assert!(jobs.finish(current));
        assert!(!jobs.finish(current));
    }

    #[test]
    fn stale_price_edits_cannot_replace_another_save() {
        let store = Store::at(
            std::env::temp_dir().join(format!(
                "usage-price-job-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            )),
        );
        let price = PriceVersion {
            model: "demo".into(),
            input: 2.,
            ..Default::default()
        };
        let saved = write_prices(&store, &[], vec![price]).unwrap();
        assert_eq!(
            write_prices(&store, &[], Vec::new()),
            Err(StoreError::Changed)
        );
        assert_eq!(store.load().unwrap().prices, saved);
        write_prices(&store, &saved, Vec::new()).unwrap();
        assert!(store.load().unwrap().prices.is_empty());
        std::fs::remove_dir_all(store.dir()).unwrap();
    }
}
