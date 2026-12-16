//! Read-only triage for a failed motion recording. Packet counts describe
//! what the demuxer can still read, never decoded frames or a passing audit.
use super::{Guard, parse_slots, recording_dir};
use std::{
    fs::File,
    io::{self, BufReader, Read, Seek},
    os::windows::{fs::OpenOptionsExt, process::CommandExt},
    path::Path,
    process::{Command, Stdio},
};

#[path = "../../webm.rs"]
mod webm;

fn field<'a>(line: &'a str, name: &str) -> io::Result<&'a str> {
    line.split([' ', '|'])
        .find_map(|pair| pair.strip_prefix(name))
        .ok_or(io::Error::other("missing motion metadata"))
}

fn packet_counts(
    guard: &Guard,
    mut prefix: impl Read,
    size: u64,
    fps: u32,
) -> io::Result<(u64, u64)> {
    let mut probe = guard.spawn(
        Command::new("ffprobe")
            .creation_flags(0x08000000)
            .args([
                "-v",
                "error",
                "-protocol_whitelist",
                "pipe",
                "-f",
                "matroska",
                "-count_packets",
                "-show_entries",
                "stream=codec_type,codec_name,width,height,avg_frame_rate,nb_read_packets",
                "-of",
                "compact=p=0",
                "-i",
                "pipe:0",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped()),
    )?;
    // Only two stream summaries are expected. Always close stdin and reap
    // the probe on a short read, a malformed container or a broken pipe.
    let mut pipe = probe.stdin.take().unwrap();
    let written = io::copy(&mut prefix, &mut pipe);
    drop(pipe);
    let output = probe.wait_with_output()?;
    if written? != size || !output.status.success() {
        return Err(io::Error::other("cannot inspect complete clusters"));
    }
    let text = std::str::from_utf8(&output.stdout).map_err(io::Error::other)?;
    let mut video = None;
    let mut audio = None;
    for line in text.lines().filter(|l| !l.is_empty()) {
        let n: u64 = field(line, "nb_read_packets=")?
            .parse()
            .map_err(io::Error::other)?;
        if n == 0 {
            return Err(io::Error::other("empty motion track"));
        }
        match (field(line, "codec_type=")?, field(line, "codec_name=")?) {
            ("video", "av1" | "vp8")
                if video.is_none()
                    && field(line, "width=")? == "1920"
                    && field(line, "height=")? == "1080"
                    && field(line, "avg_frame_rate=")? == format!("{fps}/1") =>
            {
                video = Some(n)
            }
            ("audio", "opus") if audio.is_none() => audio = Some(n),
            _ => return Err(io::Error::other("unexpected motion tracks")),
        }
    }
    video
        .zip(audio)
        .ok_or(io::Error::other("missing motion track"))
}

pub(super) struct Interrupted {
    pub source: File,
    pub slots: super::Slots,
    pub fps: u32,
    pub prefix: u64,
}

pub(super) fn open_failed(dir: &Path) -> io::Result<Interrupted> {
    let dir = recording_dir(dir)?;
    let open = |name: &str| {
        File::options()
            .read(true)
            .share_mode(0)
            .open(dir.join(name))
    };
    let mut source = open("capture.webm")?;
    let mut log = String::new();
    open("result.txt")?
        .take(1024 * 1024 + 1)
        .read_to_string(&mut log)?;
    let terminal = log.lines().last().unwrap_or_default();
    if log.len() > 1024 * 1024
        || log.lines().filter(|s| s.starts_with("result=")).count() != 1
        || !(terminal.starts_with("result=Err(") || terminal.starts_with("result=timeout "))
    {
        return Err(io::Error::other("expected a failed motion log"));
    }
    let header = log.lines().next().unwrap_or_default();
    let fps: u32 = field(header, "fps=")?.parse().map_err(io::Error::other)?;
    let seconds: u32 = field(header, "counted_s=")?
        .parse()
        .map_err(io::Error::other)?;
    if !matches!(fps, 5 | 16 | 24 | 30 | 60)
        || !matches!(seconds, 10 | 1800 | 7200)
        || field(header, "preroll_s=")? != "1"
        || field(header, "audio=")? != "synthetic"
    {
        return Err(io::Error::other("unsupported motion header"));
    }
    let slots = parse_slots(BufReader::new(open("frames.csv")?), fps)?;
    let n = slots.ids.len() as u32;
    if n > fps * seconds {
        return Err(io::Error::other("more slots than planned"));
    }
    println!(
        "recording=failed last_logged_slot={} logged_slots={n} received={} missing={} planned_slots={} preroll={fps}",
        n - 1,
        slots.received,
        n - slots.received,
        fps * seconds
    );

    let size = source.metadata()?.len();
    let mut scan = webm::Scan::default();
    scan.advance(&mut BufReader::new(&mut source), size)?;
    if scan.complete == 0 {
        return Err(io::Error::other("no complete WebM clusters"));
    }
    println!(
        "clusters={} source_bytes={size} complete_cluster_end={} bytes_after_clusters={}",
        scan.clusters,
        scan.complete,
        size - scan.complete
    );
    source.rewind()?;
    Ok(Interrupted {
        source,
        slots,
        fps,
        prefix: scan.complete,
    })
}

pub fn inspect(dir: &Path) -> io::Result<()> {
    let Interrupted {
        source,
        slots,
        fps,
        prefix,
    } = open_failed(dir)?;
    let guard = Guard::start(None)?;
    let (video, audio) = packet_counts(&guard, source.take(prefix), prefix, fps)?;
    let logged = slots.ids.len() as u64 + u64::from(fps);
    println!(
        "video_packets={video} audio_packets={audio} logged_with_preroll={logged} packet_deficit={} packet_excess={} decoded=false",
        logged.saturating_sub(video),
        video.saturating_sub(logged)
    );
    Ok(())
}
