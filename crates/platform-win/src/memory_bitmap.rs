//! Own a private memory DC and its selected bitmap. The caller retains
//! ownership of the reference DC and all temporarily selected pens/fonts.
use std::ptr::null_mut;
use windows_sys::Win32::Graphics::Gdi::*;

pub struct MemoryBitmap(Selection<WinGdi>);

impl MemoryBitmap {
    /// Allocate a bitmap matching the reference DC's pixel format.
    ///
    /// # Safety
    /// The reference DC must be valid for this call on the current thread.
    pub unsafe fn compatible(reference: HDC, width: i32, height: i32) -> Option<Self> {
        if reference.is_null() || width <= 0 || height <= 0 {
            return None;
        }
        let dc = unsafe { CreateCompatibleDC(reference) };
        Selection::new(WinGdi, dc, || unsafe {
            CreateCompatibleBitmap(reference, width, height)
        })
        .map(Self)
    }

    /// Create a top-down 32-bit DIB. The returned pointer is borrowed from
    /// the owner. It is valid for width * height pixels until the owner drops.
    ///
    /// # Safety
    /// Pass a live reference DC or null to use the memory DC. Keep direct
    /// pixel access exclusive and flush pending GDI operations before access.
    pub unsafe fn dib32(reference: HDC, width: i32, height: i32) -> Option<(Self, *mut u32)> {
        if width <= 0 || height <= 0 || width.checked_mul(height).is_none() {
            return None;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = null_mut();
        let dc = unsafe { CreateCompatibleDC(reference) };
        let source = if reference.is_null() { dc } else { reference };
        let selected = Selection::new(WinGdi, dc, || unsafe {
            CreateDIBSection(source, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0)
        })?;
        if bits.is_null() {
            return None;
        }
        Some((Self(selected), bits.cast()))
    }

    /// Borrow the DC. Leave the owned bitmap selected and restore any
    /// temporary objects before the bitmap owner is dropped.
    pub fn dc(&self) -> HDC {
        self.0.dc
    }
}

// Keep the handle transitions testable with no window or display.
trait Gdi {
    fn select(&self, dc: HDC, object: HGDIOBJ) -> HGDIOBJ;
    fn delete_bitmap(&self, bitmap: HBITMAP);
    fn delete_dc(&self, dc: HDC);
}

struct WinGdi;
impl Gdi for WinGdi {
    fn select(&self, dc: HDC, object: HGDIOBJ) -> HGDIOBJ {
        unsafe { SelectObject(dc, object) }
    }
    fn delete_bitmap(&self, bitmap: HBITMAP) {
        unsafe {
            DeleteObject(bitmap);
        }
    }
    fn delete_dc(&self, dc: HDC) {
        unsafe {
            DeleteDC(dc);
        }
    }
}

struct Selection<G: Gdi> {
    gdi: G,
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
}

impl<G: Gdi> Selection<G> {
    fn new(gdi: G, dc: HDC, create: impl FnOnce() -> HBITMAP) -> Option<Self> {
        if dc.is_null() {
            return None;
        }
        let mut owner = Self {
            gdi,
            dc,
            bitmap: null_mut(),
            previous: null_mut(),
        };
        owner.bitmap = create();
        if owner.bitmap.is_null() {
            return None;
        }
        let old = owner.gdi.select(dc, owner.bitmap);
        if old.is_null() || old as isize == -1 {
            return None;
        }
        owner.previous = old;
        Some(owner)
    }
}

impl<G: Gdi> Drop for Selection<G> {
    fn drop(&mut self) {
        if !self.previous.is_null() {
            self.gdi.select(self.dc, self.previous);
        }
        if !self.bitmap.is_null() {
            self.gdi.delete_bitmap(self.bitmap);
        }
        self.gdi.delete_dc(self.dc);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, ptr::without_provenance_mut};

    #[derive(Default)]
    struct Fake {
        log: RefCell<Vec<&'static str>>,
        fail: bool,
    }
    impl Gdi for &Fake {
        fn select(&self, dc: HDC, object: HGDIOBJ) -> HGDIOBJ {
            assert_eq!(dc, without_provenance_mut(1));
            match object as usize {
                2 => self.log.borrow_mut().push("select"),
                3 => self.log.borrow_mut().push("restore"),
                _ => panic!("unexpected selection"),
            }
            if self.fail {
                null_mut()
            } else {
                without_provenance_mut(3)
            }
        }
        fn delete_bitmap(&self, bitmap: HBITMAP) {
            assert_eq!(bitmap, without_provenance_mut(2));
            self.log.borrow_mut().push("bitmap");
        }
        fn delete_dc(&self, dc: HDC) {
            assert_eq!(dc, without_provenance_mut(1));
            self.log.borrow_mut().push("dc");
        }
    }

    #[test]
    fn partial_construction_releases_only_owned_handles() {
        let mut api = Fake::default();
        assert!(Selection::new(&api, null_mut(), || panic!("no dc")).is_none());
        assert!(api.log.take().is_empty());
        assert!(Selection::new(&api, without_provenance_mut(1), null_mut).is_none());
        assert_eq!(api.log.take(), ["dc"]);
        api.fail = true;
        assert!(
            Selection::new(&api, without_provenance_mut(1), || without_provenance_mut(
                2
            ))
            .is_none()
        );
        assert_eq!(api.log.take(), ["select", "bitmap", "dc"]);
    }

    #[test]
    fn early_return_and_repeated_drops_restore_before_delete() {
        fn draw(api: &Fake, complete: bool) -> Option<()> {
            let _owner =
                Selection::new(api, without_provenance_mut(1), || without_provenance_mut(2))?;
            complete.then_some(())
        }
        let api = Fake::default();
        for i in 0..128 {
            assert_eq!(draw(&api, i % 2 == 0).is_some(), i % 2 == 0);
            assert_eq!(api.log.take(), ["select", "restore", "bitmap", "dc"]);
        }
    }
}
