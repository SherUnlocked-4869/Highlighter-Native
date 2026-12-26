use super::*;

fn caps(needs: &Needs, audio: bool, extra_filters: &str) -> Result<(), &'static str> {
    needs.validate(|option| {
        Ok(match option {
            "-muxers" => " E mp4 h264\n E webm vp8\n E gif gif".to_owned(),
            "-encoders" => {
                let mut v =
                    " V..... libx264 video\n V..... libvpx video\n V..... gif video\n".to_owned();
                if audio {
                    v.push_str(" A..... aac audio\n A..... libvorbis audio");
                }
                v
            }
            "-filters" => format!("scale setsar {extra_filters}")
                .split_ascii_whitespace()
                .map(|name| format!(" ... {name} V->V\n"))
                .collect(),
            _ => unreachable!(),
        })
    })
}

fn clip(format: &str) -> Needs<'_> {
    Needs {
        format,
        video: "scale=2:2,setsar=1",
        text: false,
        tracks: 0,
        cuts: false,
    }
}

#[test]
fn silent_mp4_and_webm_do_not_require_audio_encoders_or_filters() {
    for format in ["mp4", "webm"] {
        let mut needs = clip(format);
        assert_eq!(caps(&needs, false, ""), Ok(()));
        needs.tracks = 1;
        let expected = if format == "mp4" { "aac" } else { "libvorbis" };
        assert!(caps(&needs, false, "").unwrap_err().contains(expected));
        assert_eq!(caps(&needs, true, ""), Err("FFmpeg 缺少音频处理滤镜"));
        let single = "aresample aformat volume alimiter";
        assert_eq!(caps(&needs, true, single), Ok(()));
        needs.tracks = 2;
        assert!(caps(&needs, true, single).is_err());
        assert_eq!(caps(&needs, true, &format!("{single} amix")), Ok(()));
    }
}

#[test]
fn zero_gain_still_needs_a_codec_and_does_not_bypass_missing_track_consent() {
    let mut mix = ExportAudio {
        expected_tracks: 0,
        mixed_audio: true,
        allow_original: false,
        mute: false,
        volume_percent: 0,
        system_mute: false,
        system_volume_percent: 100,
        microphone_mute: false,
        microphone_volume_percent: 100,
        system_track: String::new(),
        microphone_track: String::new(),
    };
    let inputs = |mix: &ExportAudio| mix.inputs(&mut Command::new("unused"), 0);
    let tracks = inputs(&mix).unwrap();
    assert_eq!(tracks, [(0, 0)]);
    assert!(
        caps(
            &Needs {
                tracks: tracks.len(),
                ..clip("mp4")
            },
            false,
            ""
        )
        .unwrap_err()
        .contains("aac")
    );
    mix.expected_tracks = 3;
    mix.microphone_volume_percent = 0;
    assert_eq!(inputs(&mix), Err(tracks::CONFIRM));
    mix.mute = true;
    assert!(inputs(&mix).unwrap().is_empty());
}

#[test]
fn container_and_optional_video_filters_match_requested_graph_only() {
    let mut needs = clip("mp4");
    assert_eq!(needs.validate(|_| Ok(" E webm".into())), Err(NO_FORMAT));
    assert_eq!(needs.validate(|_| Err(CANCELLED)), Err(CANCELLED));
    assert!(
        needs
            .validate(|name| Ok(if name == "-muxers" {
                " E mp4"
            } else {
                " V..... gif gif"
            }
            .into()))
            .unwrap_err()
            .contains("libx264")
    );
    needs.text = true;
    assert!(caps(&needs, false, "").unwrap_err().contains("drawtext"));
    needs.text = false;
    needs.video = "fps=30,zoompan=z=1,scale=2:2,setsar=1";
    assert!(caps(&needs, false, "fps").unwrap_err().contains("zoompan"));
    assert!(caps(&needs, false, "fps zoompan").is_ok());
    needs.cuts = true;
    assert!(caps(&needs, false, "fps zoompan").is_err());
    assert!(caps(&needs, false, "fps zoompan select setpts").is_ok());
    let gif = clip("gif");
    assert!(caps(&gif, false, "").is_err());
    assert!(caps(&gif, false, "split palettegen paletteuse").is_ok());
}

#[test]
fn output_errors_are_fixed_messages_even_with_paths_and_user_text_in_stderr() {
    for (raw, expected) in [
        ("No space left on device", FULL),
        ("Permission denied", WRITE),
        ("File already exists. Exiting.", CONFLICT),
        ("No such filter: xyz", NO_FILTER),
        ("Error opening input file", INPUT),
        ("invalid timestamp", "导出失败"),
    ] {
        let bytes = format!("X:/secret.mp4 text='private annotation' - {raw}");
        assert_eq!(cause(bytes.as_bytes()), expected);
    }
}

#[test]
fn cancellation_disk_full_and_conflict_clean_only_staged_output() {
    let parent = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let dir = parent.join(format!(".tmp-export-test-{}", unique_id(&[])));
    fs::create_dir(&dir).unwrap();
    let dest = dir.join("export.mp4");
    fs::write(&dest, b"existing").unwrap();
    for (ok, cancelled, stderr, expected) in [
        (true, true, "", CANCELLED),
        (false, false, "disk full", FULL),
        (true, false, "", CONFLICT),
    ] {
        let tmp = Staging::create(&dest, "mp4").unwrap();
        let owned = tmp.dir.clone();
        fs::write(&tmp.file, b"partial").unwrap();
        assert_eq!(
            tmp.finish(&dest, ok, cancelled, stderr.as_bytes()),
            Err(expected)
        );
        assert_eq!(fs::read(&dest).unwrap(), b"existing");
        assert!(!owned.exists());
    }
    fs::remove_file(dest).unwrap();
    fs::remove_dir(dir).unwrap();
}
