//! Synthetic recording, preview PCM and export. No capture or playback devices.
use super::*;

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(cmd: &mut Command) -> Vec<u8> {
    let result = cmd.creation_flags(CREATE_NO_WINDOW).output().unwrap();
    assert!(
        result.status.success(),
        "{cmd:?}\n{}",
        String::from_utf8_lossy(&result.stderr)
    );
    result.stdout
}

fn check_tones(cmd: &mut Command, gains: [f64; 2]) {
    let pcm = run(cmd.args([
        "-vn", "-ac", "1", "-ar", "48000", "-t", "0.8", "-f", "s16le", "pipe:1",
    ]));
    // Half a second away from codec boundaries contains whole cycles of both tones.
    let window = pcm.chunks_exact(2).skip(6_000).take(24_000);
    assert_eq!(window.len(), 24_000);
    for (hz, gain) in [440., 1000.].into_iter().zip(gains) {
        let (mut re, mut im) = (0.0_f64, 0.0_f64);
        for (i, bytes) in window.clone().enumerate() {
            let sample = f64::from(i16::from_le_bytes([bytes[0], bytes[1]]));
            let (sin, cos) = (std::f64::consts::TAU * hz * i as f64 / 48_000.).sin_cos();
            re += sample * cos;
            im += sample * sin;
        }
        // FFmpeg sine peaks at 1/8 full scale, attenuated by sqrt(2) for stereo.
        let amplitude = 2. * re.hypot(im) / (24_000. * 32768.);
        let expected = gain / (8. * std::f64::consts::SQRT_2);
        assert!(
            (amplitude - expected).abs() < 0.001 + expected * 0.1,
            "{cmd:?}: {hz} Hz amplitude {amplitude}, expected {expected}"
        );
    }
}

fn export(source: &Path, mix: &ExportAudio, format: &str) -> Result<PathBuf, &'static str> {
    let edit = EditData {
        clips: Some(vec![Clip {
            start: 100,
            end: 900,
        }]),
        trim_start_ms: 100,
        trim_end_ms: 900,
        options: ExportOptions {
            format: format.into(),
            ..Default::default()
        },
        mute: mix.mute,
        volume_percent: mix.volume_percent,
        system_mute: mix.system_mute,
        system_volume_percent: mix.system_volume_percent,
        microphone_mute: mix.microphone_mute,
        microphone_volume_percent: mix.microphone_volume_percent,
        annotations: Vec::new(),
    };
    export_project(
        source.to_str().unwrap(),
        1000,
        &edit,
        (64, 64),
        mix,
        Arc::default(),
        Arc::default(),
    )
}

#[test]
#[ignore = "set HIGHLIGHTER_TEST_FFMPEG to an FFmpeg executable with libx264, AAC and GIF"]
fn ffmpeg_audio_selection() {
    let ffmpeg = PathBuf::from(std::env::var_os("HIGHLIGHTER_TEST_FFMPEG").unwrap());
    assert!(ffmpeg.is_absolute() && ffmpeg.is_file());
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .join(format!(".tmp-audio-{}", unique_id(&[])));
    fs::create_dir(&dir).unwrap();
    let _scratch = Scratch(dir.clone());
    let command = || {
        let mut cmd = Command::new(&ffmpeg);
        cmd.args(["-nostdin", "-loglevel", "error", "-n"]);
        cmd
    };
    let video = dir.join("silent.mp4");
    run(command()
        .args([
            "-f",
            "lavfi",
            "-i",
            "color=s=64x64:r=30:d=1",
            "-c:v",
            "libx264",
        ])
        .arg(&video));
    let track = |source, hz| {
        let path = dir.join(format!("{hz}.wav"));
        run(command()
            .args(["-f", "lavfi", "-i"])
            .arg(format!("sine=frequency={hz}:sample_rate=48000:duration=1"))
            .args(["-ac", "2", "-c:a", "pcm_s16le", "-bitexact"])
            .arg(&path));
        audio::MixTrack {
            path,
            source,
            gain: 100,
        }
    };
    let tracks = [
        track(audio::Source::System, 440),
        track(audio::Source::Microphone, 1000),
    ];
    let original = dir.join("original.mp4");
    assert!(audio::mux(&ffmpeg, &video, &tracks, &original));
    let before = fs::read(&original).unwrap();
    check_tones(command().arg("-i").arg(&original), [1., 1.]);

    let check = |source: &Path, mix: &ExportAudio, gains| {
        // Use the player's actual input selection and graph, decoding to a pipe instead of WASAPI.
        let mut preview = command();
        preview.args(["-ss", "0.1", "-i"]).arg(source);
        let inputs = mix.inputs(&mut preview, 100).unwrap();
        let output = export(source, mix, "mp4").unwrap();
        if gains == [0., 0.] {
            assert!(inputs.is_empty());
            let (duration, streams) = probe_media(Some(&ffmpeg), &output);
            assert!(duration == 800 && streams.is_empty());
        } else {
            preview
                .arg("-filter_complex")
                .arg(audio_mix_filter(&inputs))
                .args(["-map", "[aout]"]);
            check_tones(&mut preview, gains);
            check_tones(command().arg("-i").arg(output), gains);
        }
    };
    let mut mix = ExportAudio {
        expected_tracks: 3,
        mixed_audio: true,
        allow_original: false,
        mute: false,
        volume_percent: 100,
        system_track: tracks[0].path.to_str().unwrap().into(),
        microphone_track: tracks[1].path.to_str().unwrap().into(),
        system_mute: false,
        system_volume_percent: 100,
        microphone_mute: false,
        microphone_volume_percent: 100,
    };
    check(&original, &mix, [1., 1.]);
    let single = dir.join("system.mp4");
    assert!(audio::mux(&ffmpeg, &video, &tracks[..1], &single));
    check(
        &single,
        &ExportAudio {
            expected_tracks: 1,
            microphone_track: String::new(),
            ..mix.clone()
        },
        [1., 0.],
    );

    // A conflicting file blocks only the mic. The original mix must remain audible.
    let stored = dir.join("stored");
    fs::create_dir(&stored).unwrap();
    let conflict = stored.join("mic.wav");
    fs::write(&conflict, b"foreign").unwrap();
    let sources = tracks.each_ref().map(|t| Some(t.path.clone()));
    let sizes = tracks.each_ref().map(|t| t.path.metadata().unwrap().len());
    let pending = tracks::retain(Some(&stored), &sources, sizes);
    assert!(pending.errors[0].is_none() && pending.errors[1].is_some());
    assert_eq!(pending.pending_bytes, sizes[1]);
    assert_eq!(fs::read(&conflict).unwrap(), b"foreign");
    [mix.system_track, mix.microphone_track] = pending.paths;
    check(&original, &mix, [1., 1.]);
    mix.microphone_mute = true;
    assert_eq!(mix.inputs(&mut command(), 100), Err(tracks::CONFIRM));
    assert_eq!(export(&original, &mix, "mp4"), Err(tracks::CONFIRM));
    let gif = export(&original, &mix, "gif").unwrap();
    let (duration, streams) = probe_media(Some(&ffmpeg), &gif);
    assert!(duration > 0 && streams.is_empty());
    mix.allow_original = true;
    check(&original, &mix, [1., 1.]);
    mix.mute = true;
    check(&original, &mix, [0., 0.]);
    mix.mute = false;
    mix.allow_original = false;

    fs::remove_file(&conflict).unwrap();
    let retained = tracks::retain(Some(&stored), &sources, sizes);
    assert!(!retained.incomplete());
    [mix.system_track, mix.microphone_track] = retained.paths;
    mix.system_volume_percent = 50;
    check(&original, &mix, [0.5, 0.]);
    mix.microphone_mute = false;
    mix.system_mute = true;
    check(&original, &mix, [0., 1.]);
    mix.system_mute = false;
    mix.system_volume_percent = 100;
    fs::remove_file(&mix.microphone_track).unwrap();
    check(&original, &mix, [1., 1.]); // Lost since the editor opened.

    mix.expected_tracks = 0;
    mix.mixed_audio = false;
    mix.system_track.clear();
    mix.microphone_track.clear();
    check(&video, &mix, [0., 0.]);
    let webm = export(&video, &mix, "webm").unwrap();
    let (duration, streams) = probe_media(Some(&ffmpeg), &webm);
    assert!(duration > 0 && streams.is_empty());
    assert_eq!(fs::read(&original).unwrap(), before);
}
