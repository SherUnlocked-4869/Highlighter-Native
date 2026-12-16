//! Read-only completeness check. Never infer a finished soak from elapsed wall time.
use std::{
    fs,
    io::{self, BufRead, BufReader},
    path::Path,
};
const HEADER: &str = "elapsed_ms,private_bytes,private_ws,cpu_pct,threads,handles,processes,cpu_ticks,gpu_dedicated_bytes,gpu_shared_bytes,gpu_busiest_pct,temp_file_bytes";
fn terminal(state: &str, seconds: usize) -> bool {
    let mut lines = state.lines();
    lines
        .next()
        .is_some_and(|s| s.starts_with(&format!("duration_s={seconds} start_unix=")))
        && lines.next() == Some("ready")
        && lines.next() == Some("host_exit=exit code: 0 sampling=Ok(())")
        && lines.next() == Some(format!("samples_complete={}", seconds + 1).as_str())
        && lines.next().is_none()
}
#[derive(Default)]
struct Window {
    private: Vec<u64>,
    handles: Vec<u64>,
    cpu: f64,
}
impl Window {
    fn report(&mut self, end: usize) {
        self.private.sort_unstable();
        self.handles.sort_unstable();
        let count = self.private.len();
        let median = |v: &[u64]| (v[(count - 1) / 2] as f64 + v[count / 2] as f64) / 2.0;
        println!(
            "end_s={end} n={count} private_median={} private_peak={} handles_median={} handles_peak={} cpu_avg_pct={:.6}",
            median(&self.private),
            self.private[count - 1],
            median(&self.handles),
            self.handles[count - 1],
            self.cpu / count as f64
        );
    }
}
fn scan(input: impl BufRead, seconds: usize) -> io::Result<()> {
    let mut rows = input.lines();
    if rows.next().transpose()?.as_deref() != Some(HEADER) {
        return Err(io::Error::other("unsupported tray CSV"));
    }
    let mut block = Window::default();
    let mut previous = None;
    for i in 0..=seconds {
        let Some(row) = rows.next() else {
            return Err(io::Error::other(format!(
                "incomplete samples: {i}/{}",
                seconds + 1
            )));
        };
        let row = row?;
        let f: Vec<_> = row.split(',').collect();
        if f.len() != 12 {
            return Err(io::Error::other("partial or malformed sample"));
        }
        let unsigned = |col: usize| f[col].parse::<u64>().map_err(io::Error::other);
        let t = f[0].parse::<f64>().map_err(io::Error::other)?;
        let cpu = f[3].parse::<f64>().map_err(io::Error::other)?;
        let ticks = unsigned(7)?;
        if !t.is_finite()
            || (t - i as f64 * 1000.).abs() > 1000.
            || unsigned(1)? == 0
            || unsigned(2)? == 0
            || unsigned(4)? == 0
            || unsigned(5)? == 0
            || unsigned(6)? != 1
            || previous.is_some_and(|(pt, pc)| t <= pt || ticks < pc)
            || (i > 0 && !(0.0..=100.).contains(&cpu))
        {
            return Err(io::Error::other(format!("invalid tray sample {i}")));
        }
        previous = Some((t, ticks));
        if i == 0 {
            continue;
        }
        block.private.push(unsigned(1)?);
        block.handles.push(unsigned(5)?);
        block.cpu += cpu;
        if i % 600 == 0 || i == seconds {
            block.report(i);
            block = Window::default();
        }
    }
    if rows.next().is_some() {
        return Err(io::Error::other("unexpected extra samples"));
    }
    Ok(())
}
pub fn run(path: &Path) -> io::Result<()> {
    if path.extension().and_then(|s| s.to_str()) != Some("csv") {
        return Err(io::Error::other("expected tray CSV"));
    }
    let state = fs::read_to_string(path.with_extension("txt"))?;
    let seconds = match state.split_whitespace().next() {
        Some("duration_s=28800") => 28800,
        Some("duration_s=3") => 3,
        _ => return Err(io::Error::other("unknown tray duration")),
    };
    scan(BufReader::new(fs::File::open(path)?), seconds)?;
    if !terminal(&state, seconds) {
        return Err(io::Error::other("missing successful exit or final count"));
    }
    println!(
        "duration_s={seconds} samples_complete={} host_exited=true smoke={} trend_review_required=true",
        seconds + 1,
        seconds == 3
    );
    Ok(())
}

#[test]
fn distinguish_incomplete_and_failed_samples() {
    let s = format!(
        "{HEADER}\n0,12,11,NaN,1,5,1,10,NaN,NaN,NaN,NaN\n1001,13,11,0,1,5,1,10,NaN,NaN,NaN,NaN\n"
    );
    assert!(scan(s.as_bytes(), 1).is_ok());
    assert!(scan(s.as_bytes(), 2).is_err());
    assert!(scan(s.replace("1001", "0").as_bytes(), 1).is_err());
    assert!(scan(s.replace("11,0,1", "11,NaN,1").as_bytes(), 1).is_err());
    let end = "duration_s=3 start_unix=1\nready\nhost_exit=exit code: 0 sampling=Ok(())\nsamples_complete=4\n";
    assert!(terminal(end, 3));
    assert!(!terminal(end, 28800));
    assert!(!terminal(&end.replace("code: 0", "code: 1"), 3));
    assert!(!terminal(&end.replace("complete=4", "complete=3"), 3));
}
