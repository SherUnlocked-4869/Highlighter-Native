use super::*;

fn request() -> ExportAudio {
    ExportAudio {
        expected_tracks: BOTH,
        mixed_audio: true,
        allow_original: false,
        mute: false,
        volume_percent: 100,
        system_mute: false,
        system_volume_percent: 100,
        microphone_mute: false,
        microphone_volume_percent: 100,
        system_track: String::new(),
        microphone_track: String::new(),
    }
}

#[test]
fn never_override_mute_or_gain_on_missing_stems() {
    let mut mix = request();
    assert_eq!(mix.route(), AudioRoute::Fallback);
    mix.microphone_mute = true;
    assert_eq!(mix.route(), AudioRoute::Confirm);
    mix.allow_original = true;
    assert_eq!(mix.route(), AudioRoute::Fallback);
    mix.system_mute = true;
    assert_eq!(mix.route(), AudioRoute::Silent);
    mix = request();
    mix.system_volume_percent = 125;
    assert_eq!(mix.route(), AudioRoute::Confirm);
    mix.mixed_audio = false;
    assert_eq!(mix.route(), AudioRoute::Silent);
    mix = request();
    mix.expected_tracks = AUDIO_TRACK_MIC;
    mix.microphone_mute = true;
    assert_eq!(mix.route(), AudioRoute::Silent);
    mix = request();
    mix.expected_tracks = 0;
    assert_eq!(mix.route(), AudioRoute::Original);
    mix.mute = true;
    assert_eq!(mix.route(), AudioRoute::Silent);
}

#[test]
fn legacy_projects_do_not_guess_from_a_lone_wav() {
    let mut p = Project {
        tracks: vec!["audio".to_string()],
        system_track: "system.wav".into(),
        ..Default::default()
    };
    assert_eq!(p.expected_tracks(), BOTH);
    p.tracks = tracks_from_mask(1);
    assert_eq!(p.expected_tracks(), AUDIO_TRACK_SYSTEM);
    p.tracks.clear();
    assert!(!p.has_mix());
    assert_eq!(p.expected_tracks(), 0);
}

#[test]
fn partial_copy_disk_full_or_denied_never_publishes_or_leaks_a_partial() {
    struct InterruptedCopy(io::ErrorKind);
    impl Read for InterruptedCopy {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(self.0.into())
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
        .join(format!(".tmp-native-tracks-{}", projects::unique_id(&[])));
    fs::create_dir(&root).unwrap();
    for kind in [io::ErrorKind::StorageFull, io::ErrorKind::PermissionDenied] {
        let mut input = b"RIFF".as_slice().chain(InterruptedCopy(kind));
        assert_eq!(
            copy_wav(&root.join("system.wav"), 48, &mut input)
                .unwrap_err()
                .kind(),
            kind
        );
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    }
    fs::remove_dir(root).unwrap();
}

#[test]
fn failed_copy_is_retryable_and_keeps_the_original() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
        .join(format!(".tmp-native-tracks-{}", projects::unique_id(&[])));
    fs::create_dir(&root).unwrap();
    let original = root.join("source.wav");
    let wav = b"RIFF(\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\xbb\0\0\0\x77\x01\0\x02\0\x10\0data\x04\0\0\0\x01\0\x02\0";
    fs::write(&original, wav).unwrap();
    let sources = [Some(original.clone()), None];
    let sizes = [wav.len() as u64, 0];
    let dir = root.join("tracks");
    fs::write(&dir, "not a directory").unwrap();
    let failed = retain(Some(&dir), &sources, sizes);
    assert!(failed.incomplete());
    assert_eq!(failed.pending_bytes, sizes[0]);
    assert_eq!(fs::read(&original).unwrap(), wav);
    fs::remove_file(&dir).unwrap();
    let saved = retain(Some(&dir), &sources, sizes);
    assert!(!saved.incomplete());
    assert_eq!(saved.pending_bytes, 0);
    let path = PathBuf::from(&saved.paths[0]);
    let mut mix = request();
    mix.expected_tracks = AUDIO_TRACK_SYSTEM;
    mix.system_track = saved.paths[0].clone();
    assert_eq!(mix.route(), AudioRoute::Split);
    assert_eq!(retain(Some(&dir), &sources, sizes).paths, saved.paths);
    let mut changed = *wav;
    changed[45] = 99;
    fs::write(&path, changed).unwrap();
    assert!(retain(Some(&dir), &sources, sizes).incomplete());
    assert_eq!(fs::read(&path).unwrap(), changed);
    fs::write(&path, &wav[..46]).unwrap();
    assert_eq!(mix.route(), AudioRoute::Fallback);
    assert!(retain(Some(&dir), &sources, sizes).incomplete());
    fs::remove_file(path).unwrap();
    assert_eq!(mix.route(), AudioRoute::Fallback);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    fs::remove_file(original).unwrap();
    fs::remove_dir(dir).unwrap();
    fs::remove_dir(root).unwrap();
}
