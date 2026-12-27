use super::*;
use husage::{ActivityRow, Bucket, SessionBucket, UsageData};

const NOW: i64 = 1_798_113_600;

fn generated(n: usize, dense: bool) -> UsageData {
    let mut data = UsageData::default();
    for i in 0..n {
        let index = i / 8;
        let source = UsageSource::ALL[index % 3];
        let file = data
            .cache
            .entry(source)
            .or_default()
            .files
            .entry(format!("file{index}"))
            .or_default();
        let distance = if dense {
            8 * (i / 120) + i % 8 + 1
        } else {
            i + 1
        };
        let hour_start = NOW - (distance as i64) * 1800;
        let model = format!("model{}", i % 5);
        let project = format!("p{}", index % 30);
        let project_name = format!("Project {}", index % 30);
        let session = format!("s{index}");
        let totals = Totals {
            input_tokens: 1000,
            output_tokens: 300,
            total_tokens: 1300,
            billable_total_tokens: 1300,
            conversation_count: 1,
            ..Default::default()
        };
        file.buckets.push(Bucket {
            source,
            model: model.clone(),
            hour_start,
            totals,
            usage_precision: None,
        });
        file.sessions.push(SessionBucket {
            source,
            session: session.clone(),
            title: format!("Session {index}"),
            project: project.clone(),
            project_name: project_name.clone(),
            model: model.clone(),
            hour_start,
            first_at: hour_start,
            last_at: hour_start + 60,
            active_seconds: 60.,
            totals,
        });
        file.activities.push(ActivityRow {
            source,
            session,
            project,
            project_name,
            model,
            hour_start,
            kind: if i % 2 == 0 { "tool" } else { "skill" }.into(),
            name: format!("action{}", i % 7),
            calls: 1,
            last_at: hour_start + 10,
        });
    }
    for source in UsageSource::ALL {
        data.sources
            .insert(source, SourceStatus::new(SourceState::Ok));
    }
    // Build both indexes through the production scan path, keeping every fixture row.
    data.prune_before(i64::MIN);
    data
}

fn query_page(store: &TestStore, spec: QuerySpec) -> Request {
    Request {
        store: store.0.clone(),
        view: View::Dashboard {
            spec,
            yearly: false,
            day: None,
        },
    }
}

fn check(cache: &mut recent::Cache, request: &Request, data: &UsageData) {
    let actual = cache.read(request).unwrap();
    let expected = request
        .query(data, request.store.data_size_bytes(), Ok(Vec::new()))
        .unwrap();
    assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
}

#[test]
fn prices_days_filter_scope_and_rolling_totals_match_a_complete_read() {
    let store = TestStore::new();
    let mut data = generated(96, false);
    let mut older = generated(24, false);
    for row in &mut older.buckets {
        row.hour_start -= 45 * 86400;
    }
    data.buckets.extend(older.buckets);
    data.prices.push(husage::PriceVersion {
        model: "model0".into(),
        input: 2.,
        output: 6.,
        ..Default::default()
    });
    data.prices.push(husage::PriceVersion {
        model: "model0".into(),
        effective_from: "2026-12-24".into(),
        input: 5.,
        output: 8.,
        ..Default::default()
    });
    store.0.save(&data).unwrap();
    let mut cache = recent::Cache::default();
    for period in [Period::Today, Period::Last7, Period::Last30, Period::Custom] {
        let mut spec = QuerySpec::all(TimeZone::Fixed(480), NOW);
        spec.period = period;
        if period == Period::Custom {
            spec.from = Some("2026-11-30".into());
            spec.to = Some("2026-12-23".into());
        }
        for project in [None, Some("p0".to_owned())] {
            spec.project = project;
            for model in [None, Some("model0".to_owned()), Some("missing".to_owned())] {
                spec.model = model;
                for source in [vec![], vec![UsageSource::Codex]] {
                    spec.sources = source;
                    check(&mut cache, &query_page(&store, spec.clone()), &data);
                }
            }
        }
    }
    let spec = QuerySpec::all(TimeZone::Fixed(480), NOW);
    check(
        &mut cache,
        &Request {
            store: store.0.clone(),
            view: View::Hour {
                spec: spec.clone(),
                day: husage::time::today(spec.tz, NOW),
                owner: 2,
            },
        },
        &data,
    );
    assert_eq!(cache.reads, 1);
    assert!(cache.bytes() > 0 && cache.bytes() <= 16 * 1024 * 1024);
    for period in [Period::Last90, Period::All, Period::Custom, Period::Today] {
        check(&mut cache, &query_page(&store, spec.clone()), &data);
        let mut wide = spec.clone();
        wide.period = period;
        wide.from = Some("2026-11-01".into());
        wide.to = Some("2026-12-01".into());
        let mut request = query_page(&store, wide);
        if period == Period::Today
            && let View::Dashboard { yearly, .. } = &mut request.view
        {
            *yearly = true;
        }
        let before = cache.reads;
        check(&mut cache, &request, &data);
        assert_eq!(cache.reads, before + 1);
    }
}

#[test]
fn stale_root_file_backup_snapshot_day_zone_and_price_do_not_reuse_rows() {
    let a = TestStore::new();
    let b = TestStore::new();
    let data = generated(12, false);
    a.0.save(&data).unwrap();
    b.0.save(&data).unwrap();
    let mut cache = recent::Cache::default();
    let mut spec = QuerySpec::all(TimeZone::Utc, NOW);
    check(&mut cache, &query_page(&a, spec.clone()), &data);
    check(&mut cache, &query_page(&b, spec.clone()), &data);
    spec.now += 86400;
    check(&mut cache, &query_page(&b, spec.clone()), &data);
    spec.tz = TimeZone::Fixed(30);
    check(&mut cache, &query_page(&b, spec.clone()), &data);
    let path = b.0.dir().join("usage.json");
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    fs::rename(&path, b.0.dir().join("old.json")).unwrap();
    let mut replacement = data.clone();
    replacement.buckets[0].totals.input_tokens += 1;
    b.0.save(&replacement).unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().len(),
        fs::metadata(b.0.dir().join("old.json")).unwrap().len()
    );
    check(&mut cache, &query_page(&b, spec.clone()), &replacement);
    fs::copy(&path, b.0.dir().join("usage.json.bak")).unwrap();
    check(&mut cache, &query_page(&b, spec.clone()), &replacement);
    replacement.prices.push(husage::PriceVersion {
        model: "model0".into(),
        input: 3.,
        ..Default::default()
    });
    b.0.save(&replacement).unwrap();
    check(&mut cache, &query_page(&b, spec.clone()), &replacement);
    fs::write(b.0.dir().join("snapshots.json"), b"broken").unwrap();
    let Answer::Page(page) = cache.read(&query_page(&b, spec.clone())).unwrap() else {
        panic!()
    };
    assert!(page.snapshots.is_err());
    assert_eq!(cache.bytes(), 0);
    b.0.clear_usage().unwrap();
    check(&mut cache, &query_page(&b, spec), &b.0.load().unwrap());
    assert_eq!(cache.reads, 9);
}

#[test]
fn oversized_variable_fields_force_uncached_fallback_without_truncation() {
    let store = TestStore::new();
    let mut data = generated(8, false);
    data.sources.get_mut(&UsageSource::Codex).unwrap().detail = Some("a".repeat(16 * 1024 * 1024));
    store.0.save(&data).unwrap();
    let mut cache = recent::Cache::default();
    let req = query_page(&store, QuerySpec::all(TimeZone::Utc, NOW));
    for _ in 0..2 {
        let Answer::Page(page) = cache.read(&req).unwrap() else {
            panic!()
        };
        assert_eq!(
            page.sources[0].detail.as_ref().unwrap().len(),
            16 * 1024 * 1024
        );
        assert_eq!(cache.bytes(), 0);
    }
    assert_eq!(cache.reads, 2);
}

// Preserve the pre-cache page read, using the same query/format layer as the
// new path. Neither side includes the GPUI event loop or source log scanning.
fn uncached(req: &Request) -> Answer {
    let data = req.store.load().unwrap();
    req.query(
        &data,
        req.store.data_size_bytes(),
        husage::exchange::list_snapshots(&req.store).map_err(|e| e.message()),
    )
    .unwrap()
}

#[test]
#[ignore = "Synthetic file I/O, run explicitly in release mode"]
fn paired_dashboard_timings() {
    for dense in [false, true] {
        for n in [2_000, 12_000, 24_000] {
            let store = TestStore::new();
            let data = generated(n, dense);
            store.0.save(&data).unwrap();
            let size = store.0.data_size_bytes();
            let base = QuerySpec::all(TimeZone::Local, NOW);
            let mut cache = recent::Cache::default();
            for period in [Period::Today, Period::Last7, Period::Last30] {
                for filter in 0..7 {
                    for project in [None, Some("p0".to_owned())] {
                        let mut spec = base.clone();
                        spec.period = period;
                        spec.project = project;
                        if filter < 5 {
                            spec.model = Some(format!("model{filter}"));
                        }
                        if filter == 5 {
                            spec.sources = vec![UsageSource::Codex];
                        }
                        check(&mut cache, &query_page(&store, spec), &data);
                    }
                }
            }
            println!(
                "projection,{n},{dense},{size},{},{}",
                cache.bytes(),
                cache.reads
            );
            drop(data);
            drop(cache);
            for i in 0..35 {
                let first = query_page(&store, base.clone());
                let mut spec = base.clone();
                spec.model = Some(format!("model{}", i % 5));
                let model = query_page(&store, spec);
                let mut old = Vec::new();
                let mut current = Vec::new();
                let mut times = [0u128; 4];
                let mut cache = recent::Cache::default();
                for use_cache in [i % 2 == 0, i % 2 != 0] {
                    for (step, req) in [&first, &model].into_iter().enumerate() {
                        let start = Instant::now();
                        let answer = if use_cache {
                            cache.read(req).unwrap()
                        } else {
                            uncached(req)
                        };
                        times[step * 2 + usize::from(use_cache)] = start.elapsed().as_micros();
                        if use_cache {
                            current.push(answer);
                        } else {
                            old.push(answer);
                        }
                    }
                }
                assert_eq!(format!("{old:?}"), format!("{current:?}"));
                if i >= 3 {
                    println!(
                        "usage,{n},{dense},{},{},{},{},{},{},{}",
                        i - 2,
                        times[0],
                        times[1],
                        times[2],
                        times[3],
                        cache.bytes(),
                        cache.reads
                    );
                }
            }
        }
    }
}

#[test]
#[ignore = "Sample only the test process, separately from timings"]
fn first_read_private_bytes() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use windows_sys::Win32::System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
        Threading::GetCurrentProcess,
    };
    fn private() -> usize {
        let mut info = PROCESS_MEMORY_COUNTERS_EX::default();
        info.cb = size_of_val(&info) as u32;
        assert_ne!(
            unsafe {
                K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut info).cast(), info.cb)
            },
            0
        );
        info.PrivateUsage
    }
    for dense in [false, true] {
        let store = TestStore::new();
        store.0.save(&generated(24000, dense)).unwrap();
        let mut cache = recent::Cache::default();
        let req = query_page(&store, QuerySpec::all(TimeZone::Local, NOW));
        let start = private();
        let running = AtomicBool::new(true);
        let (peak, answer) = std::thread::scope(|s| {
            let sampler = s.spawn(|| {
                let mut peak = private();
                while running.load(Ordering::Relaxed) {
                    peak = peak.max(private());
                    std::thread::sleep(Duration::from_millis(2));
                }
                peak
            });
            let answer = cache.read(&req);
            running.store(false, Ordering::Relaxed);
            (sampler.join().unwrap(), answer.unwrap())
        });
        let after = private();
        let bytes = cache.bytes();
        drop(answer);
        drop(cache);
        let end = private();
        println!("private,{dense},{start},{peak},{after},{end},{bytes}");
    }
}

#[test]
#[ignore = "Worst-case warm query, including all models and projects"]
fn dense_thirty_days() {
    let store = TestStore::new();
    let data = generated(24000, true);
    store.0.save(&data).unwrap();
    let mut spec = QuerySpec::all(TimeZone::Local, NOW);
    spec.period = Period::Last30;
    let req = query_page(&store, spec);
    let mut cache = recent::Cache::default();
    check(&mut cache, &req, &data);
    for i in 0..35 {
        let start = Instant::now();
        let result = cache.read(&req).unwrap();
        let us = start.elapsed().as_micros();
        assert_eq!(1, cache.reads);
        if i >= 3 {
            println!("dense30,{},{}", i - 2, us);
        }
        std::hint::black_box(result);
    }
}
