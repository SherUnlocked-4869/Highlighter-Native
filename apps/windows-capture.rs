//! WinRT frame-pool ownership shared by the recorder and the capture lab.
//! The two consumers handle pauses, pixel validation and their own deadlines.
use std::{
    io,
    marker::PhantomData,
    rc::Rc,
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use windows::{
    Foundation::TypedEventHandler,
    Graphics::Capture::*,
    Win32::{
        Graphics::{
            Direct3D11::{ID3D11DeviceContext, ID3D11Texture2D},
            Dxgi::DXGI_ERROR_WAS_STILL_DRAWING,
        },
        System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    },
    core::HRESULT,
};

// RoUninitialize must run on the same thread as the matching RoInitialize.
pub struct Runtime(PhantomData<Rc<()>>);
impl Runtime {
    pub fn start() -> io::Result<Self> {
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED)?;
        }
        Ok(Self(PhantomData))
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}

#[derive(Default)]
struct Activity {
    closing: bool,
    running: usize,
}

// Revoking an asynchronous event does not cancel a callback already dispatched.
// Never hold this lock across a WinRT call or while locking the frame slot.
#[derive(Default)]
struct CallbackGate {
    state: Mutex<Activity>,
    idle: Condvar,
}
struct Callback<'a>(&'a CallbackGate);
impl CallbackGate {
    fn enter(&self) -> Option<Callback<'_>> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.closing {
            return None;
        }
        state.running += 1;
        Some(Callback(self))
    }

    fn shutdown(&self, unsubscribe: impl FnOnce()) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).closing = true;
        unsubscribe();
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let _idle = self
            .idle
            .wait_while(state, |s| s.running != 0)
            .unwrap_or_else(|e| e.into_inner());
    }
}
impl Drop for Callback<'_> {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        state.running -= 1;
        if state.closing && state.running == 0 {
            self.0.idle.notify_all();
        }
    }
}

pub(super) fn failure(stage: &str, code: HRESULT) -> io::Error {
    io::Error::other(format!("WGC {stage} HRESULT=0x{:08X}", code.0))
}

// Frame notifications may coalesce. The first actual failure must survive
// replacement, and any displaced frame has to be closed outside the mutex.
pub(super) struct Pending<T> {
    pub(super) latest: Option<T>,
    fault: Option<(&'static str, HRESULT)>,
    pub(super) empty: usize,
}
impl<T> Pending<T> {
    fn new() -> Self {
        Self {
            latest: None,
            fault: None,
            empty: 0,
        }
    }

    fn arrive(&mut self, frame: Result<T, HRESULT>) -> Option<T> {
        match frame {
            // windows-core maps a successful null interface to Error::empty().
            Err(HRESULT(0)) => {
                self.empty = self.empty.saturating_add(1);
                None
            }
            Err(code) => {
                self.fault.get_or_insert(("TryGetNextFrame", code));
                self.latest.take()
            }
            Ok(frame) if self.fault.is_some() => Some(frame),
            Ok(frame) => self.latest.replace(frame),
        }
    }

    pub(super) fn check(&self) -> io::Result<()> {
        match self.fault {
            Some((stage, code)) => Err(failure(stage, code)),
            None => Ok(()),
        }
    }
}

pub(super) fn after_close<T>(
    copy: io::Result<T>,
    close: windows::core::Result<()>,
) -> io::Result<T> {
    match (copy, close) {
        (copy, Ok(())) => copy,
        (Ok(_), Err(e)) => Err(failure("Frame.Close", e.code())),
        (Err(cause), Err(e)) => Err(io::Error::new(
            cause.kind(),
            format!("{cause}, Frame.Close HRESULT=0x{:08X}", e.code().0),
        )),
    }
}

pub(super) fn time_left(until: Instant, stage: &str) -> io::Result<Duration> {
    let left = until.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            format!("WGC {stage}_timeout"),
        ));
    }
    Ok(left)
}

// Submit the copy once on a busy staging texture. Poll only STILL_DRAWING,
// with a bounded sleep and the original notification deadline.
pub(super) fn map_ready(
    until: Instant,
    mut map: impl FnMut() -> windows::core::Result<()>,
    flush: impl FnOnce(),
) -> io::Result<()> {
    let mut flush = Some(flush);
    loop {
        time_left(until, "gpu_map")?;
        match map() {
            Ok(()) => return Ok(()),
            Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING => {
                if let Some(submit) = flush.take() {
                    submit();
                }
                std::thread::sleep(time_left(until, "gpu_map")?.min(Duration::from_micros(200)));
            }
            Err(e) => return Err(failure("Map", e.code())),
        }
    }
}

pub(super) struct Mapping<'a>(
    pub(super) &'a ID3D11DeviceContext,
    pub(super) &'a ID3D11Texture2D,
);
impl Drop for Mapping<'_> {
    fn drop(&mut self) {
        unsafe { self.0.Unmap(self.1, 0) }
    }
}

/// Drop the callbacks and frames before the device and WinRT runtime.
pub(super) struct Frames {
    session: GraphicsCaptureSession,
    pool: Direct3D11CaptureFramePool,
    item: GraphicsCaptureItem,
    pub(super) closed: Arc<AtomicBool>,
    closed_token: Option<i64>,
    token: i64,
    callbacks: Arc<CallbackGate>,
    pub(super) rx: mpsc::Receiver<()>,
    pending: Arc<Mutex<Pending<Direct3D11CaptureFrame>>>,
}

impl Frames {
    pub(super) fn subscribe(
        session: GraphicsCaptureSession,
        pool: Direct3D11CaptureFramePool,
        item: GraphicsCaptureItem,
    ) -> io::Result<Self> {
        let (tx, rx) = mpsc::sync_channel(1);
        // The item handler must not keep a lost FrameArrived channel alive.
        let tx = Arc::new(tx);
        let wake = Arc::downgrade(&tx);
        // Drain the pool even during pauses. A coalesced notification alone can
        // leave the latest frame waiting behind a stale one until the next tick.
        let pending = Arc::new(Mutex::new(Pending::new()));
        let slot = pending.clone();
        let callbacks = Arc::new(CallbackGate::default());
        let gate = callbacks.clone();
        let token = pool.FrameArrived(&TypedEventHandler::<Direct3D11CaptureFramePool, _>::new(
            move |sender, _| {
                let Some(_callback) = gate.enter() else {
                    return Ok(());
                };
                let frame = sender
                    .ok()
                    .and_then(|pool| pool.TryGetNextFrame())
                    .map_err(|e| e.code());
                let previous = slot.lock().unwrap_or_else(|e| e.into_inner()).arrive(frame);
                if let Some(old) = previous
                    && let Err(error) = old.Close()
                {
                    slot.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .fault
                        .get_or_insert(("retired_frame.Close", error.code()));
                }
                let _ = tx.try_send(());
                Ok(())
            },
        ))?;
        let mut source = Self {
            pool,
            item,
            closed_token: None,
            closed: Arc::new(AtomicBool::new(false)),
            token,
            callbacks,
            session,
            rx,
            pending,
        };
        let closed = source.closed.clone();
        let gate = source.callbacks.clone();
        source.closed_token = Some(source.item.Closed(&TypedEventHandler::<
            GraphicsCaptureItem,
            _,
        >::new(move |_, _| {
            if let Some(_callback) = gate.enter() {
                closed.store(true, Ordering::Release);
                if let Some(tx) = wake.upgrade() {
                    let _ = tx.try_send(());
                }
            }
            Ok(())
        }))?);
        Ok(source)
    }

    pub(super) fn start(&self) -> io::Result<()> {
        self.session.StartCapture()?;
        Ok(())
    }

    pub(super) fn pending(&self) -> MutexGuard<'_, Pending<Direct3D11CaptureFrame>> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        // Keep cleaning up on a secondary error, including during unwinding.
        fn cleanup(stage: &str, result: windows::core::Result<()>) {
            use std::io::Write;
            if let Err(e) = result {
                let _ = writeln!(io::stderr(), "cleanup {}", failure(stage, e.code()));
            }
        }
        self.callbacks.shutdown(|| {
            cleanup(
                "RemoveFrameArrived",
                self.pool.RemoveFrameArrived(self.token),
            );
            if let Some(token) = self.closed_token {
                cleanup("RemoveClosed", self.item.RemoveClosed(token));
            }
        });
        let last = self.pending().latest.take();
        if let Some(frame) = last {
            cleanup("last_frame.Close", frame.Close());
        }
        cleanup("Session.Close", self.session.Close());
        cleanup("Pool.Close", self.pool.Close());
    }
}

#[test]
fn pool_fault_coalescing_keeps_the_first_error_and_empty_keeps_the_frame() {
    let mut slot = Pending::new();
    assert_eq!(slot.arrive(Ok(10)), None);
    assert_eq!(slot.arrive(Ok(20)), Some(10));
    assert_eq!(slot.arrive(Err(windows::core::Error::empty().code())), None);
    assert_eq!((slot.latest, slot.empty), (Some(20), 1));
    slot.check().unwrap();
    let rpc_disconnected = HRESULT(0x80010108u32 as i32);
    assert_eq!(slot.arrive(Err(rpc_disconnected)), Some(20));
    assert_eq!(slot.arrive(Ok(30)), Some(30));
    assert_eq!(slot.arrive(Err(HRESULT(-1))), None);
    assert!(slot.latest.is_none());
    assert_eq!(
        slot.check().unwrap_err().to_string(),
        "WGC TryGetNextFrame HRESULT=0x80010108"
    );
}

#[test]
fn pool_fault_close_keeps_the_original_copy_error() {
    let copied: io::Result<()> = Err(io::Error::other("source resized"));
    let closed = Err(windows::core::Error::from_hresult(HRESULT(
        0x80000013u32 as i32,
    )));
    let error = after_close(copied, closed).unwrap_err();
    assert_eq!(
        error.to_string(),
        "source resized, Frame.Close HRESULT=0x80000013"
    );
}

#[test]
fn pool_fault_gpu_busy_then_removed_or_out_of_time() {
    use windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED;
    let mut tries = 0;
    let mut flushes = 0;
    let error = map_ready(
        Instant::now() + Duration::from_secs(1),
        || {
            tries += 1;
            Err(windows::core::Error::from_hresult(if tries <= 2 {
                DXGI_ERROR_WAS_STILL_DRAWING
            } else {
                DXGI_ERROR_DEVICE_REMOVED
            }))
        },
        || flushes += 1,
    )
    .unwrap_err();
    assert_eq!((tries, flushes), (3, 1));
    assert_eq!(error.to_string(), "WGC Map HRESULT=0x887A0005");
    let expired = map_ready(
        Instant::now() + Duration::from_millis(3),
        || {
            Err(windows::core::Error::from_hresult(
                DXGI_ERROR_WAS_STILL_DRAWING,
            ))
        },
        || {},
    );
    assert_eq!(expired.unwrap_err().kind(), io::ErrorKind::TimedOut);
    assert_eq!(
        time_left(Instant::now(), "verify").unwrap_err().kind(),
        io::ErrorKind::TimedOut
    );
}

#[test]
fn closing_blocks_late_callbacks_and_drains_an_active_one() {
    let gate = CallbackGate::default();
    let active = gate.enter().unwrap();
    std::thread::scope(|scope| {
        let (revoked, begin) = mpsc::sync_channel(1);
        let (done, end) = mpsc::sync_channel(1);
        let gate = &gate;
        scope.spawn(move || {
            gate.shutdown(|| {
                assert!(gate.enter().is_none());
                revoked.send(()).unwrap();
            });
            done.send(()).unwrap();
        });
        begin.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(gate.enter().is_none());
        assert!(end.try_recv().is_err());
        drop(active);
        end.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(gate.enter().is_none());
    });
}
