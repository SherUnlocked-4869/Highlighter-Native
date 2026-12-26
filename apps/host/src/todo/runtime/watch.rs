//! Each open task surface gets one cancellable directory notification.
//! Saves publish by renaming a temporary file into place. We only listen
//! for names in that one directory, never read other folders or poll a file.
use super::*;
use std::{
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    sync::Arc,
    thread::{Builder, JoinHandle},
};
use windows_sys::Win32::{
    Storage::FileSystem::{
        FILE_NOTIFY_CHANGE_FILE_NAME, FindCloseChangeNotification, FindFirstChangeNotificationW,
        FindNextChangeNotification,
    },
    System::Threading::{
        CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects, WaitForSingleObject,
    },
};

pub struct Watch {
    pub events: async_channel::Receiver<()>,
    stop: Arc<OwnedHandle>,
    worker: Option<JoinHandle<()>>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        unsafe { SetEvent(self.stop.as_raw_handle()) };
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct Change(usize);
impl Change {
    fn raw(&self) -> HANDLE {
        self.0 as HANDLE
    }
}
impl Drop for Change {
    fn drop(&mut self) {
        unsafe { FindCloseChangeNotification(self.raw()) };
    }
}

const FAILED: &str = "待办自动刷新不可用，请重新打开窗口";

pub fn watch() -> Result<Watch, &'static str> {
    monitor(&super::super::watch_root().map_err(|_| FAILED)?)
}

fn monitor(root: &Path) -> Result<Watch, &'static str> {
    let path = root
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect::<Vec<_>>();
    let raw =
        unsafe { FindFirstChangeNotificationW(path.as_ptr(), 0, FILE_NOTIFY_CHANGE_FILE_NAME) };
    if raw.is_null() || raw == INVALID_HANDLE_VALUE {
        return Err(FAILED);
    }
    let change = Change(raw as usize);
    let raw = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
    if raw.is_null() {
        return Err(FAILED);
    }
    let stop = Arc::new(unsafe { OwnedHandle::from_raw_handle(raw) });
    let cancel = stop.clone();
    let (signal, events) = async_channel::bounded(1);
    let worker = Builder::new()
        .name("todo-watch".into())
        .spawn(move || {
            let handles = [cancel.as_raw_handle(), change.raw()];
            while unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) }
                == WAIT_OBJECT_0 + 1
            {
                // Re-arm before signalling. Collapse the temporary name and final
                // publication into a single update on ordinary fast writes.
                if unsafe { FindNextChangeNotification(change.raw()) } == 0
                    || unsafe { WaitForSingleObject(handles[0], 35) } != WAIT_TIMEOUT
                    || signal.is_closed()
                {
                    break;
                }
                let _ = signal.try_send(());
            }
        })
        .map_err(|_| FAILED)?;
    Ok(Watch {
        events,
        stop,
        worker: Some(worker),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        time::{Duration, Instant},
    };

    #[test]
    fn two_active_surfaces_refresh_on_publish_and_drop_cancels_their_wait() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(format!(".tmp-todo-watcher-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let a = monitor(&dir).unwrap();
        let b = monitor(&dir).unwrap();
        let inbox = a.events.clone();
        assert!(inbox.is_empty() && b.events.is_empty());
        let draft = dir.join("sample.tmp");
        let file = dir.join("sample.bin");
        fs::write(&draft, b"synthetic").unwrap();
        fs::rename(draft, &file).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while (inbox.is_empty() || b.events.is_empty()) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let received = inbox.try_recv().is_ok() && b.events.try_recv().is_ok();
        drop(a);
        drop(b);
        fs::remove_file(file).unwrap();
        fs::remove_dir(dir).unwrap();
        assert!(received);
        assert!(inbox.is_closed());
    }
}
