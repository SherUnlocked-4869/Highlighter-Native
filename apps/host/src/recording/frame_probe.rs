//! Opt-in synthetic collision probe. Each turn the capture side has a frame
//! ready at the exact time encoding starts. The two threads rendezvous again
//! after publication so we can check every sequence number, including 4K.
//! No capture, window lookup, device, codec or file access.
use super::*;
use std::sync::{Barrier, mpsc};
use windows_sys::Win32::System::{
    ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
    Threading::GetCurrentProcess,
};

fn private_bytes() -> usize {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
    let ok = unsafe {
        K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
            size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        )
    };
    assert_ne!(ok, 0);
    counters.PrivateUsage
}

fn quantiles(mut samples: Vec<Duration>) -> [u128; 2] {
    samples.sort_unstable();
    [50, 95].map(|p| samples[(samples.len() * p).div_ceil(100) - 1].as_micros())
}

fn mark(bytes: &mut [u8], seq: usize) {
    let end = bytes.len() - 8;
    bytes[..8].copy_from_slice(&seq.to_le_bytes());
    bytes[end..].copy_from_slice(&seq.to_le_bytes());
}

fn verify(bytes: &[u8], seq: usize) {
    assert_eq!(&bytes[..8], &seq.to_le_bytes());
    assert_eq!(&bytes[bytes.len() - 8..], &seq.to_le_bytes());
}

fn probe(width: usize, height: usize, stalls: &[u64], highlight: bool) {
    let bytes = width * height * 4;
    let mut first = vec![0x54; bytes];
    mark(&mut first, 0);
    let slot = Mutex::new(Slot {
        frame: first,
        width,
        height,
        ready: true,
        ..Default::default()
    });
    let gate = Barrier::new(2);
    let (tx, rx) = mpsc::sync_channel(0);
    let mut waits = Vec::new();
    let mut writes = Vec::new();
    let mut ages = Vec::new();
    let mut peak = 0;
    let mut capacity = 0;
    thread::scope(|scope| {
        let producer = scope.spawn(|| {
            for seq in 1..=stalls.len() {
                gate.wait();
                let captured = Instant::now();
                let mut guard = slot.lock().unwrap();
                let wait = captured.elapsed();
                let mut source = guard.checkout().unwrap();
                drop(guard);
                source.resize(bytes, 0x54);
                mark(&mut source, seq);
                let start = Instant::now();
                let mut guard = slot.lock().unwrap();
                let wait = wait + start.elapsed();
                guard.publish(source, width, height, seq as i64, true);
                drop(guard);
                tx.send((captured, wait)).unwrap();
            }
        });
        let mut writer = WriterFrame::new(width, height, bytes);
        let mut latest = Instant::now();
        for (i, &delay) in stalls.iter().enumerate() {
            assert_eq!(writer.select(&mut slot.lock().unwrap(), 0), Ok(true));
            writer.write(None, |frame| verify(frame, i));
            if i > 0 {
                ages.push(latest.elapsed());
            }
            gate.wait();
            let start = Instant::now();
            writer.write(highlight.then_some((80., 80.)), |frame| {
                thread::sleep(Duration::from_millis(delay));
                verify(frame, i);
            });
            writes.push(start.elapsed());
            let (captured, wait) = rx.recv().unwrap();
            waits.push(wait);
            latest = captured;
            let guard = slot.lock().unwrap();
            verify(&guard.frame, i + 1);
            capacity = capacity.max(guard.frame.capacity() + writer.capacity());
            assert!(capacity <= 2 * bytes + 46 * 46 * 4);
            peak = peak.max(private_bytes());
        }
        producer.join().unwrap();
    });
    eprintln!(
        "swapped size={width}x{height} highlighted={highlight} steps={} stall_ms={} wait_us={:?} write_us={:?} age_us={:?} buffers={} private={}",
        stalls.len(),
        stalls.iter().sum::<u64>(),
        quantiles(waits),
        quantiles(writes),
        quantiles(ages),
        capacity,
        peak
    );
}

#[test]
#[ignore = "synthetic lock timing and memory probe, run alone with --release --nocapture"]
fn slow_pipe_collisions() {
    let mut burst = [0; 32];
    for delay in burst.iter_mut().step_by(4) {
        *delay = 40;
    }
    probe(640, 360, &[0; 32], false);
    probe(640, 360, &burst, false);
    probe(640, 360, &[20; 32], false);
    probe(3840, 2160, &[20; 16], false);
    probe(3840, 2160, &[20; 16], true);
}
