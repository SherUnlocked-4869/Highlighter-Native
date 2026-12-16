//! Bounded synthetic fixtures. All paths are inert strings; no files are opened.
use super::*;

pub const TEXT: u32 = 13;
pub const DIB: u32 = 8;
pub const FILES: u32 = 15;
pub const FORMATS: [u32; 3] = [TEXT, DIB, FILES];

pub struct Packet {
    pub format: u32,
    pub bytes: Vec<u8>,
}
fn utf16(s: &str) -> Vec<u8> {
    wide(s).into_iter().flat_map(u16::to_le_bytes).collect()
}

impl Packet {
    pub fn text(s: &str) -> Self {
        Self {
            format: TEXT,
            bytes: utf16(s),
        }
    }
    pub fn sample(format: u32, index: usize) -> Self {
        let bytes = match format {
            TEXT => utf16(&format!("中文😀e\u{301} / {index}")),
            DIB => {
                // 2x2 bottom-up, 32 bits per pixel, BI_RGB, DWORD-aligned rows.
                let mut bytes = vec![0; 40];
                bytes[0..4].copy_from_slice(&40u32.to_le_bytes());
                bytes[4..8].copy_from_slice(&2i32.to_le_bytes());
                bytes[8..12].copy_from_slice(&2i32.to_le_bytes());
                bytes[12..14].copy_from_slice(&1u16.to_le_bytes());
                bytes[14..16].copy_from_slice(&32u16.to_le_bytes());
                bytes[20..24].copy_from_slice(&16u32.to_le_bytes());
                bytes.extend_from_slice(&[
                    0,
                    0,
                    255,
                    0,
                    0,
                    255,
                    0,
                    0,
                    255,
                    0,
                    0,
                    0,
                    index as u8,
                    128,
                    64,
                    0,
                ]);
                bytes
            }
            FILES => {
                // DROPFILES with fWide = TRUE and a double-NUL terminated list.
                let mut bytes = vec![0; 20];
                bytes[0..4].copy_from_slice(&20u32.to_le_bytes());
                bytes[16..20].copy_from_slice(&1u32.to_le_bytes());
                bytes.extend(utf16(&format!(r"X:\Synthetic\测试 {index}.txt")));
                bytes.extend(utf16(r"X:\Synthetic\第二张😀.png"));
                bytes.extend([0, 0]);
                bytes
            }
            _ => unreachable!(),
        };
        Self { format, bytes }
    }
    pub fn allocate(&self) -> io::Result<Block> {
        unsafe {
            let h = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, self.bytes.len());
            if h.is_null() {
                return Err(failure("allocate"));
            }
            let block = Block(h);
            let dest = GlobalLock(h);
            if dest.is_null() {
                return Err(failure("lock"));
            }
            std::ptr::copy_nonoverlapping(self.bytes.as_ptr(), dest.cast(), self.bytes.len());
            GlobalUnlock(h);
            Ok(block)
        }
    }
    // Only compare the expected number of bytes. GlobalAlloc may round allocations up.
    pub fn matches(&self, h: HGLOBAL) -> bool {
        unsafe {
            if h.is_null() || GlobalSize(h) < self.bytes.len() {
                return false;
            }
            let data = GlobalLock(h);
            if data.is_null() {
                return false;
            }
            let same =
                std::slice::from_raw_parts(data.cast::<u8>(), self.bytes.len()) == self.bytes;
            GlobalUnlock(h);
            same
        }
    }
}

pub struct Block(pub HGLOBAL);
impl Drop for Block {
    fn drop(&mut self) {
        unsafe {
            GlobalFree(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Graphics::Gdi::*;
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn DragQueryFileW(drop: HGLOBAL, index: u32, file: *mut u16, len: u32) -> u32;
    }
    #[test]
    fn native_file_list_recovers_both_paths() {
        let h = Packet::sample(FILES, 7).allocate().unwrap();
        unsafe {
            assert_eq!(DragQueryFileW(h.0, u32::MAX, null_mut(), 0), 2);
            for (i, s) in [r"X:\Synthetic\测试 7.txt", r"X:\Synthetic\第二张😀.png"]
                .iter()
                .enumerate()
            {
                let mut buf = [0u16; 128];
                let len = DragQueryFileW(h.0, i as u32, buf.as_mut_ptr(), 128);
                assert_eq!(String::from_utf16(&buf[..len as usize]).unwrap(), *s);
            }
        }
    }
    #[test]
    fn native_dib_renders_both_rows() {
        let p = Packet::sample(DIB, 7);
        let mut info = BITMAPINFO::default();
        unsafe {
            std::ptr::copy_nonoverlapping(
                p.bytes.as_ptr(),
                (&mut info.bmiHeader as *mut BITMAPINFOHEADER).cast(),
                40,
            );
            let dc = CreateCompatibleDC(null_mut());
            let bmp = CreateBitmap(2, 2, 1, 32, null());
            let old = SelectObject(dc, bmp);
            let lines = SetDIBitsToDevice(
                dc,
                0,
                0,
                2,
                2,
                0,
                0,
                0,
                2,
                p.bytes[40..].as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
            );
            let colors = [
                GetPixel(dc, 0, 0),
                GetPixel(dc, 1, 0),
                GetPixel(dc, 0, 1),
                GetPixel(dc, 1, 1),
            ];
            SelectObject(dc, old);
            DeleteObject(bmp);
            DeleteDC(dc);
            assert_eq!(lines, 2);
            assert_eq!(colors, [0xff0000, 0x078040, 0x0000ff, 0x00ff00]);
        }
    }
}
