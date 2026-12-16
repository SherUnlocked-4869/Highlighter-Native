//! Exercise an actual FFmpeg stream with a private byte limit. Only the test
//! file can hit this artificial limit. Never change volume quotas or fill a disk.
use super::{Chart, FPS, encoder, recovery::Journal, scheduled};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    process::Stdio,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::Foundation::ERROR_DISK_FULL;

struct Limited<W> {
    inner: W,
    remaining: usize,
    partial: bool,
    injected: bool,
}
impl<W: Write> Write for Limited<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.is_empty() {
            return Ok(0);
        }
        if self.remaining == 0 {
            self.injected = true;
            return Err(io::Error::from_raw_os_error(ERROR_DISK_FULL as i32));
        }
        let written = self
            .inner
            .write(&bytes[..bytes.len().min(self.remaining)])?;
        self.remaining -= written;
        self.partial |= written > 0 && written < bytes.len();
        Ok(written)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

fn limited_copy(input: &mut impl Read, dest: impl Write, limit: usize) -> io::Result<bool> {
    let mut sink = Limited {
        inner: dest,
        remaining: limit,
        partial: false,
        injected: false,
    };
    let mut buffer = [0; 16 * 1024];
    loop {
        let n = input.read(&mut buffer)?;
        if n == 0 {
            return Err(io::Error::other("encoder exited before injected fault"));
        }
        if let Err(e) = sink.write_all(&buffer[..n]) {
            // A genuine storage failure is never reported as a test injection.
            if sink.injected && e.raw_os_error() == Some(ERROR_DISK_FULL as i32) {
                return Ok(sink.partial);
            }
            return Err(e);
        }
    }
}

pub fn run() -> io::Result<()> {
    const FRAMES: u32 = 7 * FPS;
    let limit = std::env::args()
        .nth(2)
        .map(|raw| raw.parse::<usize>())
        .transpose()
        .map_err(io::Error::other)?
        .unwrap_or(65_537);
    if !(1..=90 * 1024).contains(&limit) {
        return Err(io::Error::other("limit must be 1..92160 bytes"));
    }
    let mut chart = Chart::new()?;
    let root = format!(".tmp-record-{}", std::process::id());
    fs::create_dir(&root)?;
    let path = format!("{root}/capture.webm");
    let mut journal = Journal::create(&root)?;
    let dest = File::create_new(&path)?;
    println!("recording={path} requested_frames={FRAMES} limit_bytes={limit}");
    let mut child = encoder(7)
        .args(["-f", "webm", "pipe:1"])
        .stdout(Stdio::piped())
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    let mut output = child.stdout.take().unwrap();
    let mut submitted = 0u32;
    let start = Instant::now();
    let (feed, partial, status) = thread::scope(|scope| -> io::Result<_> {
        let (tx, rx) = mpsc::sync_channel(1);
        let writer = scope.spawn(move || {
            let result = limited_copy(&mut output, dest, limit);
            // Signal before dropping the read handle. If the encoder blocks
            // writing its output, the watchdog still owns the process handle.
            let _ = tx.send(());
            result
        });
        let reaper = scope.spawn(move || {
            let timed_out = rx.recv_timeout(Duration::from_secs(20)).is_err();
            let _ = child.kill();
            let status = child.wait()?;
            if timed_out {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "disk fault test stalled",
                ));
            }
            Ok(status)
        });
        let feed = (|| -> io::Result<()> {
            for n in 0..FRAMES {
                thread::sleep(scheduled(n).saturating_sub(start.elapsed()));
                if writer.is_finished() {
                    break;
                }
                input.write_all(chart.capture(n)?)?;
                submitted += 1;
                if submitted.is_multiple_of(FPS) {
                    journal.checkpoint(&path, submitted)?;
                }
            }
            Ok(())
        })();
        drop(input);
        let status = reaper
            .join()
            .map_err(|_| io::Error::other("reaper crashed"))??;
        let partial = writer
            .join()
            .map_err(|_| io::Error::other("writer crashed"))??;
        Ok((feed, partial, status))
    })?;
    drop(chart);
    if let Err(e) = feed
        && e.kind() != io::ErrorKind::BrokenPipe
    {
        return Err(e);
    }
    if status.success() || submitted >= FRAMES || fs::metadata(&path)?.len() != limit as u64 {
        return Err(io::Error::other("expected midstream interruption"));
    }
    // Simulate a volume that cannot accommodate even the final checkpoint.
    // Recovery must independently re-scan the original in another process.
    println!(
        "fault=injected_disk_full win32=112 partial_write={partial} submitted={submitted} encoder_exit={status} elapsed_ms={}",
        start.elapsed().as_millis()
    );
    Err(io::Error::from_raw_os_error(ERROR_DISK_FULL as i32))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partial_write_then_disk_full() {
        let mut output = Vec::new();
        let mut input = &b"0123456789"[..];
        assert!(limited_copy(&mut input, &mut output, 7).unwrap());
        assert_eq!(output, b"0123456");
    }
    #[test]
    fn real_write_error_is_not_a_successful_injection() {
        struct Fail;
        impl Write for Fail {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::Error::from_raw_os_error(ERROR_DISK_FULL as i32))
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        assert_eq!(
            limited_copy(&mut &b"0"[..], Fail, 1)
                .unwrap_err()
                .raw_os_error(),
            Some(112)
        );
    }
}
