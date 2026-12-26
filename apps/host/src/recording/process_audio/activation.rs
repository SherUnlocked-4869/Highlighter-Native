//! Keep activation and all WASAPI interfaces on the recording MTA worker.
//! The agile completion object only signals readiness. It does not retain the
//! operation, start a client, access a spool or send COM pointers across threads.
use super::*;
use std::{mem::ManuallyDrop, sync::mpsc};
use windows::{
    Win32::{
        Foundation::E_FAIL,
        Media::Audio::{
            AUDIOCLIENT_ACTIVATION_PARAMS, AUDIOCLIENT_ACTIVATION_PARAMS_0,
            AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS,
            ActivateAudioInterfaceAsync, IActivateAudioInterfaceAsyncOperation,
            IActivateAudioInterfaceCompletionHandler,
            IActivateAudioInterfaceCompletionHandler_Impl, IAudioClient,
            PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
        },
        System::{
            Com::{
                BLOB,
                StructuredStorage::{
                    PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
                },
            },
            Variant::VT_BLOB,
        },
    },
    core::{ComObject, Interface, Ref, implement},
};

const TIMEOUT: Duration = Duration::from_secs(5);

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Completion {
    ready: mpsc::SyncSender<()>,
    // Keep the original process object pinned even after the worker has
    // timed out. A late activation may reference the PID until it completes.
    _target: Option<Arc<Binding>>,
    // The VT_BLOB borrows a stable heap allocation, not a stack reference.
    // Windows holds a COM reference through callback completion, including
    // after a stop, timeout or target exit. Neither field is ever mutated.
    // windows 0.62 implements Drop for PROPVARIANT using PropVariantClear.
    // Only the Box below is allowed to deallocate this borrowed VT_BLOB.
    variant: ManuallyDrop<PROPVARIANT>,
    _params: Box<AUDIOCLIENT_ACTIVATION_PARAMS>,
}

impl Completion {
    fn new(pid: u32, ready: mpsc::SyncSender<()>, target: Option<Arc<Binding>>) -> Self {
        let mut params = Box::new(AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                    TargetProcessId: pid,
                    ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
                },
            },
        });
        let blob = BLOB {
            cbSize: size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
            pBlobData: std::ptr::from_mut(params.as_mut()).cast(),
        };
        // This is an input-only borrowed blob. PropVariantClear would try to
        // free Rust-owned memory with the COM allocator.
        let variant = PROPVARIANT {
            Anonymous: PROPVARIANT_0 {
                Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                    vt: VT_BLOB,
                    Anonymous: PROPVARIANT_0_0_0 { blob },
                    ..Default::default()
                }),
            },
        };
        Self {
            ready,
            _target: target,
            variant: ManuallyDrop::new(variant),
            _params: params,
        }
    }
}

impl IActivateAudioInterfaceCompletionHandler_Impl for Completion_Impl {
    fn ActivateCompleted(
        &self,
        _operation: Ref<'_, IActivateAudioInterfaceAsyncOperation>,
    ) -> windows::core::Result<()> {
        // A dropped receiver means the original caller is no longer waiting.
        let _ = self.ready.try_send(());
        Ok(())
    }
}

fn wait(
    receiver: &mpsc::Receiver<()>,
    stop: &AtomicBool,
    deadline: Instant,
    live: impl Fn() -> bool,
) -> Result<(), String> {
    loop {
        if stop.load(Ordering::Acquire) || !live() {
            return Err("application audio cancelled".into());
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err("application audio activation timeout".into());
        }
        match receiver.recv_timeout(left.min(Duration::from_millis(20))) {
            Ok(()) if !stop.load(Ordering::Acquire) && live() && Instant::now() <= deadline => {
                return Ok(());
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            _ => return Err("application audio activation cancelled".into()),
        }
    }
}

fn activation_result<T>(
    method: windows::core::Result<()>,
    status: windows::core::HRESULT,
    interface: Option<T>,
) -> Result<T, String> {
    method
        .and_then(|_| status.ok())
        .map_err(|_| "application audio denied".to_owned())?;
    interface.ok_or_else(|| "application audio unavailable".to_owned())
}

pub(in crate::recording) fn activate(
    target: &Arc<Binding>,
    stop: &AtomicBool,
) -> Result<IAudioClient, String> {
    if stop.load(Ordering::Acquire) || !target.live() {
        return Err("application target ended".into());
    }
    let (tx, rx) = mpsc::sync_channel(1);
    let callback = ComObject::new(Completion::new(target.pid, tx, Some(target.clone())));
    let handler = callback.to_interface::<IActivateAudioInterfaceCompletionHandler>();
    let deadline = Instant::now() + TIMEOUT;
    let operation = unsafe {
        ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&*callback.variant),
            &handler,
        )
    }
    .map_err(|_| "application audio unsupported".to_owned())?;
    wait(&rx, stop, deadline, || target.live())?;
    let mut status = E_FAIL;
    let mut interface = None;
    let result = unsafe { operation.GetActivateResult(&mut status, &mut interface) };
    let interface = activation_result(result, status, interface)?;
    if stop.load(Ordering::Acquire) || !target.live() {
        return Err("application target ended".into());
    }
    interface
        .cast::<IAudioClient>()
        .map_err(|_| "invalid application audio client".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn include_only_parameters_live_through_late_com_callback_and_never_signal_the_next_activation()
    {
        let (tx, rx) = mpsc::sync_channel(1);
        let callback = ComObject::new(Completion::new(331, tx, None));
        let handler = callback.to_interface::<IActivateAudioInterfaceCompletionHandler>();
        unsafe {
            let data = &callback.variant.Anonymous.Anonymous;
            assert_eq!(data.vt, VT_BLOB);
            let b = data.Anonymous.blob;
            assert_eq!(
                b.cbSize as usize,
                size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>()
            );
            let a = &*b.pBlobData.cast::<AUDIOCLIENT_ACTIVATION_PARAMS>();
            assert_eq!(
                a.ActivationType,
                AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK
            );
            let process = a.Anonymous.ProcessLoopbackParams;
            assert_eq!(process.TargetProcessId, 331);
            assert_eq!(
                process.ProcessLoopbackMode,
                PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE
            );
        }
        drop(callback);
        drop(rx);
        let (_next, next_rx) = mpsc::sync_channel::<()>(1);
        unsafe { handler.ActivateCompleted(None).unwrap() };
        assert_eq!(next_rx.try_recv(), Err(mpsc::TryRecvError::Empty));
    }

    #[test]
    fn a_completion_signal_does_not_override_denial_method_failure_or_a_null_client() {
        use windows::Win32::Foundation::S_OK;
        assert!(activation_result(E_FAIL.ok(), S_OK, Some(42)).is_err());
        assert!(activation_result(Ok(()), E_FAIL, Some(42)).is_err());
        assert!(activation_result::<u32>(Ok(()), S_OK, None).is_err());
        assert_eq!(activation_result(Ok(()), S_OK, Some(42)).unwrap(), 42);
    }

    #[test]
    fn early_signal_timeout_stop_and_replaced_process_are_distinct_from_success() {
        let stop = AtomicBool::new(false);
        let (tx, rx) = mpsc::sync_channel(1);
        let deadline = Instant::now() + TIMEOUT;
        tx.send(()).unwrap();
        assert!(wait(&rx, &stop, deadline, || true).is_ok());
        assert!(wait(&rx, &stop, Instant::now(), || true).is_err());
        tx.send(()).unwrap();
        let live = std::cell::Cell::new(true);
        assert!(wait(&rx, &stop, deadline, || live.replace(false)).is_err());
        stop.store(true, Ordering::Release);
        assert!(wait(&rx, &stop, deadline, || true).is_err());
    }
}
