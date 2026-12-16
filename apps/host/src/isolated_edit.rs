//! One disposable EDIT in a newly created, noninteractive window station.
//! The GPUI process always stays on its original desktop. No window handle,
//! arbitrary instructions or user clipboard contents cross the process boundary.
use crate::ui_process::{TimedChild, UiChild};
use platform_win::session::{Ack, Kind, Pipe};
use std::{
    sync::mpsc::{Receiver, sync_channel},
    time::{Duration, Instant},
};

pub struct IsolatedEdit {
    pipe: Pipe,
    child: TimedChild,
    exited: Receiver<u32>,
    deadline: Instant,
}

impl IsolatedEdit {
    /// Called before starting GPUI. Refuse to open a panel if isolation failed.
    pub fn prepare() -> Result<Self, &'static str> {
        let deadline = Instant::now() + Duration::from_secs(20);
        let exe = std::env::current_exe()
            .and_then(|path| path.canonicalize())
            .map_err(|_| "panel executable")?;
        let helper = exe
            .with_file_name("clipboard-probe.exe")
            .canonicalize()
            .map_err(|_| "missing clipboard-probe.exe")?;
        if helper.parent() != exe.parent()
            || helper.file_name() != Some(std::ffi::OsStr::new("clipboard-probe.exe"))
        {
            return Err("unexpected EDIT helper");
        }
        let mut process =
            UiChild::spawn(&helper, &["--panel-edit"], true).map_err(|_| "start EDIT helper")?;
        let reader = process.stdout.take().ok_or("EDIT pipe reader")?;
        let writer = process.stdin.take().ok_or("EDIT pipe writer")?;
        let (tx, exited) = sync_channel(1);
        // The existing job owns the child from its creation, including any
        // stalls in station setup or the synchronous native paste operation.
        let child = process
            .expire_at(deadline, move |pid| {
                let _ = tx.send(pid);
            })
            .map_err(|_| "EDIT helper deadline")?;
        let mut pipe =
            Pipe::host(reader, writer, Kind::Panel).map_err(|_| "EDIT helper handshake")?;
        if !matches!(
            pipe.offer_text("Highlighter.Native/isolated-edit/v1"),
            Ok(Ack::Stored)
        ) || !child.running()
            || Instant::now() >= deadline
        {
            return Err("private EDIT unavailable, no clipboard fallback");
        }
        Ok(Self {
            pipe,
            child,
            exited,
            deadline,
        })
    }

    /// Consume this connection even on a broken pipe or lost acknowledgement.
    /// The caller observes OCR state on receipt, before waiting for process exit.
    pub fn deliver(
        self,
        text: &str,
    ) -> Result<impl FnOnce() -> bool + Send + 'static + use<>, &'static str> {
        let Self {
            mut pipe,
            child,
            exited,
            deadline,
        } = self;
        if text != "选区 😀\r\n第二行" || !child.running() || Instant::now() >= deadline {
            return Err("invalid EDIT sample or expired target");
        }
        if !matches!(pipe.offer_text(text), Ok(Ack::Stored)) || Instant::now() >= deadline {
            return Err("WM_PASTE receipt unconfirmed, no retry");
        }
        drop(pipe);
        Ok(move || {
            let remaining = deadline.saturating_duration_since(Instant::now());
            exited
                .recv_timeout(remaining.min(Duration::from_secs(2)))
                .ok()
                == Some(child.pid)
                && Instant::now() < deadline
                && child.succeeded()
        })
    }
}
