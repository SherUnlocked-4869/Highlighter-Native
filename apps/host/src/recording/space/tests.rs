use super::*;
use std::{cell::Cell, sync::mpsc};

const VIDEO_RATE: u64 = 1_000_000;
const WAV_RATE: u64 = 100_000;
const OUT: u64 = 100_000_000;

fn sample(seconds: u64, tracks: Storage) -> Sample {
    let mut audio = Audio::default();
    if !matches!(tracks, Storage::OutputOnly) {
        audio.add(WAV_RATE * seconds, WAV_RATE);
    }
    Sample {
        elapsed: Duration::from_secs(seconds),
        video: VIDEO_RATE * seconds,
        audio,
        free: OUT,
        tracks,
    }
}

fn measured(s: Sample) -> View {
    let mut monitor = Monitor::default();
    monitor.update(sample(5, Storage::OutputOnly));
    monitor.update(s)
}

#[test]
fn remux_and_retained_tracks_are_reserved_once_per_volume() {
    // At 10s the silent remux needs 10.5 MB. Each further second adds 1 MB
    // to the live video and 1.05 MB to the reserved final size.
    assert_eq!(
        measured(sample(10, Storage::OutputOnly)),
        View::Remaining(Limit::Output, (OUT - 10_500_000) / 2_050_000)
    );
    let same = sample(10, Storage::SameVolume { available: OUT });
    let live = VIDEO_RATE + WAV_RATE;
    let mux = (VIDEO_RATE + AAC_BYTES_PER_SECOND) * 105 / 100;
    assert_eq!(
        measured(same),
        View::Remaining(
            Limit::Output,
            (OUT - 10 * (mux + WAV_RATE)) / (live + mux + WAV_RATE)
        )
    );
    let separate = sample(
        10,
        Storage::OtherVolume {
            available: 2_000_000,
        },
    );
    assert_eq!(measured(separate), View::Remaining(Limit::Tracks, 10));
    let failed = Sample {
        audio: Audio {
            salvage: OUT - 1,
            ..Default::default()
        },
        ..sample(10, Storage::OutputOnly)
    };
    assert_eq!(measured(failed), View::Remaining(Limit::Output, 0));
}

#[test]
fn uncertain_readings_pause_and_unreachable_storage_do_not_invent_a_time() {
    let mut monitor = Monitor::default();
    let first = sample(5, Storage::OutputOnly);
    assert_eq!(monitor.update(first), View::Waiting);
    assert_eq!(
        monitor.update(sample(5, Storage::OutputOnly)),
        View::Unknown
    );
    assert_eq!(
        monitor.update(Sample {
            video: 5 * VIDEO_RATE,
            ..sample(10, Storage::OutputOnly)
        }),
        View::Unknown
    );
    assert_eq!(monitor.update(sample(15, Storage::Unknown)), View::Unknown);
    assert_eq!(
        monitor.update(sample(20, Storage::Unavailable)),
        View::TrackUnavailable
    );
    let missing = Storage::OtherVolume { available: 1 };
    assert_eq!(
        monitor.update(sample(25, missing)),
        View::Remaining(Limit::Tracks, 0)
    );
}

#[test]
fn disk_drop_and_recovery_are_advisory_and_use_active_time() {
    let mut monitor = Monitor::default();
    monitor.update(sample(5, Storage::OutputOnly));
    let low = monitor.update(Sample {
        free: 5000,
        ..sample(10, Storage::OutputOnly)
    });
    assert_eq!(low, View::Remaining(Limit::Output, 0));
    assert!(low.warn());
    let recovered = monitor.update(Sample {
        free: OUT * 100,
        ..sample(15, Storage::OutputOnly)
    });
    assert!(matches!(recovered, View::Remaining(Limit::Output, 301..)));
    assert!(!recovered.warn());
}

#[test]
fn first_riff_limit_wins_even_when_capture_gains_are_muted() {
    let mut s = sample(
        10,
        Storage::OtherVolume {
            available: 100_000_000_000,
        },
    );
    s.free = 100_000_000_000;
    s.audio.add(MAX_WAV_BYTES - 200_000 * 240, 200_000);
    assert_eq!(measured(s), View::Remaining(Limit::Wave, 240));
}

#[test]
fn no_storage_io_during_pause_or_after_cancellation() {
    let (stop, receiver) = mpsc::channel();
    let polls = Cell::new(0);
    let reads = Cell::new(0);
    sampling::poll(
        receiver,
        Duration::ZERO,
        || {
            polls.set(polls.get() + 1);
            assert!(polls.get() <= 4);
            polls.get() > 3
        },
        || {
            reads.set(reads.get() + 1);
            stop.send(()).unwrap();
        },
    );
    assert_eq!((polls.get(), reads.get()), (4, 1));
    let (stop, receiver) = mpsc::channel();
    drop(stop);
    sampling::poll(
        receiver,
        Duration::ZERO,
        || true,
        || panic!("polled after drop"),
    );
}
