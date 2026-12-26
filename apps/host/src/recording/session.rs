//! Start, pause, stop and finalize a single host-owned recording session.
//! The capture loop returns an outcome. Link saved output before publishing
//! the final status, with no live controls mutex held across disk access.
use super::*;

fn set_error(code: u8) {
    if let Ok(mut status) = recorder().status.lock() {
        *status = Status {
            phase: PHASE_ERROR,
            error_code: code,
            ..Default::default()
        };
    }
}
pub fn status() -> Status {
    recorder()
        .status
        .lock()
        .map(|s| s.clone())
        .unwrap_or(Status {
            phase: PHASE_ERROR,
            ..Default::default()
        })
}
pub fn packed_status() -> usize {
    pack(&status())
}
fn begin_recording(rec: &'static Recorder) -> Result<(), &'static str> {
    if crate::setup_exit::exiting() {
        return Err("正在退出以安装更新");
    }
    if recovery_status() == RECOVERY_BUSY {
        return Err("正在恢复录制，请稍候");
    }
    {
        let status = rec.status.lock().map_err(|_| "录制状态不可用")?;
        if status.active() {
            return Err("已有录制正在进行");
        }
    }
    controls::close();
    if let Ok(mut worker) = rec.worker.lock()
        && let Some(previous) = worker.take()
    {
        let _ = previous.join();
    }
    Ok(())
}

fn reset_for_start(rec: &'static Recorder) {
    rec.stop.store(false, Ordering::Release);
    rec.paused.store(false, Ordering::Release);
    rec.discard.store(false, Ordering::Release);
    rec.mic_muted.store(false, Ordering::Release);
    rec.system_muted.store(false, Ordering::Release);
    rec.system_after.store(0, Ordering::Release);
    rec.resume_after.store(0, Ordering::Release);
    rec.mic_after.store(0, Ordering::Release);
    if let Ok(mut status) = rec.status.lock() {
        *status = Status {
            phase: PHASE_STARTING,
            ..Default::default()
        };
    }
}

fn completed_status(
    mut final_status: Status,
    result: Result<RecordOutcome, u8>,
    discard: &AtomicBool,
    link: impl FnOnce() -> bool,
) -> Status {
    final_status.countdown_secs = 0;
    match result {
        Ok(RecordOutcome::Saved {
            elapsed,
            audio,
            error,
            indexed,
        }) => {
            let linked = link();
            // Partial describes interrupted capture, not an outstanding
            // metadata or stem copy for a full-length recording.
            final_status.phase = if error == 0 || error == ERROR_RECOVERY_MARKER {
                PHASE_SAVED
            } else {
                PHASE_PARTIAL
            };
            final_status.elapsed_secs = elapsed.as_secs().min(u64::from(u32::MAX)) as u32;
            final_status.error_code = if indexed && linked {
                error
            } else {
                ERROR_INDEX
            };
            apply_audio(&mut final_status, audio);
        }
        Ok(RecordOutcome::Cancelled) => {
            let phase = if discard.load(Ordering::Acquire) {
                PHASE_DISCARDED
            } else {
                PHASE_CANCELLED
            };
            final_status = Status {
                phase,
                ..Default::default()
            };
        }
        Err(code) => {
            final_status.phase = PHASE_ERROR;
            final_status.error_code = code;
            apply_audio(&mut final_status, AudioOutcome::default());
        }
    }
    final_status
}

fn spawn_worker(
    rec: &'static Recorder,
    target: RunTarget,
    settings: RecordingSettings,
    ffmpeg: Option<PathBuf>,
    output: PathBuf,
) -> Result<(), &'static str> {
    rec.highlight
        .store(settings.cursor_highlight, Ordering::Release);
    if let Ok(mut status) = rec.status.lock() {
        status.application_audio = matches!(&target, RunTarget::Window { target } if target.application.is_some());
    }
    if !controls::open(&target, &settings) {
        set_error(ERROR_CONTROLS);
        crate::tools::surface_notice(error_key(ERROR_CONTROLS));
        return Err(error_key(ERROR_CONTROLS));
    }
    let handle = thread::Builder::new()
        .name("highlighter-recording".into())
        .spawn(move || {
            let result = run_recording(&target, settings, output.clone(), ffmpeg);
            // Never hold the live controls' status mutex across disk or project-lock waits.
            let final_status = completed_status(status(), result, &rec.discard, || {
                recording::set_last_output(&output)
            });
            if let Ok(mut current) = rec.status.lock() {
                *current = final_status;
            }
            target.notice(REGION_FINISHED);
        })
        .map_err(|_| {
            set_error(ERROR_CAPTURE);
            "无法启动录制线程"
        })?;
    if let Ok(mut worker) = rec.worker.lock() {
        *worker = Some(handle);
    }
    Ok(())
}

pub fn start() -> Result<(), &'static str> {
    // Global full-screen shortcut. The workbench always supplies a request.
    start_monitor(None)
}

pub(crate) fn start_display(payload: isize) -> Result<(), &'static str> {
    start_monitor(Some(payload))
}

fn settings_for_start() -> Result<RecordingSettings, &'static str> {
    RecordingSettings::load_for_recording().inspect_err(|_| set_error(ERROR_SETTINGS))
}

fn start_monitor(request: Option<isize>) -> Result<(), &'static str> {
    let rec = recorder();
    begin_recording(rec)?;
    let settings = settings_for_start()?;
    if request.is_some_and(|payload| !process_audio::display_matches(payload, &settings)) {
        set_error(ERROR_AUDIO_REQUEST);
        return Err(error_key(ERROR_AUDIO_REQUEST));
    }
    let monitor = if settings.last_display_id.is_empty() {
        cursor_monitor()
    } else {
        monitor_handle(&settings.last_display_id)
    };
    let Some(monitor) = monitor else {
        set_error(ERROR_NO_MONITOR);
        return Err("找不到所选的录制显示器");
    };
    let dir = output_dir(&settings);
    if fs::create_dir_all(&dir).is_err() {
        set_error(ERROR_OUTPUT);
        return Err("无法创建录制保存目录");
    }
    let output = output_file_path(&dir);
    reset_for_start(rec);
    let Some(rect) = monitor_area(monitor) else {
        set_error(ERROR_NO_MONITOR);
        return Err(error_key(ERROR_NO_MONITOR));
    };
    let id = settings.last_display_id.clone();
    let target = RunTarget::Display {
        monitor: monitor as usize,
        id,
        rect,
    };
    spawn_worker(rec, target, settings, None, output)
}

/// Start one selected top-level window. The HWND is only an ephemeral target:
/// it is never persisted, and any later failure ends this session instead of
/// falling back to a display or another window.
pub fn start_window(payload: isize) -> Result<(), &'static str> {
    let rec = recorder();
    begin_recording(rec)?;
    let settings = settings_for_start()?;
    let target = match process_audio::resolve(payload, &settings) {
        Ok(target) => target,
        Err(code) => {
            set_error(code);
            return Err(error_key(code));
        }
    };
    let dir = output_dir(&settings);
    if fs::create_dir_all(&dir).is_err() {
        set_error(ERROR_OUTPUT);
        return Err("无法创建录制保存目录");
    }
    let output = output_file_path(&dir);
    reset_for_start(rec);
    spawn_worker(rec, RunTarget::Window { target }, settings, None, output)
}

/// Check the one-shot selection, settings, output directory and encoder
/// before the screenshot window is hidden. No recorder state is changed.
pub(crate) fn prepare_region(
    target: RegionTarget,
    host: usize,
    token: usize,
    settings: RecordingSettings,
    cancel: &AtomicBool,
) -> Result<RegionStart, &'static str> {
    if recovery_status() == RECOVERY_BUSY {
        return Err("正在恢复录制，请稍候");
    }
    if status().active() {
        return Err("已有录制正在进行");
    }
    let plan = plan_region(&target)?;
    if cancel.load(Ordering::Acquire) { return Err(REGION_EXPIRED); }
    let dir = output_dir(&settings);
    if fs::create_dir_all(&dir).is_err() {
        return Err("无法创建录制保存目录");
    }
    let ffmpeg = encoder::find_cancellable(Some(&settings), Some(cancel)).map_err(error_key)?;
    if cancel.load(Ordering::Acquire) { return Err(REGION_EXPIRED); }
    let output = output_file_path(&dir);
    Ok(RegionStart {
        target,
        plan,
        settings,
        ffmpeg,
        output,
        host,
        token,
    })
}

/// Start a prepared region recording. The worker revalidates the display after
/// the countdown and before creating the WGC item.
pub(crate) fn start_region(prepared: RegionStart) -> Result<(), &'static str> {
    let rec = recorder();
    let RegionStart {
        target,
        plan,
        settings,
        ffmpeg,
        output,
        host,
        token,
    } = prepared;
    if RecordingSettings::load_for_recording().as_ref() != Ok(&settings) {
        return Err("录制参数已变更，请重新开始区域录制");
    }
    begin_recording(rec)?;
    match plan_region(&target) {
        Ok(current) if current == plan => {}
        _ => return Err(REGION_EXPIRED),
    }
    reset_for_start(rec);
    spawn_worker(
        rec,
        RunTarget::Region {
            target,
            plan,
            host,
            token,
        },
        settings,
        Some(ffmpeg),
        output,
    )
}
// WGC SystemRelativeTime and WASAPI packet QPC timestamps both use 100 ns.
pub(super) fn timestamp() -> i64 {
    use windows_sys::Win32::System::Performance::{
        QueryPerformanceCounter, QueryPerformanceFrequency,
    };
    let (mut ticks, mut rate) = (0, 0);
    unsafe {
        QueryPerformanceFrequency(&mut rate);
        QueryPerformanceCounter(&mut ticks);
    }
    (i128::from(ticks) * 10_000_000 / i128::from(rate.max(1))) as i64
}

fn request_stop(discard: bool) {
    let rec = recorder();
    let Ok(mut status) = rec.status.lock() else {
        return;
    };
    if !matches!(
        status.phase,
        PHASE_STARTING | PHASE_RECORDING | PHASE_PAUSED
    ) {
        return;
    }
    rec.discard.store(discard, Ordering::Release);
    status.phase = PHASE_STOPPING;
    rec.clock.pause();
    rec.stop.store(true, Ordering::Release);
    if let Ok(watch) = rec.stop_writer.lock()
        && let Some(tx) = watch.as_ref()
    {
        let _ = tx.send(());
    }
}

pub fn stop() {
    request_stop(false);
}
pub fn discard() {
    request_stop(true);
}
pub fn pause() {
    let rec = recorder();
    if let Ok(mut status) = rec.status.lock() {
        if status.phase == PHASE_RECORDING {
            rec.paused.store(true, Ordering::Release);
            rec.clock.pause();
            status.phase = PHASE_PAUSED;
        }
    }
}
pub fn resume() {
    let rec = recorder();
    if let Ok(mut status) = rec.status.lock() {
        if status.phase == PHASE_PAUSED && status.error_code != ERROR_WINDOW_MINIMIZED {
            rec.resume_after.store(timestamp(), Ordering::Release);
            rec.clock.resume();
            rec.paused.store(false, Ordering::Release);
            status.phase = PHASE_RECORDING;
            status.error_code = 0;
        }
    }
}
pub fn toggle_pause() {
    match status().phase {
        PHASE_RECORDING => pause(),
        PHASE_PAUSED => resume(),
        _ => {}
    }
}
/// Global shortcut toggle: start full-screen recording when idle, stop or
/// cancel while active, and ignore repeated presses during stopping.
pub fn toggle() {
    match status().phase {
        PHASE_STARTING | PHASE_RECORDING | PHASE_PAUSED => stop(),
        PHASE_STOPPING => {}
        _ => {
            if let Err(message) = start()
                && status().error_code != ERROR_CONTROLS
            {
                crate::tools::surface_notice(message);
            }
        }
    }
}
pub fn show_bar() -> bool {
    status().active() && controls::reveal()
}
/// Called on host exit: finish the active file before the process disappears.
pub fn shutdown() {
    let rec = recorder();
    let worker = rec.worker.lock().ok().and_then(|mut w| w.take());
    if let Some(handle) = worker {
        stop();
        let _ = handle.join();
    }
}

fn apply_audio(status: &mut Status, audio: AudioOutcome) {
    status.audio_tracks = audio.tracks;
    let detail = match status.audio_warning {
        AUDIO_WARNING_WAVE_LIMIT => matches!(audio.warning, AUDIO_WARNING_SYSTEM_FAILED | AUDIO_WARNING_MIC_FAILED | AUDIO_WARNING_ALL_FAILED),
        AUDIO_WARNING_APPLICATION_INTERRUPTED => audio.warning == AUDIO_WARNING_SYSTEM_FAILED,
        _ => false,
    };
    if !detail {
        status.audio_warning = audio.warning;
    }
    status.audio_known = audio.known;
}

#[cfg(test)]
#[test]
fn session_completion_keeps_publication_errors_distinct_and_only_links_saved_media() {
    let discard = AtomicBool::new(false);
    let current = Status {
        countdown_secs: 3,
        audio_known: true,
        ..Default::default()
    };
    for (error, indexed, linked, phase, code) in [
        (0, true, true, PHASE_SAVED, 0),
        (0, false, true, PHASE_SAVED, ERROR_INDEX),
        (0, true, false, PHASE_SAVED, ERROR_INDEX),
        (
            ERROR_RECOVERY_MARKER,
            true,
            true,
            PHASE_SAVED,
            ERROR_RECOVERY_MARKER,
        ),
        (ERROR_DISK, true, true, PHASE_PARTIAL, ERROR_DISK),
    ] {
        let result = RecordOutcome::Saved {
            elapsed: Duration::from_secs(9),
            audio: AudioOutcome::reported(AUDIO_TRACK_SYSTEM, AUDIO_WARNING_TRACK_SAVE),
            error,
            indexed,
        };
        let status = completed_status(current.clone(), Ok(result), &discard, || linked);
        assert_eq!((status.phase, status.error_code), (phase, code));
        assert_eq!((status.countdown_secs, status.elapsed_secs), (0, 9));
        assert_eq!(
            (status.audio_tracks, status.audio_warning),
            (AUDIO_TRACK_SYSTEM, AUDIO_WARNING_TRACK_SAVE)
        );
    }
    let finish = |result| {
        completed_status(current.clone(), result, &discard, || {
            panic!("unexpected link")
        })
    };
    let failed = finish(Err(ERROR_CAPTURE));
    assert_eq!(
        (failed.phase, failed.error_code),
        (PHASE_ERROR, ERROR_CAPTURE)
    );
    assert!(!failed.audio_known);
    assert_eq!(finish(Ok(RecordOutcome::Cancelled)).phase, PHASE_CANCELLED);
    discard.store(true, Ordering::Release);
    assert_eq!(finish(Ok(RecordOutcome::Cancelled)).phase, PHASE_DISCARDED);
}
