use super::{Duration, Path, Stdio, ffmpeg, io, remux, repair_guard};
use std::fs::{self, File};

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
}

#[test]
#[ignore = "requires FFmpeg"]
fn repair_safety_rejects_extra_track() -> io::Result<()> {
    let guard = repair_guard(Duration::from_secs(10))?;
    let fixture = guard.output(ffmpeg().args([
        "-f",
        "lavfi",
        "-i",
        "color=s=64x64:r=10:d=0.3",
        "-f",
        "lavfi",
        "-i",
        "anullsrc=r=48000:cl=mono:d=0.3",
        "-map",
        "0:v",
        "-map",
        "1:a",
        "-map",
        "1:a",
        "-c:v",
        "libvpx",
        "-c:a",
        "libopus",
        "-f",
        "webm",
        "pipe:1",
    ]))?;
    assert!(fixture.status.success());
    let scratch = remux::Candidate::new(root())?;
    let bytes = fixture.stdout.as_slice();
    let result = remux::copy_verified(
        bytes,
        bytes.len() as u64,
        scratch.0.to_str().unwrap(),
        ffmpeg(),
        |cmd| guard.spawn(cmd),
    );
    assert_eq!(
        result.err().unwrap().to_string(),
        "unexpected additional recovery track"
    );
    Ok(())
}

#[test]
#[ignore = "requires FFmpeg"]
fn repair_safety_pins_candidate_until_publication() -> io::Result<()> {
    struct Dir(std::path::PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_file(self.0.join("published.webm"));
            let _ = fs::remove_dir(&self.0);
        }
    }
    let dir = root().join(format!(".tmp-verified-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let dir = Dir(dir);
    let guard = repair_guard(Duration::from_secs(10))?;
    let fixture = guard.output(ffmpeg().args([
        "-f",
        "lavfi",
        "-i",
        "color=s=64x64:r=10:d=0.2",
        "-f",
        "lavfi",
        "-i",
        "sine=r=48000:d=0.2",
        "-c:v",
        "libvpx",
        "-c:a",
        "libopus",
        "-f",
        "webm",
        "pipe:1",
    ]))?;
    assert!(fixture.status.success());
    let scratch = remux::Candidate::new(&dir.0)?;
    let bytes = fixture.stdout.as_slice();
    let verified = remux::copy_verified(
        bytes,
        bytes.len() as u64,
        scratch.0.to_str().unwrap(),
        ffmpeg(),
        |cmd| guard.spawn(cmd),
    )?;
    assert_eq!(verified.hashes.lines().count(), 2);
    assert_eq!(
        File::options()
            .write(true)
            .open(&scratch.0)
            .unwrap_err()
            .raw_os_error(),
        Some(32)
    );
    assert!(fs::remove_file(&scratch.0).is_err());
    let output = dir.0.join("published.webm");
    verified.publish(&output)?;
    assert!(verified.publish(&output).is_err());
    drop(verified);
    drop(scratch);
    assert!(output.metadata()?.len() > 0);
    Ok(())
}

#[test]
#[ignore = "requires FFmpeg"]
fn repair_safety_stalled_pipe_unwinds() -> io::Result<()> {
    let dir = root().join(format!(".tmp-idle-{}", std::process::id()));
    fs::create_dir(&dir)?;
    {
        let guard = repair_guard(Duration::from_millis(700))?;
        let candidate = remux::Candidate::new(&dir)?;
        File::create_new(&candidate.0)?.set_len(4096)?;
        let mut child = guard.spawn(
            ffmpeg()
                .args(["-f", "matroska", "-i", "pipe:0", "-f", "null", "-"])
                .stdin(Stdio::piped()),
        )?;
        let _pipe = child.stdin.take().unwrap();
        assert_eq!(child.wait()?.code(), Some(124));
        assert_eq!(guard.check().unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert!(guard.spawn(&mut ffmpeg()).is_err());
    }
    fs::remove_dir(dir)
}
