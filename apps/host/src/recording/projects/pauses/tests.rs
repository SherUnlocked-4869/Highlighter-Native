use super::*;

fn span(start_ms: u64, end_ms: u64) -> IdleSuggestion {
    IdleSuggestion { start_ms, end_ms }
}
fn input(duration: u64) -> PauseInput {
    PauseInput {
        duration,
        kept: vec![Clip {
            start: 0,
            end: duration,
        }],
        protected: Vec::new(),
    }
}
fn joint(a: &[IdleSuggestion], v: &[IdleSuggestion], edit: &PauseInput) -> Joint {
    intersect(a, v, edit, &AtomicBool::new(false)).unwrap()
}

#[test]
fn neither_mode_bridges_short_cues_or_double_pads_a_cut() {
    let edit = input(10_000);
    let video = [span(0, 10_000)];
    for gap in [1, 50, 100, 249, 250, 251] {
        let audio = [span(0, 4000), span(4000 + gap, 10_000)];
        let expected = [span(180, 3820), span(4180 + gap, 9820)];
        assert_eq!(silent_pauses(audio.to_vec()), expected);
        assert_eq!(joint(&audio, &video, &edit).spans, expected);
        assert_eq!(joint(&video, &audio, &edit).spans, expected);
    }
    let raw = parse_intervals(
        "silence_start: 0\nsilence_end: 2 | silence_duration: 2\nsilence_start: 2.1\nsilence_end: 5.5 | silence_duration: 3.4",
        10000,
        "silence_start:",
        "silence_end:",
    );
    assert_eq!(
        joint(&raw, &video, &edit).spans,
        [span(180, 1820), span(2280, 5320)]
    );
    assert!(joint(&[], &video, &edit).spans.is_empty());
    assert!(joint(&video, &[], &edit).spans.is_empty());
}

#[test]
fn only_the_kept_intersection_is_timed_and_manual_effects_win() {
    let mut edit = input(12_000);
    edit.kept = vec![
        Clip {
            start: 1000,
            end: 3900,
        },
        Clip {
            start: 4600,
            end: 10800,
        },
    ];
    let still = [
        span(400, 3000),
        span(3400, 4700),
        span(5400, 8000),
        span(8001, 12000),
    ];
    let audio = [span(0, 12000)];
    let found = joint(&audio, &still, &edit);
    assert_eq!(
        found.spans,
        [span(1180, 2820), span(5580, 7820), span(8181, 10620)]
    );
    edit.protected = vec![
        Clip {
            start: 1000,
            end: 1001,
        },
        Clip {
            start: 7600,
            end: 8000,
        },
        Clip {
            start: 10800,
            end: 11500,
        },
    ];
    let found = joint(&audio, &still, &edit);
    assert_eq!(found.protected, 2);
    assert_eq!(found.spans, [span(8181, 10620)]);
    // An interval one millisecond shorter than the threshold is never proposed.
    assert!(joint(&audio, &[span(1000, 2999)], &edit).spans.is_empty());
}

#[test]
fn cap_is_after_intersection_and_protection_and_cancel_never_returns_partial_suggestions() {
    let mut edit = input(400_000);
    edit.protected.push(Clip {
        start: 0,
        end: 180_000,
    });
    let video = [span(0, 400_000)];
    let audio: Vec<_> = (0..130).map(|i| span(i * 3000, i * 3000 + 2500)).collect();
    let found = joint(&audio, &video, &edit);
    assert_eq!(found.spans.len(), 60);
    assert_eq!(found.protected, 60);
    assert_eq!(found.spans[0].start_ms, 180_180);
    assert_eq!(found.unlisted_from, Some(360_000));
    assert!(intersect(&audio, &video, &edit, &AtomicBool::new(true)).is_err());
    assert!(
        intersect(
            &[span(5, 6000), span(5000, 8000)],
            &video,
            &edit,
            &AtomicBool::new(false)
        )
        .is_err()
    );
}

#[test]
#[ignore = "Uses the specified local FFmpeg binary and isolated synthetic AV, no capture devices"]
fn synthetic_static_video_protects_a_100ms_beep_and_rejects_missing_audio() {
    let ffmpeg = std::env::var_os("HIGHLIGHTER_TEST_FFMPEG").expect("set HIGHLIGHTER_TEST_FFMPEG");
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!(
            ".tmp-quiet-still-test-{}-{}",
            std::process::id(),
            now_ms()
        ));
    fs::create_dir(&root).unwrap();
    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            for f in ["cue.mp4", "no-sound.mp4"] {
                let _ = fs::remove_file(self.0.join(f));
            }
            let _ = fs::remove_dir(&self.0);
        }
    }
    let _dir = Temp(root.clone());
    for audio in [true, false] {
        let target = root.join(if audio { "cue.mp4" } else { "no-sound.mp4" });
        let mut command = Command::new(&ffmpeg);
        command.args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "color=c=blue:s=96x64:r=12:d=8",
        ]);
        if audio {
            command.args([
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=1000:duration=0.1,adelay=3000:all=1,apad=whole_dur=8",
                "-c:a",
                "aac",
            ]);
        }
        let done = command
            .args(["-c:v", "mpeg4", "-t", "8"])
            .arg(&target)
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .unwrap();
        assert!(done.success());
        let result = suggest_quiet_stills(
            target.to_str().unwrap(),
            &input(8000),
            &AtomicBool::new(false),
        );
        if audio {
            let result = result.unwrap();
            eprintln!("Measured suggestions {:?}", result.spans);
            assert_eq!(result.spans.len(), 2);
            assert!(result.spans[0].end_ms < 3000 && result.spans[1].start_ms > 3100);
        } else {
            assert!(result.is_err());
        }
    }
}
