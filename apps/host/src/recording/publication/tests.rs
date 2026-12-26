use super::*;

struct Fixture {
    dir: PathBuf,
    session: PathBuf,
    index: PathBuf,
}

impl Fixture {
    fn new(live: bool) -> Self {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap()
            .join(format!(".tmp-publication-{}", projects::unique_id(&[])));
        fs::create_dir(&dir).unwrap();
        let session = dir
            .join(if live {
                RECORDING_TMP_DIR
            } else {
                RECOVERY_DIR
            })
            .join("录屏-20261219-120000");
        fs::create_dir_all(&session).unwrap();
        let index = dir.join("test-projects.json");
        Self {
            dir,
            session,
            index,
        }
    }

    fn retry(&self) -> Result<(), Issue> {
        resume_with(&self.session, &self.dir, Some(&self.dir), |t, s, o, r| {
            projects::register_at(&self.index, t, s, o, r)
        })
    }

    fn projects(&self) -> Vec<Project> {
        projects::read_test_projects(&self.index)
    }

    fn sealed(&self) -> Ticket {
        fs::write(self.session.join(VIDEO_PART_NAME), b"original").unwrap();
        let mut ticket = Ticket::resume(&self.session, &self.dir).unwrap();
        let file = ticket.staged(&self.session);
        fs::write(&file, b"result").unwrap();
        ticket.ready = Some(stamp(&file).unwrap());
        ticket.save(&self.session, true).unwrap();
        ticket
    }

    fn pending(&self) -> usize {
        pending_sessions_in(self.session.parent().unwrap()).len()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let base = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        assert_eq!(self.dir.parent(), Some(base.as_path()));
        assert!(
            self.dir
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with(".tmp-publication-rec-")
        );
        fs::remove_dir_all(&self.dir).unwrap();
    }
}

#[test]
fn crash_before_or_after_publish_lock_index_and_marker_failures_are_retryable() {
    let f = Fixture::new(false);
    fs::write(f.session.join("markers-v1.json"), b"[120,315,510]").unwrap();
    let ticket = f.sealed();
    assert_eq!(ticket.markers_ms, [120, 315, 510]);
    let dest = f.dir.join(&ticket.destination);
    // Simulate a restart after sealing, then a busy project store immediately
    // after moving the file. The source is intentionally not valid FFmpeg input.
    assert_eq!(f.pending(), 1);
    assert_eq!(
        resume_with(&f.session, &f.dir, Some(&f.dir), |_, _, _, _| Err(
            "项目锁占用"
        )),
        Err(Issue::Pending)
    );
    assert_eq!(stamp(&dest).unwrap(), ticket.ready.unwrap());
    assert_eq!(f.pending(), 1);
    fs::write(&f.index, b"unreadable index").unwrap();
    assert_eq!(f.retry(), Err(Issue::Pending));
    assert_eq!(fs::read(&f.index).unwrap(), b"unreadable index");

    // A history listing between attempts may have already created a legacy row.
    let old = Project {
        id: "old".into(),
        status: "interrupted".into(),
        source_path: f.session.to_string_lossy().into_owned(),
        tracks: tracks_from_mask(3),
        ..Default::default()
    };
    let found = Project {
        id: "legacy".into(),
        status: "legacy".into(),
        path: dest.to_string_lossy().into_owned(),
        ..Default::default()
    };
    fs::write(
        &f.index,
        serde_json::to_vec(&serde_json::json!({"projects": [old, found]})).unwrap(),
    )
    .unwrap();
    let marker = f.session.join(RECOVERED_MARKER);
    fs::create_dir(&marker).unwrap();
    assert_eq!(f.retry(), Err(Issue::Pending));
    assert_eq!(f.pending(), 1);
    let mut projects = f.projects();
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].id, "old");
    assert!(projects[0].tracks.is_empty());
    projects[0].name = "重命名".into();
    fs::write(
        &f.index,
        serde_json::to_vec(&serde_json::json!({"projects": projects})).unwrap(),
    )
    .unwrap();
    fs::remove_dir(&marker).unwrap();
    for _ in 0..2 {
        assert_eq!(f.retry(), Ok(()));
    }
    assert_eq!(f.pending(), 0);
    let saved = f.projects();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].name, "重命名");
    assert_eq!(saved[0].markers_ms, [120, 315, 510]);
    assert_eq!(saved[0].edits.len(), 1);
    assert_eq!(saved[0].edits[0].kind, "recovered");
    assert_eq!(stamp(&dest).unwrap(), ticket.ready.unwrap());
    assert_eq!(fs::read(ticket.video(&f.session)).unwrap(), b"original");
    assert!(!f.dir.join("录屏-20261219-120000-recovered-2.mp4").exists());
}

#[test]
fn unrelated_targets_and_replaced_sources_survive_retries() {
    let f = Fixture::new(false);
    let ticket = f.sealed();
    let dest = f.dir.join(&ticket.destination);
    fs::write(&dest, b"other!").unwrap();
    assert_eq!(f.retry(), Err(Issue::Conflict));
    assert_eq!(fs::read(&dest).unwrap(), b"other!");
    assert!(ticket.staged(&f.session).exists());
    fs::remove_file(&dest).unwrap();
    let published = ticket.publish(&f.session, &f.dir);
    assert_eq!(
        published,
        Ok(dest.clone()),
        "sealed {:?} actual {:?}",
        ticket.ready,
        stamp(&dest)
    );
    fs::rename(&dest, f.dir.join("saved.mp4")).unwrap();
    fs::write(&dest, b"result").unwrap(); // same size and content, different file identity
    assert_eq!(f.retry(), Err(Issue::Conflict));
    assert_eq!(fs::read(&dest).unwrap(), b"result");
    assert!(!f.index.exists());
    let f = Fixture::new(false);
    let ticket = f.sealed();
    fs::write(ticket.video(&f.session), b"different source").unwrap();
    assert_eq!(f.retry(), Err(Issue::Conflict));
    assert!(!f.dir.join(&ticket.destination).exists());
    assert_eq!(f.pending(), 1);
}

#[test]
fn live_track_failure_keeps_source_then_retries_without_publishing_again() {
    let f = Fixture::new(true);
    let video = f.session.join(VIDEO_PART_NAME);
    fs::write(&video, b"video").unwrap();
    let wav = b"RIFF(\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\xbb\0\0\0\x77\x01\0\x02\0\x10\0data\x04\0\0\0\x01\0\x02\0";
    for name in tracks::RAW {
        fs::write(f.session.join(name), wav).unwrap();
    }
    let output = f.dir.join("录屏-20261219-120000.mp4");
    let mut ticket = Ticket::new(&f.session, &output, 3, false).unwrap();
    ticket.mixed = 3;
    ticket.duration_ms = 451;
    ticket.markers_ms = vec![0, 215, 450];
    ticket.ready = Some(ticket.video);
    ticket.save(&f.session, false).unwrap();
    let store = f.dir.join("RecordingTracks").join(&ticket.id);
    fs::create_dir_all(&store).unwrap();
    let blocked = store.join("mic.wav");
    fs::write(&blocked, b"foreign").unwrap();
    assert_eq!(f.retry(), Err(Issue::Pending));
    let keep = stamp(&store.join("system.wav")).unwrap();
    assert_eq!(fs::read(&blocked).unwrap(), b"foreign");
    let old = f.projects().pop().unwrap();
    assert_eq!(old.captured_tracks, Some(3));
    assert_eq!(old.expected_tracks(), 3);
    assert_eq!(old.pending_track_bytes, wav.len() as u64);
    assert!(old.track_errors.unwrap()[1].is_some());
    assert_eq!(fs::read(f.session.join(tracks::RAW[1])).unwrap(), wav);
    assert_eq!(f.pending(), 1); // raw video already moved, receipt is the only evidence
    fs::remove_file(blocked).unwrap();
    fs::write(f.session.join("unrelated"), b"untouched").unwrap();
    f.retry().unwrap();
    assert_eq!(f.pending(), 0);
    assert_eq!(fs::read(f.session.join("unrelated")).unwrap(), b"untouched");
    let projects = f.projects();
    assert_eq!(projects.len(), 1);
    let p = &projects[0];
    assert_eq!(p.id, old.id);
    assert_eq!(p.markers_ms, [0, 215, 450]);
    assert_eq!(stamp(Path::new(&p.system_track)).unwrap(), keep);
    assert_eq!(fs::read(&p.microphone_track).unwrap(), wav);
    assert_eq!(p.pending_track_bytes, 0);
    assert!(p.track_warning.is_empty());
    assert_eq!(fs::read(&output).unwrap(), b"video");
}

#[test]
fn application_track_identity_survives_restart_without_a_window_name_or_process_id() {
    let f = Fixture::new(false);
    fs::write(
        f.session.join(META_NAME),
        b"mode=window\napplication_audio=true\n",
    )
    .unwrap();
    let wav = b"RIFF(\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\xbb\0\0\0\x77\x01\0\x02\0\x10\0data\x04\0\0\0\x01\0\x02\0";
    for name in tracks::RAW {
        fs::write(f.session.join(name), wav).unwrap();
    }
    let mut ticket = f.sealed();
    assert!(ticket.application);
    ticket.mixed = 3;
    ticket.save(&f.session, true).unwrap();
    f.retry().unwrap();
    let project = f.projects().pop().unwrap();
    assert_eq!(project.tracks, ["application", "microphone"]);
    assert_eq!(project.expected_tracks(), 3);
    assert!(project.split_available());
    assert_eq!(f.pending(), 0);
}

#[test]
fn completed_legacy_sessions_are_skipped_and_corrupt_receipts_not_replaced() {
    let f = Fixture::new(false);
    fs::write(f.session.join(LEGACY_VIDEO_PART_NAME), b"video").unwrap();
    fs::write(f.session.join(RECOVERED_MARKER), b"old").unwrap();
    assert_eq!(f.pending(), 0);
    f.retry().unwrap();
    assert!(!f.index.exists());
    fs::remove_file(f.session.join(RECOVERED_MARKER)).unwrap();
    fs::write(f.session.join(RECEIPT), b"invalid").unwrap();
    assert_eq!(f.retry(), Err(Issue::Conflict));
    assert_eq!(fs::read(f.session.join(RECEIPT)).unwrap(), b"invalid");
    assert_eq!(f.pending(), 1);
}

fn silent_fixture(f: &Fixture, webm: bool) -> (PathBuf, &'static str) {
    let ffmpeg = std::env::var_os("HIGHLIGHTER_TEST_FFMPEG").unwrap();
    let (name, ext, codec) = if webm {
        (LEGACY_VIDEO_PART_NAME, "webm", "libvpx")
    } else {
        (VIDEO_PART_NAME, "mp4", "libx264")
    };
    let raw = f.session.join(name);
    assert!(
        Command::new(ffmpeg)
            .args([
                "-loglevel",
                "error",
                "-nostdin",
                "-f",
                "lavfi",
                "-i",
                "color=size=64x64:rate=10:duration=1",
                "-c:v",
                codec,
                "-f",
                ext
            ])
            .arg(&raw)
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .unwrap()
            .success()
    );
    (raw, ext)
}

#[test]
#[ignore = "requires explicit HIGHLIGHTER_TEST_FFMPEG with libx264 and libvpx"]
fn silent_recovery_keeps_markers_and_reprobes_a_shorter_recording() {
    for webm in [false, true] {
        let f = Fixture::new(false);
        let (raw, ext) = silent_fixture(&f, webm);
        let original = fs::read(&raw).unwrap();
        let journal = f.session.join("markers-v1.json");
        fs::write(&journal, b"[0,400,800,1000,2400]").unwrap();
        f.retry().unwrap();
        f.retry().unwrap();
        let saved = f.projects();
        assert_eq!(saved.len(), 1);
        let p = &saved[0];
        assert_eq!(p.duration_ms, 0);
        assert_eq!(p.markers_ms, [0, 400, 800, 1000, 2400]);
        assert_eq!(p.edits.len(), 1);
        assert!(p.path.ends_with(ext));
        let (actual, tracks) = projects::media_info(&p.path).unwrap();
        assert_eq!(actual, 1000);
        assert!(tracks.is_empty());
        let mut playable = p.markers_ms.clone();
        markers::bound(&mut playable, actual);
        assert_eq!(playable, [0, 400, 800]);
        let png = projects::pin_frame_png(&p.path, playable[2]).unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(fs::read(raw).unwrap(), original);
        assert_eq!(fs::read(journal).unwrap(), b"[0,400,800,1000,2400]");
        assert_eq!(f.pending(), 0);
    }
}

#[test]
#[ignore = "requires explicit HIGHLIGHTER_TEST_FFMPEG"]
fn ffmpeg_recovery_repairs_wav_without_changing_sources_and_resumes_legacy_webm() {
    let ffmpeg = std::env::var_os("HIGHLIGHTER_TEST_FFMPEG").unwrap();
    for webm in [false, true] {
        let f = Fixture::new(false);
        let (raw, ext) = silent_fixture(&f, webm);
        let original = fs::read(&raw).unwrap();
        let audio = f.session.join(tracks::RAW[0]);
        assert!(
            Command::new(&ffmpeg)
                .args([
                    "-loglevel",
                    "error",
                    "-nostdin",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=440:duration=1",
                    "-bitexact"
                ])
                .arg(&audio)
                .creation_flags(CREATE_NO_WINDOW)
                .status()
                .unwrap()
                .success()
        );
        let mut torn = fs::read(&audio).unwrap();
        torn[4..8].fill(0);
        torn[40..44].fill(0);
        fs::write(&audio, &torn).unwrap();
        let start = Ticket::resume(&f.session, &f.dir).unwrap();
        let partial = start.staged(&f.session);
        fs::write(&partial, b"interrupted before seal").unwrap();
        f.retry().unwrap();
        f.retry().unwrap();
        let projects = f.projects();
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].edits.len(), 1);
        assert_eq!(projects[0].expected_tracks(), 1);
        assert!(projects[0].path.ends_with(ext));
        assert!(tracks::valid_wav(Path::new(&projects[0].system_track)).is_ok());
        assert_eq!(fs::read(audio).unwrap(), torn);
        assert_eq!(fs::read(raw).unwrap(), original);
        assert_eq!(fs::read(partial).unwrap(), b"interrupted before seal");
        assert_eq!(f.pending(), 0);
    }
}

#[test]
fn project_limit_preserves_published_video_until_a_slot_is_available() {
    let f = Fixture::new(false);
    let ticket = f.sealed();
    let mut projects: Vec<_> = (0..1000)
        .map(|i| Project {
            id: format!("old-{i}"),
            name: format!("sample{i}"),
            path: format!("sample{i}.mp4"),
            ..Default::default()
        })
        .collect();
    let bytes = serde_json::to_vec(&serde_json::json!({"projects":projects})).unwrap();
    fs::write(&f.index, &bytes).unwrap();
    assert_eq!(f.retry(), Err(Issue::Pending));
    assert_eq!(fs::read(&f.index).unwrap(), bytes);
    let output = f.dir.join(&ticket.destination);
    assert_eq!(published_output(&f.session, &f.dir), Some(output.clone()));
    assert_eq!(stamp(&output).unwrap(), ticket.ready.unwrap());
    assert_eq!(f.pending(), 1);
    // Model an explicit archival freeing one slot.
    projects.pop();
    fs::write(
        &f.index,
        serde_json::to_vec(&serde_json::json!({"projects":projects})).unwrap(),
    )
    .unwrap();
    f.retry().unwrap();
    f.retry().unwrap();
    assert_eq!(f.pending(), 0);
    assert_eq!(f.projects().len(), 1000);
    assert_eq!(
        f.projects()
            .iter()
            .filter(|p| p.session_id == ticket.id)
            .count(),
        1
    );
    assert_eq!(stamp(&output).unwrap(), ticket.ready.unwrap());
}
