use platform_win::probe;
use std::{
    process::Command,
    ptr::null_mut,
    thread::sleep,
    time::{Duration, Instant},
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

#[test]
fn lifecycle() {
    let launch = || {
        Command::new(env!("CARGO_BIN_EXE_highlighter-host"))
            .arg("--lifecycle")
            .spawn()
            .unwrap()
    };
    for conflict in [false, true] {
        let reserved = conflict
            && unsafe {
                RegisterHotKey(null_mut(), 55, MOD_CONTROL | MOD_SHIFT, VK_F11.into()) != 0
            };
        let mut child = Command::new(env!("CARGO_BIN_EXE_highlighter-host"))
            .arg("--lifecycle")
            .args(conflict.then_some("--test-hotkey"))
            .spawn()
            .unwrap();
        let start = Instant::now();
        let response = loop {
            if let Some(status) = probe(child.id(), false) {
                break status;
            }
            if start.elapsed() > Duration::from_secs(5) {
                let _ = child.kill();
                panic!("timeout")
            }
            sleep(Duration::from_millis(5))
        };
        let duplicates: Vec<_> = (0..4).map(|_| launch()).collect();
        for mut other in duplicates {
            assert!(other.wait().unwrap().success());
        }
        assert_eq!(probe(child.id(), false), Some(response));
        assert!(probe(child.id(), true).is_some());
        assert!(child.wait().unwrap().success());
        if reserved {
            unsafe {
                UnregisterHotKey(null_mut(), 55);
            }
        }
        assert_eq!(response, if conflict { 3 } else { 1 });
        assert!(probe(child.id(), false).is_none());
    }
}
