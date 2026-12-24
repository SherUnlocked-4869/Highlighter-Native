//! History and the first local OCR pass can overlap. Hand out two read-only
//! views only when both consumers would render the same newly flattened pin.
//! No window state retains a reference after dispatch.
use super::*;
use std::sync::Arc;

struct Frozen(Snapshot);

// SAFETY: only archive() creates a Frozen, consuming the sole detached DIB
// after Snapshot::finished has flushed GDI and destroyed its memory DC.
// No method exposes a bitmap handle, mutable bytes, or a Snapshot to callers.
// Workers can only borrow immutable slices for the lifetime of their Arc.
// The last owner deletes the bitmap, as in the exclusive Send path.
unsafe impl Sync for Frozen {}

enum Backing {
    One(Snapshot),
    Both(Arc<Frozen>),
}

pub(super) struct Input(Backing);

impl From<Snapshot> for Input {
    fn from(value: Snapshot) -> Self {
        Self(Backing::One(value))
    }
}

impl Input {
    fn snapshot(&self) -> &Snapshot {
        match &self.0 {
            Backing::One(image) => image,
            Backing::Both(image) => &image.0,
        }
    }

    pub(super) fn frame(&self) -> (u32, u32, &[u8]) {
        self.snapshot().frame()
    }

    pub(super) fn alpha(&self) -> bool {
        self.snapshot().alpha
    }
}

// This ticket never leaves the window thread. Updating the visible pin can
// synchronously dispatch other messages before OCR is allowed to start.
pub(super) struct Initial {
    pin: u64,
    bitmap: HBITMAP,
    crop: Area,
    input: Input,
}

fn plain(c: &Canvas) -> bool {
    c.pinned
        && c.pass.interactive()
        && c.editing
        && !c.premultiplied
        && !c.editor.skip_history
        && c.editor.pin.id != 0
        && c.editor.pin.long.is_none()
        && !c.editor.pin.batch_hidden
        && c.selection.x == 0
        && c.selection.y == 0
        && c.editor.flat_pin()
}

impl Initial {
    pub(super) fn resolve(self, c: &Canvas) -> Option<Input> {
        // Never apply an automatic post-OCR action to a replacement or edit.
        (self.pin == c.editor.pin.id
            && self.bitmap == c.bmp
            && self.crop == c.selection
            && plain(c))
        .then_some(self.input)
    }
}

pub(super) fn archive(
    c: &Canvas,
    action: Action,
    source: gallery::Source,
    revision: bool,
) -> Option<(Input, Option<Initial>)> {
    let image = Snapshot::finished(c)?;
    if action != Action::Ocr
        || source != gallery::Source::Region
        || revision
        || image.alpha
        || !plain(c)
    {
        return Some((image.into(), None));
    }
    // For a plain pin, Finished and Render are the same bottom-up BGRX:
    // neither stamps a pointer, applies a style nor unpremultiplies pixels.
    let both = Arc::new(Frozen(image));
    let initial = Initial {
        pin: c.editor.pin.id,
        bitmap: c.bmp,
        crop: c.selection,
        input: Input(Backing::Both(both.clone())),
    };
    Some((Input(Backing::Both(both)), Some(initial)))
}

#[cfg(test)]
mod tests;
