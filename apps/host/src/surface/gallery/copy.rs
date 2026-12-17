//! A clipboard copy has one frame and up to two independent destinations.
//! Decide before clipboard publication, enqueue only after it succeeds.
use super::*;
use std::io::Seek;
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

#[derive(Clone)]
pub(in crate::surface) struct Writes {
    source: Source,
    revision: Option<Revision>,
    history: bool,
    // None means no destination. Retain a read error until the clipboard
    // succeeds, so a broken preference never looks like a successful export.
    folder: Option<Result<PathBuf, &'static str>>,
    host: usize,
}

impl Writes {
    pub(in crate::surface) fn history(source: Source) -> Self {
        Self {
            source,
            revision: None,
            history: true,
            folder: None,
            host: 0,
        }
    }

    // Only new captures enter here. Private copies, copying an existing pin,
    // and explicitly skipped captures bypass both writes in the caller.
    pub(in crate::surface) fn for_copy(host: HWND, source: Source) -> Self {
        let folder = if crate::settings::enabled(crate::settings::AUTO_SAVE_COPY)
            && matches!(source, Source::Region | Source::Focus | Source::Canvas)
        {
            crate::settings::output::preferred().transpose()
        } else {
            None
        };
        Self {
            source,
            revision: None,
            history: enabled(),
            folder,
            host: host as usize,
        }
    }

    pub(in crate::surface) fn needed(&self) -> bool {
        self.history || self.folder.is_some()
    }

    pub(in crate::surface) fn with_revision(mut self, revision: Option<Revision>) -> Self {
        self.revision = revision;
        self
    }

    pub(in crate::surface) fn missed(&self) {
        if self.history {
            failure();
        }
        if self.folder.is_some() {
            self.save_failed();
        }
    }

    fn save_failed(&self) {
        // The capture HWND may have closed by the time the writer finishes.
        if self.host != 0 {
            unsafe {
                PostMessageW(self.host as HWND, crate::surface::modes::FAILURE, 5, 0);
            }
        }
    }

    pub(in crate::surface) fn submit(self, frame: Frame) {
        if !self.needed() {
            return;
        }
        let bytes = match &frame {
            Frame::Image(image) => image.frame().2.len(),
            Frame::Bytes(_, _, p, _) => p.len(),
        } + self.revision.as_ref().map_or(0, Revision::layer_bytes);
        let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
        pending.retain(|(_, job)| !job.is_finished());
        if pending.len() >= 2
            || pending.iter().map(|p| p.0).sum::<usize>() + bytes > 128 * 1024 * 1024
        {
            return self.missed();
        }
        let plan = self.clone();
        match thread::Builder::new()
            .name("capture-write".into())
            .spawn(move || match &frame {
                Frame::Image(image) => plan.write(image.frame(), image.alpha, false),
                Frame::Bytes(w, h, b, top) => plan.write((*w, *h, b), false, *top),
            }) {
            Ok(job) => pending.push((bytes, job)),
            Err(_) => self.missed(),
        }
    }

    fn write(self, frame: (u32, u32, &[u8]), alpha: bool, top: bool) {
        if let Some(revision) = &self.revision {
            if self.history && !matches!(revision.save(frame, alpha, top), Ok(Saved::Updated)) {
                failure();
            }
            return;
        }
        let (width, height, bytes) = frame;
        let (w, h) = (width as usize, height as usize);
        if w == 0 || h == 0 || w.saturating_mul(h) > 33_554_432 || bytes.len() != w * h * 4 {
            return self.missed();
        }
        let history = self.history && enabled();
        let mut saved = None;
        if let Some(folder) = &self.folder {
            let result = folder
                .clone()
                .and_then(export::prepare_directory)
                .and_then(|path| {
                    save::write_new_png(&path, false, history, |out| {
                        save::encode_frame(frame, alpha, top, out)
                    })
                });
            match result {
                Ok((_, file)) => saved = Some(file),
                Err(_) => self.save_failed(),
            }
        }
        if !history {
            return;
        }
        // A failed export must not suppress the history entry, and vice versa.
        let result = if let Some(mut file) = saved {
            let small = thumbnail(w, h, bytes, alpha, top);
            publish(self.source, w, h, &small, |mut out| {
                file.rewind()?;
                io::copy(&mut file, &mut out)?;
                out.flush()
            })
        } else {
            persist(self.source, frame, alpha, top)
        };
        if result.is_err() {
            failure();
        }
    }
}
