use super::*;

#[test]
fn an_exited_root_or_invalid_handle_stays_dead_even_with_a_child_or_reused_pid() {
    use windows_sys::Win32::Foundation::{WAIT_FAILED, WAIT_OBJECT_0};
    assert!(same_root(40, Some(40), WAIT_TIMEOUT));
    assert!(!same_root(40, Some(40), WAIT_OBJECT_0));
    assert!(!same_root(40, Some(41), WAIT_OBJECT_0));
    assert!(!same_root(40, Some(40), WAIT_FAILED));
    assert!(!same_root(40, Some(41), WAIT_TIMEOUT));
    assert!(!same_root(40, None, WAIT_TIMEOUT));
}

fn selected() -> (WindowInfo, RecordingSettings) {
    let window = WindowInfo {
        handle: 220,
        pid: 125,
        created: Some(123456),
        class: "synthetic".into(),
        title: "private title".into(),
        app: "synthetic app".into(),
        width: 800,
        height: 480,
    };
    let settings = RecordingSettings {
        audio_window_only: true,
        ..Default::default()
    };
    (window, settings)
}

#[test]
fn pid_reuse_window_replacement_and_microphone_change_revoke_consent() {
    let (window, mut settings) = selected();
    let intent = request::Intent::new(&window, &settings).unwrap();
    let mut target = WindowTarget {
        hwnd: window.handle,
        pid: window.pid,
        class: window.class.clone(),
        application: None,
    };
    assert!(intent.matches(&target, window.created, &settings));
    assert!(!intent.matches(&target, None, &settings));
    assert!(!intent.matches(&target, Some(123457), &settings));
    target.pid += 1;
    assert!(!intent.matches(&target, window.created, &settings));
    target.pid -= 1;
    target.hwnd += 1;
    assert!(!intent.matches(&target, window.created, &settings));
    target.hwnd -= 1;
    target.class = "different".into();
    assert!(!intent.matches(&target, window.created, &settings));
    target.class = window.class.clone();
    settings.audio_microphone = true;
    assert!(!intent.matches(&target, window.created, &settings));
    let intent = request::Intent::new(&window, &settings).unwrap();
    settings.audio_microphone_device_id = "another synthetic microphone".into();
    assert!(!intent.matches(&target, window.created, &settings));
    settings.audio_window_only = false;
    assert!(!intent.matches(&target, window.created, &settings));
}

#[test]
fn only_a_live_request_can_supply_an_application_identity() {
    let (window, settings) = selected();
    let intent = request::Intent::new(&window, &settings).unwrap();
    let ticket = RecordingRequest::publish(&intent).unwrap();
    let cmd = ticket.command();
    let payload = (cmd >> 8) as isize;
    assert_eq!(cmd & 0xff, crate::home::RECORD_START_WINDOW);
    assert!(request::scoped(payload));
    assert_eq!(request::read(payload), Some(intent));
    drop(ticket);
    assert!(request::read(payload).is_none());
    assert_eq!(
        resolve(payload, &RecordingSettings::default()).unwrap_err(),
        ERROR_AUDIO_REQUEST
    );
    assert_eq!(
        resolve(window.handle, &settings).unwrap_err(),
        ERROR_AUDIO_REQUEST
    );
}

#[test]
fn silent_mic_only_and_system_window_requests_reject_changed_or_expired_consent() {
    let (window, mut settings) = selected();
    assert!(window.window_request(&settings).is_none());
    for (playback, scope, mic) in [
        (false, true, false),
        (false, true, true),
        (true, false, false),
        (true, false, true),
    ] {
        settings.audio_system = playback;
        settings.audio_window_only = scope;
        settings.audio_microphone = mic;
        settings.audio_microphone_device_id = "chosen".into();
        let ticket = window.window_request(&settings).unwrap();
        let payload = (ticket.command() >> 8) as isize;
        let intent = request::read(payload).unwrap();
        assert_eq!(intent.window(&settings), Some(window.handle));
        assert!(!display_matches(payload, &settings));
        let mut changed = settings.clone();
        changed.audio_system = !playback;
        assert_eq!(resolve(payload, &changed).unwrap_err(), ERROR_AUDIO_REQUEST);
        changed = settings.clone();
        changed.audio_microphone = !mic;
        assert_eq!(resolve(payload, &changed).unwrap_err(), ERROR_AUDIO_REQUEST);
        if !playback {
            assert_eq!(
                resolve(payload, &RecordingSettings::default()).unwrap_err(),
                ERROR_AUDIO_REQUEST
            );
        }
        if mic {
            changed = settings.clone();
            changed.audio_microphone_device_id.clear();
            assert_eq!(resolve(payload, &changed).unwrap_err(), ERROR_AUDIO_REQUEST);
        }
        drop(ticket);
        assert_eq!(
            resolve(payload, &settings).unwrap_err(),
            ERROR_AUDIO_REQUEST
        );
    }
}

#[test]
fn screen_start_checks_the_exact_audio_selection_and_display() {
    let mut settings = RecordingSettings {
        last_display_id: "screen-1".into(),
        audio_system: false,
        audio_microphone: true,
        audio_microphone_device_id: "only-mic".into(),
        ..Default::default()
    };
    let ticket = RecordingRequest::display(&settings).unwrap();
    let command = ticket.command();
    assert_eq!(command & 0xff, crate::home::RECORD_START);
    let payload = (command >> 8) as isize;
    assert!(display_matches(payload, &settings));
    assert_eq!(
        resolve(payload, &settings).unwrap_err(),
        ERROR_AUDIO_REQUEST
    );
    settings.audio_system = true;
    assert!(!display_matches(payload, &settings));
    settings.audio_system = false;
    settings.audio_microphone_device_id.clear();
    assert!(!display_matches(payload, &settings));
    settings.audio_microphone_device_id = "only-mic".into();
    settings.last_display_id = "screen-2".into();
    assert!(!display_matches(payload, &settings));
    settings.last_display_id = "screen-1".into();
    drop(ticket);
    assert!(!display_matches(payload, &settings));
    assert!(!display_matches(0, &settings));
}

#[test]
fn application_scope_survives_countdown_and_failure_without_changing_the_mic_track() {
    let mut status = Status {
        phase: PHASE_STARTING,
        countdown_secs: 5,
        application_audio: true,
        ..Default::default()
    };
    assert_eq!(unpack(pack(&status)), status);
    status.phase = PHASE_PAUSED;
    status.countdown_secs = 0;
    status.capture_failed = AUDIO_TRACK_SYSTEM;
    status.audio_tracks = AUDIO_TRACK_MIC;
    assert_eq!(unpack(pack(&status)), status);
    assert_eq!(
        status.input_warning(),
        Some("应用声音不可用，未改录系统声音")
    );
    assert_eq!(status.tracks_key(), "实际保留音轨：麦克风");
    status.audio_tracks = 3;
    assert_eq!(status.tracks_key(), "实际保留音轨：应用声音 + 麦克风");
}
