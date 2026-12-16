use super::{HEIGHT, WIDTH};
#[path = "wgc.rs"]
mod wgc;
pub use wgc::{Runtime, Source};
impl Source {
    pub fn open(
        hwnd: windows_sys::Win32::Foundation::HWND,
        monitor: bool,
    ) -> std::io::Result<Self> {
        Self::start(hwnd, monitor, None)
    }
    pub fn read(&mut self, expected: &[u8]) -> std::io::Result<(&[u8], i64)> {
        self.next_checked(|bytes, pitch, out| copy_verified(bytes, pitch, expected, out))
    }
}
fn copy_verified(mapped: &[u8], pitch: usize, expected: &[u8], output: &mut [u8]) -> bool {
    if pitch == 0 || mapped.is_empty() || !mapped.len().is_multiple_of(pitch) {
        return false;
    }
    let height = mapped.len() / pitch;
    let width = expected.len() / height;
    if pitch < width
        || width < WIDTH as usize * 4
        || height < HEIGHT as usize
        || !width.is_multiple_of(4)
        || expected.len() != width * height
        || output.len() != expected.len()
    {
        return false;
    }
    for ((src, pixels), dest) in mapped
        .chunks_exact(pitch)
        .zip(expected.chunks_exact(width))
        .zip(output.chunks_exact_mut(width))
    {
        for ((a, b), out) in src[..width]
            .as_chunks::<4>()
            .0
            .iter()
            .zip(pixels.as_chunks::<4>().0)
            .zip(dest.as_chunks_mut::<4>().0)
        {
            if a[..3] != b[..3] {
                return false;
            }
            out[..3].copy_from_slice(&a[..3]);
            out[3] = 255;
        }
    }
    true
}

#[test]
fn full_screen_rejects_even_one_foreign_corner_pixel() {
    let pitch = 1440 * 4 + 64;
    let mut gpu = vec![0; pitch * 2560];
    let expected = vec![0; 1440 * 2560 * 4];
    let mut out = expected.clone();
    assert!(copy_verified(&gpu, pitch, &expected, &mut out));
    gpu[pitch * 2559 + 1439 * 4 + 2] = 1;
    assert!(!copy_verified(&gpu, pitch, &expected, &mut out));
    assert!(!copy_verified(&gpu, 0, &expected, &mut out));
    assert!(!copy_verified(&gpu, pitch, &expected, &mut out[4..]));
}
#[test]
fn reject_foreign_pixels_and_strip_padding() {
    let pitch = WIDTH as usize * 4 + 12;
    let mut gpu = vec![0; pitch * HEIGHT as usize];
    let expected = vec![0; (WIDTH * HEIGHT * 4) as usize];
    let mut out = expected.clone();
    gpu[pitch - 1] = 31;
    gpu[3] = 19;
    assert!(copy_verified(&gpu, pitch, &expected, &mut out));
    assert!(out.as_chunks::<4>().0.iter().all(|p| *p == [0, 0, 0, 255]));
    gpu[pitch + 1] = 1;
    assert!(!copy_verified(&gpu, pitch, &expected, &mut out));
    assert!(!copy_verified(&gpu[..32], pitch, &expected, &mut out));
}
