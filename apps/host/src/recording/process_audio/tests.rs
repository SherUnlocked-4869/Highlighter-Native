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
    assert!(request::Intent::new(&window, &settings).is_none());
}

#[test]
fn only_a_live_request_can_supply_an_application_identity() {
    let (window, settings) = selected();
    let intent = request::Intent::new(&window, &settings).unwrap();
    let ticket = WindowAudioRequest::publish(&intent).unwrap();
    let cmd = crate::home::RECORD_START_WINDOW | ticket.payload() << 8;
    let payload = (cmd >> 8) as isize;
    assert_eq!(cmd & 0xff, crate::home::RECORD_START_WINDOW);
    assert!(request::scoped(payload));
    assert_eq!(request::read(payload), Some(intent));
    drop(ticket);
    assert!(request::read(payload).is_none());
    assert_eq!(
        resolve(payload, &RecordingSettings::default()).unwrap_err(),
        ERROR_APP_TARGET
    );
    assert_eq!(
        resolve(window.handle, &settings).unwrap_err(),
        ERROR_APP_TARGET
    );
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
