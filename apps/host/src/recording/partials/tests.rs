use super::*;

const NAME: &str = "录屏-20261226-100000";
const HEADER: &[u8] =
    b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\xbb\0\0\0\x77\x01\0\x02\0\x10\0data\0\0\0\0";

struct Case(PathBuf);

impl Case {
    fn new() -> Self {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap()
            .join(format!(".tmp-partials-{}", projects::unique_id(&[])));
        fs::create_dir(&dir).unwrap();
        let this = Self(dir);
        fs::create_dir_all(this.session()).unwrap();
        this
    }

    fn session(&self) -> PathBuf {
        self.0.join(RECORDING_TMP_DIR).join(NAME)
    }

    fn spool(&self, source: Source, bytes: usize, finished: bool) -> Input {
        let mut capture = Input::start(&self.session(), source).unwrap();
        let mut wav = HEADER.to_vec();
        if finished {
            wav[4..8].copy_from_slice(&(36 + bytes as u32).to_le_bytes());
            wav[40..44].copy_from_slice(&(bytes as u32).to_le_bytes());
        }
        capture.file.write_all(&wav).unwrap();
        capture.file.write_all(&vec![0x30; bytes]).unwrap();
        capture.file.flush().unwrap();
        capture
    }

    fn dest(&self) -> PathBuf {
        self.0
            .join(PARTS)
            .join(format!("{NAME}-partial-mic-1000ms.wav"))
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        assert_eq!(self.0.parent(), Some(root.as_path()));
        assert!(
            self.0
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(".tmp-partials-rec-")
        );
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn worker_failure_is_visible_before_finalization_and_preserves_ten_seconds_of_pcm() {
    let case = Case::new();
    let session = case.session();
    let status = Mutex::new(Status {
        phase: PHASE_PAUSED,
        audio_tracks: 3,
        ..Default::default()
    });
    let mut fault = None;
    let mix = inputs::capture_one(&session, Source::Microphone, 100, &status, |file| {
        file.write_all(HEADER).unwrap();
        file.write_all(&vec![0; 960_000]).unwrap();
        fault = Some(Instant::now());
        Err("simulated device loss".into())
    });
    assert!(mix.is_none());
    let status = status.into_inner().unwrap();
    assert_eq!(status.input_warning(), Some("麦克风采集中断"));
    assert_eq!((status.audio_tracks, status.phase), (1, PHASE_PAUSED));
    assert!(fault.unwrap().elapsed() < Duration::from_secs(1));
    assert!(!session.join(tracks::RAW[1]).exists());
    assert_eq!(rescue(&session).saved, 2);
    let path = case
        .0
        .join(PARTS)
        .join(format!("{NAME}-partial-mic-10000ms.wav"));
    assert_eq!(
        tracks::inspect_wav(&path, false).unwrap().duration_ms,
        10_000
    );
}

#[test]
fn paused_application_exit_keeps_only_the_independent_mic_and_recovers_a_labelled_copy() {
    let case = Case::new();
    let session = case.session();
    let status = Mutex::new(Status {
        phase: PHASE_PAUSED,
        application_audio: true,
        audio_tracks: 3,
        ..Default::default()
    });
    let app = inputs::capture_one(&session, Source::Application, 100, &status, |file| {
        file.write_all(HEADER).unwrap();
        file.write_all(&vec![0x22; 96_000]).unwrap();
        Err("simulated root process exit".into())
    });
    assert!(app.is_none());
    let status = status.into_inner().unwrap();
    assert_eq!(status.input_warning(), Some("应用声音中断，未改录系统声音"));
    assert_eq!((status.audio_tracks, status.phase), (2, PHASE_PAUSED));
    assert_eq!(unpack(pack(&status)), status);
    assert_eq!(
        case.spool(Source::Microphone, 96_000, true)
            .complete()
            .unwrap(),
        session.join(tracks::RAW[1])
    );
    assert!(!session.join(tracks::RAW[0]).exists());
    assert_eq!(rescue(&session).saved, AUDIO_TRACK_SYSTEM);
    let output = case
        .0
        .join(PARTS)
        .join(format!("{NAME}-partial-application-1000ms.wav"));
    assert_eq!(
        tracks::inspect_wav(&output, false).unwrap().duration_ms,
        1000
    );
    assert_eq!(rescue(&session), Report::default());
    assert_eq!(fs::read_dir(case.0.join(PARTS)).unwrap().count(), 1);
}

#[test]
fn source_unavailable_at_startup_reports_failure_without_publishing_empty_audio() {
    let case = Case::new();
    let session = case.session();
    let status = Mutex::new(Status {
        phase: PHASE_RECORDING,
        ..Default::default()
    });
    assert!(
        inputs::capture_one(&session, Source::System, 100, &status, |_| Err(
            "offline".into()
        ))
        .is_none()
    );
    assert_eq!(status.into_inner().unwrap().capture_failed, 1);
    assert_eq!(rescue(&session).rejected, 1);
    assert!(!pending(&session));
    assert!(!case.0.join(PARTS).exists());
    assert!(valid_session_name(&format!("{NAME}-1-3")));
    assert!(!valid_session_name(&format!("{NAME}-3/..")));
}

#[test]
fn disconnect_repairs_copy_once_while_normal_track_remains_mixable() {
    let case = Case::new();
    let session = case.session();
    let normal = case.spool(Source::System, 960_000, true);
    let interrupted = case.spool(Source::Microphone, 96_000, false);
    let success = thread::spawn(move || normal.complete())
        .join()
        .unwrap()
        .unwrap();
    thread::spawn(move || drop(interrupted)).join().unwrap();
    assert_eq!(success, session.join(tracks::RAW[0]));
    assert!(!session.join(tracks::RAW[1]).exists());
    let original = fs::read(session.join(SPOOL[1])).unwrap();
    let result = rescue(&session);
    assert_eq!(
        result,
        Report {
            saved: 2,
            ..Default::default()
        }
    );
    assert_eq!(fs::read(session.join(SPOOL[1])).unwrap(), original);
    let copy = fs::read(case.dest()).unwrap();
    assert_eq!(&copy[44..], &original[44..]);
    assert_eq!(
        tracks::inspect_wav(&case.dest(), false)
            .unwrap()
            .duration_ms,
        1000
    );
    assert_eq!(rescue(&session), Report::default());
    assert_eq!(fs::read_dir(case.0.join(PARTS)).unwrap().count(), 1);
    assert!(!pending(&session));
}

#[test]
fn empty_odd_or_inconsistent_audio_is_not_reported_as_playable() {
    for bytes in [0usize, 95_999, 96_000] {
        let case = Case::new();
        let session = case.session();
        drop(case.spool(Source::Microphone, bytes, false));
        let raw = session.join(SPOOL[1]);
        if bytes == 96_000 {
            let mut forged = fs::read(&raw).unwrap();
            forged[28..32].copy_from_slice(&1u32.to_le_bytes());
            fs::write(&raw, forged).unwrap();
        }
        let before = fs::read(&raw).unwrap();
        assert!(recovery::prepare_recoverable_wav(&session, &raw).is_none());
        assert_eq!(
            rescue(&session),
            Report {
                rejected: 2,
                ..Default::default()
            }
        );
        assert_eq!(fs::read(&raw).unwrap(), before);
        assert!(!case.dest().exists());
        assert!(!pending(&session));
    }
}

#[test]
fn replacement_and_output_collision_are_not_treated_as_our_take() {
    let case = Case::new();
    let session = case.session();
    drop(case.spool(Source::Microphone, 96_000, false));
    let raw = session.join(SPOOL[1]);
    fs::rename(&raw, session.join("first.wav")).unwrap();
    fs::copy(session.join("first.wav"), &raw).unwrap();
    assert_eq!(rescue(&session).pending, 2);
    assert!(!case.dest().exists());
    fs::remove_file(&raw).unwrap();
    fs::rename(session.join("first.wav"), &raw).unwrap();
    fs::create_dir(case.0.join(PARTS)).unwrap();
    fs::write(case.dest(), "unrelated").unwrap();
    assert_eq!(rescue(&session).pending, 2);
    assert_eq!(fs::read(case.dest()).unwrap(), b"unrelated");
    assert!(pending(&session));
    fs::remove_file(case.dest()).unwrap();
    assert_eq!(rescue(&session).saved, 2);
}

#[test]
fn saved_video_is_not_republished_when_fragment_is_retried() {
    let case = Case::new();
    let session = case.session();
    drop(case.spool(Source::Microphone, 96_000, false));
    fs::write(session.join(RECOVERED_MARKER), b"done").unwrap();
    fs::write(case.0.join(PARTS), b"occupied").unwrap();
    let pending = || pending_sessions_in(&case.0.join(RECORDING_TMP_DIR));
    assert_eq!(pending(), [session.clone()]);
    let result = recovery::recover_sessions(pending(), &case.0);
    assert_eq!(result, RECOVERY_DONE | (1 << 56));
    fs::remove_file(case.0.join(PARTS)).unwrap();
    assert_eq!(
        recovery::recover_sessions(pending(), &case.0),
        RECOVERY_DONE | (1 << 40)
    );
    assert!(pending().is_empty());
    assert!(case.dest().is_file());
}

#[test]
fn explicit_discard_has_no_recoverable_take() {
    let case = Case::new();
    drop(case.spool(Source::Microphone, 96_000, false));
    let session = case.session();
    assert!(pending(&session));
    discard_session(&session);
    assert!(!pending(&session));
    assert!(!session.exists());
    assert!(!case.dest().exists());
}
