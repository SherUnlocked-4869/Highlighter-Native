//! Hardware-only fault injection. Keep failures out of the completed-run audit.
use super::{BufReader, File, Guard, Path, Write, fs, io, parse_slots, read_video, timing};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
};

struct Scratch(std::path::PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        for name in ["frames.csv", "result.txt", "capture.webm"] {
            let _ = fs::remove_file(self.0.join(name));
        }
        let _ = fs::remove_dir(&self.0);
    }
}

#[test]
#[ignore = "Requires a secondary display, real WGC and FFmpeg"]
fn close_chart_flushes_prefix() -> io::Result<()> {
    platform_win::initialize().map_err(io::Error::other)?;
    platform_win::secondary().ok_or(io::Error::other("secondary required"))?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap();
    let dir = root.join(format!(".tmp-motion-close-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let scratch = Scratch(dir.clone());
    let report = dir.join("result.txt");
    let mut log = File::create_new(&report)?;
    let fps = 60;
    let mut closed_at = None;
    let result = crate::run(&dir, &mut log, fps, 10, false, false, |id, hwnd| {
        if id >= 2 * fps && closed_at.is_none() {
            let mut owner = 0;
            unsafe {
                if GetWindowThreadProcessId(hwnd, &mut owner) == 0 || owner != std::process::id() {
                    return Err(io::Error::other("refusing to close foreign window"));
                }
                if PostMessageW(hwnd, WM_CLOSE, 0, 0) == 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            closed_at = Some(id);
        }
        Ok(())
    });
    writeln!(log, "result={result:?}")?;
    drop(log);
    let report = fs::read_to_string(report)?;
    println!("{report}");
    let closed_at = closed_at.ok_or(io::Error::other("close not injected"))?;
    let failure = result.unwrap_err().to_string();
    assert!(failure.contains("WGC") && failure.contains("chart exited: chart closed"));
    assert!(report.lines().any(|line| line.starts_with("prefix ")
        && line.contains("csv_flush=Ok(())")
        && line.ends_with("encoder_success=true")));
    let slots = parse_slots(BufReader::new(File::open(dir.join("frames.csv"))?), fps)?;
    let count = slots.ids.len() as u32;
    assert!(count > closed_at && count < 10 * fps);
    assert!(report.contains(&format!(
        "capture_failed last_valid=Some({}) next_slot={count} ",
        count - 1
    )));
    let path = dir.join("capture.webm");
    let guard = Guard::start(None)?;
    let error = read_video(&guard, &path, fps, &slots)?;
    println!(
        "closed_at={closed_at} decoded={} max_pts_error_us={error}",
        count + fps
    );
    timing::check_sync(&guard, &path, &mut io::stdout(), 1)?;
    drop(scratch);
    assert!(!dir.try_exists()?);
    Ok(())
}
