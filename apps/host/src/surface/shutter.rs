use std::ffi::c_void;

// Highlighter's original locally synthesized sound. SND_ASYNC requires
// the wave buffer to remain valid after PlaySoundW returns.
static SHUTTER: &[u8] = include_bytes!("../../assets/shutter.wav");
const SND_ASYNC: u32 = 1;
const SND_NODEFAULT: u32 = 2;
const SND_MEMORY: u32 = 4;
const SND_NOSTOP: u32 = 16;

#[link(name = "winmm")]
unsafe extern "system" {
    fn PlaySoundW(sound: *const u16, module: *mut c_void, flags: u32) -> i32;
}

pub(super) fn play() {
    if crate::settings::enabled(crate::settings::SHUTTER) {
        unsafe {
            PlaySoundW(
                SHUTTER.as_ptr().cast(),
                std::ptr::null_mut(),
                SND_ASYNC | SND_NODEFAULT | SND_MEMORY | SND_NOSTOP,
            );
        }
    }
}
