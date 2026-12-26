//! Two CPU buffers. WGC checks out the spare only once its texture is mapped,
//! then fills it without the lock. The writer swaps in the newest complete
//! frame and keeps it for a static desktop. Neither thread queues frames.
use super::*;
#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct Slot {
    pub frame: Vec<u8>,
    pub width: usize,
    pub height: usize,
    pub ready: bool,
    pub error: Option<u8>,
    pub closed: bool,
    pub stamp: i64,
    pub copying: bool,
    pub requested: bool,
}

impl Slot {
    pub fn checkout(&mut self) -> Option<Vec<u8>> {
        if self.closed || self.error.is_some() || self.copying || (self.requested && self.ready) {
            return None;
        }
        self.copying = true;
        self.ready = false;
        Some(std::mem::take(&mut self.frame))
    }

    pub fn publish(
        &mut self,
        bytes: Vec<u8>,
        width: usize,
        height: usize,
        stamp: i64,
        eligible: bool,
    ) {
        debug_assert!(self.copying);
        self.frame = bytes;
        self.copying = false;
        self.ready = eligible && !self.closed && self.error.is_none();
        if self.ready {
            self.width = width;
            self.height = height;
            self.stamp = stamp;
        }
    }
}

pub(super) struct WriterFrame {
    width: usize,
    height: usize,
    length: usize,
    bytes: Vec<u8>,
    stamp: Option<i64>,
    saved: Vec<u8>,
}

impl WriterFrame {
    pub fn new(width: usize, height: usize, length: usize) -> Self {
        Self {
            width,
            height,
            length,
            bytes: Vec::new(),
            stamp: None,
            saved: Vec::new(),
        }
    }

    // A slow copy in WGC must not let a faster producer steal the frame
    // before the waiting writer can take it. Wait for at most this one copy.
    pub fn select(&mut self, slot: &mut Slot, after: i64) -> Result<bool, u8> {
        if let Some(error) = slot.error {
            return Err(error);
        }
        if slot.closed {
            return Err(ERROR_CAPTURE);
        }
        if slot.copying {
            slot.requested = true;
            return Ok(false);
        }
        if slot.ready {
            slot.ready = false;
            slot.requested = false;
            if slot.stamp >= after && self.stamp.is_none_or(|latest| slot.stamp > latest) {
                if slot.width != self.width
                    || slot.height != self.height
                    || slot.frame.len() != self.length
                {
                    return Err(ERROR_CAPTURE);
                }
                std::mem::swap(&mut slot.frame, &mut self.bytes);
                self.stamp = Some(slot.stamp);
            }
        }
        // Static WGC items may be silent until the next change. Reuse only
        // the writer's own pre-pause frame, never a pending pause-time sample.
        Ok(self.stamp.is_some())
    }

    // Save just the pixels under the cursor so repeats of an otherwise static
    // desktop have neither a cursor trail nor a third full-frame allocation.
    pub fn write<T>(&mut self, cursor: Option<(f32, f32)>, send: impl FnOnce(&[u8]) -> T) -> T {
        let Some((cx, cy)) = cursor else {
            return send(&self.bytes);
        };
        let (x0, y0, x1, y1) = highlight_bounds(self.width, self.height, cx, cy);
        if x1 <= x0 || y1 <= y0 {
            return send(&self.bytes);
        }
        let rows = |y| 4 * (y * self.width + x0)..4 * (y * self.width + x1);
        self.saved.clear();
        self.saved.reserve_exact((x1 - x0) * (y1 - y0) * 4);
        for y in y0..y1 {
            self.saved.extend_from_slice(&self.bytes[rows(y)]);
        }
        draw_cursor_highlight(&mut self.bytes, self.width, self.height, cx, cy);
        let result = send(&self.bytes);
        for (y, line) in (y0..y1).zip(self.saved.chunks_exact((x1 - x0) * 4)) {
            self.bytes[rows(y)].copy_from_slice(line);
        }
        result
    }

    #[cfg(test)]
    pub fn capacity(&self) -> usize {
        self.bytes.capacity() + self.saved.capacity()
    }
}

pub(super) fn wait_before(frames_written: u64, fps: u32, now: Duration) -> Result<Duration, u8> {
    // Rawvideo has no per-frame timestamps. Catch up after brief stalls but
    // stop once we're more than two seconds behind active audio time.
    let due = Duration::from_secs_f64(frames_written as f64 / f64::from(fps));
    if now.saturating_sub(due) > Duration::from_secs(2) {
        Err(ERROR_SLOW)
    } else {
        Ok(due.saturating_sub(now).min(Duration::from_millis(10)))
    }
}
