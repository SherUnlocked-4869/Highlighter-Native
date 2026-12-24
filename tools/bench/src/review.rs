//! Offline D2 reports. Only measurements from equivalent scenarios can be
//! compared. A target describes one metric, never overall product acceptance.
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{self, Read},
};

#[cfg(test)]
mod tests;

const LIMIT: u64 = 1024 * 1024;
const CONDITIONS: &[&str] = &[
    "hardware",
    "resolution",
    "scale",
    "power",
    "workload",
    "dependencies",
    "start",
    "profile",
    "scope",
    "kind",
];
const COUNTERS: &[&str] = &[
    "private_bytes",
    "working_set",
    "gpu_dedicated",
    "gpu_shared",
    "cpu_ppm",
    "gdi",
    "user",
    "handles",
    "threads",
    "children",
    "cache_bytes",
    "temp_bytes",
];
// Time unit is microseconds. Cancellation has its own twenty-operation
// workload and a per-stop deadline instead of the interaction P95 target.
const TARGETS: &[(&str, u64)] = &[
    ("tray", 150_000),
    ("page", 80_000),
    ("capture", 150_000),
    ("clipboard", 100_000),
    ("search", 200_000),
    ("stop_ui", 100_000),
    ("stop_worker", 2_000_000),
    ("elapsed", 0),
];

// Separate optional probes from the original review suite. In particular,
// a message receipt or backend search result does not prove that it was
// painted or selectable. An older report must keep its original coverage.
const EXPERIENCE: &[(&str, u64)] = &[
    ("tray_capture", 150_000),
    ("save_feedback", 32_000),
    ("usage_filter", 20_000),
    ("shot_search", 100_000),
    ("clipboard_search", 100_000),
    ("tray_wait", 0),
    ("save_receive", 0),
    ("png_write", 0),
    ("usage_first", 0),
    ("selection_ready", 0),
];

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn load(input: impl Read) -> io::Result<Value> {
    let mut bytes = Vec::new();
    input.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(invalid("review input exceeds 1 MiB"));
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    let value: Value = serde_json::from_slice(bytes)?;
    summarize(&value)
}

fn label(value: &Value) -> io::Result<&str> {
    value
        .as_str()
        .filter(|s| {
            (1..=96).contains(&s.len())
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
        })
        .ok_or(invalid("expected an anonymized label or unknown"))
}

fn labels(source: &Value, keys: &[&str]) -> io::Result<Value> {
    let mut result = json!({});
    for key in keys {
        result[*key] = json!(label(&source[*key])?);
    }
    Ok(result)
}

fn latency(name: &str, target: u64, data: &Value, warm: usize) -> io::Result<Value> {
    let samples = data
        .as_array()
        .ok_or(invalid("expected latency_us arrays"))?;
    if warm > samples.len() {
        return Err(invalid("warmup exceeds sample count"));
    }
    let mut times = vec![];
    let (mut failed, mut timeouts, mut warm_errors) = (0, 0, 0);
    for (i, n) in samples.iter().enumerate() {
        if let Some(us) = n.as_u64().filter(|t| *t <= i64::MAX as u64) {
            if i >= warm {
                times.push(us);
            }
        } else if n == "fail" || n == "timeout" {
            if i < warm {
                warm_errors += 1;
            } else if n == "timeout" {
                timeouts += 1;
            } else {
                failed += 1;
            }
        } else {
            return Err(invalid("expected integer microseconds, fail or timeout"));
        }
    }
    times.sort_unstable();
    let percentile = |p: usize| {
        let rank = (times.len() * p).div_ceil(100);
        rank.checked_sub(1).map(|i| times[i])
    };
    let stop = name.starts_with("stop_");
    let n = samples.len() - warm;
    let minimum = if stop { 20 } else { 30 };
    let complete = warm >= 3 && warm_errors == 0 && failed + timeouts == 0 && n >= minimum;
    let p95 = percentile(95);
    let max = times.last().copied();
    let measured = if stop { max } else { p95 };
    let status = if failed + timeouts + warm_errors > 0 {
        "failures"
    } else if !complete {
        "insufficient"
    } else if target == 0 {
        "measured"
    } else if measured.is_some_and(|t| t > target) {
        "over_limit"
    } else {
        "within_limit"
    };
    Ok(
        json!({"n":n, "success":times.len(), "failed":failed, "timeout":timeouts,
        "warmup_errors":warm_errors, "p50":percentile(50), "p95":p95, "max":max,
        "limit":(target != 0).then_some(target), "status":status, "complete":complete}),
    )
}

// Snapshots are [warm, peak, +10s, +60s]. Do not interpolate absent values or
// join nonconsecutive rounds across a missed measurement.
fn resources(data: &Value) -> io::Result<Value> {
    let rounds = data.as_array().ok_or(invalid("expected resource rounds"))?;
    if rounds.len() > 256 {
        return Err(invalid("expected at most 256 resource rounds"));
    }
    let mut missing = vec![];
    let mut rising = vec![];
    let mut counters = json!({});
    for name in COUNTERS {
        let mut values = vec![];
        let mut lows = vec![];
        let mut complete = !rounds.is_empty();
        for round in rounds {
            let mut row = [None; 4];
            if !round[*name].is_null() {
                let cells = round[*name]
                    .as_array()
                    .filter(|v| v.len() == 4)
                    .ok_or(invalid("expected four resource checkpoints"))?;
                for (slot, cell) in row.iter_mut().zip(cells) {
                    if !cell.is_null() {
                        let value = cell.as_u64().ok_or(invalid("invalid resource counter"))?;
                        if *name == "cpu_ppm" && value > 1_000_000 {
                            return Err(invalid("invalid normalized CPU parts per million"));
                        }
                        *slot = Some(value);
                    }
                }
            }
            complete &= row.iter().all(Option::is_some);
            lows.push(row[3]);
            values.push(row);
        }
        if !complete {
            missing.push(*name);
        }
        if lows
            .windows(3)
            .any(|w| matches!(w, [Some(a),Some(b),Some(c)] if a < b && b < c))
        {
            rising.push(*name);
        }
        if values.iter().flatten().any(Option::is_some) {
            counters[*name] = json!(values);
        }
    }
    let mut owners = vec![];
    let mut remaining = vec![];
    for (i, round) in rounds.iter().enumerate() {
        let fields = round
            .as_object()
            .ok_or(invalid("expected resource object"))?;
        if fields
            .keys()
            .any(|k| !COUNTERS.contains(&k.as_str()) && k != "unfinished" && k != "owner")
        {
            return Err(invalid("unknown resource metric"));
        }
        if round["unfinished"].is_null() {
            remaining.push(None);
        } else {
            remaining.push(Some(
                round["unfinished"]
                    .as_u64()
                    .ok_or(invalid("invalid task count"))?,
            ));
        }
        if !round["owner"].is_null() {
            owners.push(json!({"round":i+1,"owner":label(&round["owner"])?}));
        }
    }
    let status = if !rising.is_empty() || remaining.iter().flatten().any(|n| *n > 0) {
        "investigate"
    } else if rounds.len() < 3 || remaining.contains(&None) || !missing.is_empty() {
        "incomplete"
    } else {
        "review_trends"
    };
    Ok(
        json!({"rounds":rounds.len(),"checkpoints":counters,"missing":missing,
        "rising_60s":rising,"unfinished":remaining,"owners":owners,"status":status}),
    )
}

fn idle(data: &Value) -> io::Result<Value> {
    let samples = data
        .as_array()
        .ok_or(invalid("expected idle_cpu_ppm array"))?;
    let mut sum = 0;
    let mut valid = 0;
    for sample in samples {
        if !sample.is_null() {
            sum += sample
                .as_u64()
                .filter(|v| *v <= 1_000_000)
                .ok_or(invalid("invalid normalized CPU parts per million"))?;
            valid += 1;
        }
    }
    let complete = valid >= 60 && valid == samples.len();
    let status = if !complete {
        "insufficient"
    } else if sum >= 2000 * valid as u64 {
        "over_limit"
    } else {
        "within_limit"
    };
    Ok(
        json!({"seconds":samples.len(), "valid":valid,"status":status,
        "mean_ppm": complete.then(||sum as f64 / valid as f64)}),
    )
}

fn summarize(v: &Value) -> io::Result<Value> {
    // Accept the version and build fields verbatim from summary.json or the
    // archive manifest. Never echo unrelated fields from the input file.
    let version = label(&v["version"])?;
    let mut build = labels(&v["build"], &["number", "sourceCommit", "sourceState"])?;
    let number = build["number"].as_str().unwrap();
    let revision = &v["build"]["revision"];
    match revision.as_u64() {
        Some(value @ 1..=65535) if number.ends_with(&format!(".{value:05}")) => {}
        None if revision.is_null() && number == "unknown" => {}
        _ => return Err(invalid("build number and revision disagree")),
    }
    build["revision"] = revision.clone();
    let conditions = labels(&v["conditions"], CONDITIONS)?;
    let mut result =
        json!({"version":version,"build":build,"conditions":conditions,"latency_us":{}});
    let mut missing = vec![];
    if !v["latency_us"].is_null() {
        let warm = v["warmup"]
            .as_u64()
            .ok_or(invalid("missing warmup count"))? as usize;
        result["warmup"] = json!(warm);
        let metrics = v["latency_us"]
            .as_object()
            .ok_or(invalid("expected latency_us object"))?;
        for (name, samples) in metrics {
            let &(_, target) = TARGETS
                .iter()
                .chain(EXPERIENCE)
                .find(|(k, _)| name == k)
                .ok_or(invalid("unknown latency metric"))?;
            result["latency_us"][name] = latency(name, target, samples, warm)?;
        }
    }
    let experience = EXPERIENCE
        .iter()
        .any(|&(name, _)| !result["latency_us"][name].is_null());
    let extra = if experience { EXPERIENCE } else { &[] };
    for &(name, limit) in TARGETS.iter().chain(extra) {
        if limit > 0 && result["latency_us"][name].is_null() {
            missing.push(name);
        }
    }
    if v["resources"].is_null() {
        missing.push("resources");
    } else {
        result["resources"] = resources(&v["resources"])?;
    }
    if v["idle_cpu_ppm"].is_null() {
        missing.push("idle_cpu_ppm");
    } else {
        result["idle_cpu_ppm"] = idle(&v["idle_cpu_ppm"])?;
    }
    if !result["latency_us"].as_object().unwrap().is_empty()
        || !v["resources"].is_null()
        || !v["idle_cpu_ppm"].is_null()
    {
        result["unmeasured"] = json!(missing);
        Ok(result)
    } else {
        Err(invalid("no measurements"))
    }
}

fn compare(current: &Value, before: &Value) -> Value {
    let mut mismatches: Vec<_> = CONDITIONS
        .iter()
        .copied()
        .filter(|k| {
            current["conditions"][*k]
                .as_str()
                .is_none_or(|s| s.eq_ignore_ascii_case("unknown"))
                || current["conditions"][*k] != before["conditions"][*k]
        })
        .collect();
    if current["warmup"] != before["warmup"] {
        mismatches.push("warmup");
    }
    let mut deltas = json!({});
    let mut skipped = vec![];
    if mismatches.is_empty() {
        for &(name, _) in TARGETS.iter().chain(EXPERIENCE) {
            let a = &before["latency_us"][name];
            let b = &current["latency_us"][name];
            if a["complete"] != true || b["complete"] != true || a["n"] != b["n"] {
                if !a.is_null() || !b.is_null() {
                    skipped.push(name);
                }
                continue;
            }
            // Complete samples have a non-empty distribution of nonnegative i64s.
            let delta = |key: &str| b[key].as_i64().unwrap() - a[key].as_i64().unwrap();
            deltas[name] = json!({
                "p95":delta("p95"), "max":delta("max"),
                "crossed_limit":a["status"] == "within_limit" && b["status"] == "over_limit",
            });
        }
    }
    json!({"different_or_unknown":mismatches,"unpaired":skipped,"delta_us":deltas})
}

pub fn run(paths: &[String]) -> io::Result<()> {
    if !(1..=2).contains(&paths.len()) {
        return Err(invalid("review CURRENT.json [BASELINE.json]"));
    }
    let current = load(File::open(&paths[0])?)?;
    let mut output = json!({});
    if let Some(path) = paths.get(1) {
        let base = load(File::open(path)?)?;
        output["comparison"] = compare(&current, &base);
        output["baseline"] = base;
    }
    output["current"] = current;
    println!("{}", serde_json::to_string_pretty(&output)?);
    Ok(())
}
