use super::*;

const W: usize = 64;
const N: usize = W * W * 4;

fn publish(slot: &mut Slot, seq: u8, valid: bool) {
    let mut pixels = slot.checkout().unwrap();
    pixels.resize(N, 0);
    pixels.fill(seq);
    slot.publish(pixels, W, W, i64::from(seq), valid);
}

fn check(writer: &mut WriterFrame, slot: &mut Slot, after: i64, seq: u8) {
    assert_eq!(writer.select(slot, after), Ok(true));
    writer.write(None, |frame| assert_eq!(frame, [seq; N]));
    assert!(writer.capacity() + slot.frame.capacity() <= N * 2 + 46 * 46 * 4);
}

#[test]
fn latest_wins_and_static_frames_survive_failed_or_moving_cursor_writes() {
    let mut slot = Slot::default();
    let mut writer = WriterFrame::new(W, W, N);
    assert_eq!(writer.select(&mut slot, 0), Ok(false));
    publish(&mut slot, 1, true);
    publish(&mut slot, 2, true);
    check(&mut writer, &mut slot, 0, 2);
    for pos in [(0., 0.), (32.4, 35.9), (63.9, 63.1)] {
        let error = writer.write(Some(pos), |frame| {
            assert_ne!(frame, [2; N]);
            io::ErrorKind::BrokenPipe
        });
        assert_eq!(error, io::ErrorKind::BrokenPipe);
        check(&mut writer, &mut slot, 0, 2);
    }
    publish(&mut slot, 1, true);
    check(&mut writer, &mut slot, 0, 2);
    publish(&mut slot, 3, true);
    check(&mut writer, &mut slot, 0, 3);
}

#[test]
fn in_progress_copy_does_not_starve_waiting_writer_or_expose_paused_pixels() {
    let mut slot = Slot::default();
    let mut writer = WriterFrame::new(W, W, N);
    publish(&mut slot, 10, true);
    check(&mut writer, &mut slot, 0, 10);
    let mut copying = slot.checkout().unwrap();
    copying.resize(N, 20);
    assert_eq!(writer.select(&mut slot, 0), Ok(false));
    slot.publish(copying, W, W, 20, true);
    assert!(slot.checkout().is_none());
    // A queued sample from before resuming cannot replace the pre-pause
    // image. A completed pause-time copy cannot expose its pixels either.
    check(&mut writer, &mut slot, 30, 10);
    publish(&mut slot, 25, false);
    check(&mut writer, &mut slot, 30, 10);
    publish(&mut slot, 30, true);
    check(&mut writer, &mut slot, 30, 30);
    publish(&mut slot, 31, true);
    check(&mut writer, &mut slot, 30, 31);
}

#[test]
fn pipe_and_cursor_callbacks_can_publish_frames_or_close_without_capture_lock() {
    let mut slot = Slot::default();
    publish(&mut slot, 1, true);
    let mut writer = WriterFrame::new(W, W, N);
    check(&mut writer, &mut slot, 0, 1);
    let slot = Mutex::new(slot);
    writer.write(Some((30., 30.)), |_| {
        let mut guard = slot.try_lock().unwrap();
        for seq in 2..=64 {
            publish(&mut guard, seq, true);
        }
    });
    check(&mut writer, &mut slot.lock().unwrap(), 0, 64);
    writer.write(None, |_| slot.try_lock().unwrap().closed = true);
    let mut slot = slot.into_inner().unwrap();
    assert!(slot.checkout().is_none());
    assert_eq!(writer.select(&mut slot, 0), Err(ERROR_CAPTURE));
    slot.error = Some(ERROR_WINDOW_CLOSED);
    assert_eq!(writer.select(&mut slot, 0), Err(ERROR_WINDOW_CLOSED));
}

#[test]
fn mismatch_is_rejected_and_short_stalls_catch_up_until_the_two_second_limit() {
    let mut slot = Slot::default();
    publish(&mut slot, 1, true);
    slot.width += 1;
    let mut writer = WriterFrame::new(W, W, N);
    assert_eq!(writer.select(&mut slot, 0), Err(ERROR_CAPTURE));
    let delay = |millis| wait_before(30, 30, Duration::from_millis(millis));
    assert_eq!(delay(500), Ok(Duration::from_millis(10)));
    assert_eq!(delay(995), Ok(Duration::from_millis(5)));
    assert_eq!(delay(1050), Ok(Duration::ZERO));
    assert_eq!(delay(3000), Ok(Duration::ZERO));
    assert_eq!(delay(3001), Err(ERROR_SLOW));
}
