//! Compute the complete set of evictions before releasing any row.
use super::*;

impl History {
    pub(super) fn make_room(&mut self, incoming: &Item, kept: impl Fn(&Item) -> bool) -> bool {
        let image = incoming.thumbnail.is_some();
        let limit = if image { MAX_PIXELS } else { MAX_BYTES };
        let total_limit = self.storage.payload_mib << 20;
        let pins = self.items.partition_point(|item| item.pinned);
        let max_items = MAX_INDEX
            .saturating_sub(self.isolated.len())
            .min(self.limits.ordinary + pins);
        if incoming.cost > limit || incoming.cost > total_limit || max_items == 0 {
            return false;
        }

        let resident: usize = self
            .items
            .iter()
            .filter(|item| item.thumbnail.is_some() == image && item.resident())
            .map(|item| item.cost)
            .sum();
        let mut ram = resident.saturating_sub(limit - incoming.cost);
        let mut bytes = self
            .payload_bytes()
            .saturating_sub(total_limit - incoming.cost);
        let mut count = (self.items.len() + 1).saturating_sub(max_items);
        if ram == 0 && bytes == 0 && count == 0 {
            return true;
        }

        // Satisfy the type-specific RAM budget first. A pending write is
        // resident but must never be discarded merely to free transient RAM.
        let mut remove = vec![false; self.items.len()];
        for (index, item) in self.items.iter().enumerate().rev() {
            if ram == 0 {
                break;
            }
            if item.thumbnail.is_some() != image
                || kept(item)
                || matches!(item.content, Content::Saved(_) | Content::Archived(_))
            {
                continue;
            }
            remove[index] = true;
            ram = ram.saturating_sub(item.cost);
            bytes = bytes.saturating_sub(item.cost);
            count = count.saturating_sub(1);
        }
        if ram != 0 {
            return false;
        }

        // For the shared payload and row budgets, use the oldest remaining
        // eligible items regardless of kind or whether they are archived.
        for (index, item) in self.items.iter().enumerate().rev() {
            if bytes == 0 && count == 0 {
                break;
            }
            if remove[index] || kept(item) {
                continue;
            }
            remove[index] = true;
            bytes = bytes.saturating_sub(item.cost);
            count = count.saturating_sub(1);
        }
        if bytes != 0 || count != 0 {
            return false;
        }
        let mut remove = remove.into_iter();
        self.items.retain_mut(|item| {
            if !remove.next().unwrap() {
                return true;
            }
            item.retire(&mut self.bytes, &mut self.pixels, &mut self.retired);
            false
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full(n: usize, short: usize) -> History {
        let mut h = History::default();
        h.limits.ordinary = n;
        let base = (MAX_BYTES - 8 * short) / (n - short);
        let mut left = MAX_BYTES;
        for i in 0..n {
            let size = if i < short {
                8
            } else if i == n - 1 {
                left
            } else {
                base
            };
            let mut item =
                Item::new(Content::Text(format!("{i:08}{}", "x".repeat(size - 8)))).unwrap();
            left -= size;
            h.next += 1;
            item.id = h.next;
            h.place(item);
        }
        assert_eq!(h.bytes, MAX_BYTES);
        assert_eq!(h.len(), n);
        h
    }

    #[test]
    fn thousands_of_evictions_preserve_pins_selection_order_and_exact_bytes() {
        let mut h = full(5000, 4960);
        h.pin(1);
        let incoming = Item::new(Content::Text("文".repeat(32768))).unwrap();
        let new = h.insert_preserving(incoming, Some(2)).unwrap();
        let ids: Vec<_> = h.items.iter().map(|item| item.id).collect();
        let expected: Vec<_> = [1, new]
            .into_iter()
            .chain((4964..=5000).rev())
            .chain([2])
            .collect();
        assert_eq!(ids, expected);
        assert_eq!(h.bytes, h.items.iter().map(|i| i.cost).sum::<usize>());
        assert!(h.bytes <= MAX_BYTES);
    }

    #[test]
    fn type_budget_goes_first_and_global_budget_can_refuse_the_whole_plan() {
        let mut h = full(64, 0);
        h.limits.ordinary = 65;
        let bitmap = Bitmap::from_session_pixels(1, 1, vec![1, 2, 3, 4]).unwrap();
        let image = h
            .insert(Item::new(Content::Image(bitmap)).unwrap())
            .unwrap();
        h.items.rotate_left(1); // image is the oldest unpinned row
        h.add("new".into()).unwrap();
        assert!(h.get(image).is_some() && h.get(1).is_none());
        assert_eq!(h.pixels, 4);
        h.storage.payload_mib = 1;
        h.limits.ordinary = 63;
        let before = (
            h.next,
            h.bytes,
            h.pixels,
            h.items.iter().map(|i| i.id).collect::<Vec<_>>(),
        );
        // One eligible row can cover RAM but not the reduced row budget.
        let text = Item::new(Content::Text("y".repeat(16_384))).unwrap();
        assert!(h.store(text, |i| i.id != 2, "full", None).is_err());
        assert_eq!(
            before,
            (
                h.next,
                h.bytes,
                h.pixels,
                h.items.iter().map(|i| i.id).collect::<Vec<_>>()
            )
        );
    }

    #[test]
    #[ignore = "Release timings for synthetic in-memory history"]
    fn repeated_in_memory_eviction_costs() {
        for n in [500usize, 5000] {
            for short in [0, n - 40] {
                for sample in 0..10 {
                    let mut h = full(n, short);
                    let first = h.items[0].id;
                    let incoming = Item::new(Content::Text("文".repeat(32768))).unwrap();
                    let start = std::time::Instant::now();
                    let added = h.insert_preserving(incoming, Some(first)).unwrap();
                    let ms = start.elapsed().as_secs_f64() * 1e3;
                    println!(
                        "CLIP n={n} short={short} sample={sample} removed={} ms={ms:.4}",
                        n + 1 - h.len()
                    );
                    assert!(
                        h.bytes <= MAX_BYTES && h.get(first).is_some() && h.get(added).is_some()
                    );
                }
            }
        }
    }
}
