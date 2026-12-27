//! One background reader/decoder per search window. Cancelling a GPUI task
//! does not stop a synchronous codec, so only its completion frees the slot.
mod find;
mod image;
mod view;

use super::{Context, Search, search};
use highlighter_host::local_search::Preview;
use gpui::{AppContext, RenderImage};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub(super) struct PreviewState {
    name: String,
    path: String,
    loading: bool,
    payload: Option<Preview>,
    image: Option<Arc<RenderImage>>,
    pretty: bool,
    find: Option<find::Find>,
    scroll: gpui::ScrollHandle,
}

#[derive(Default)]
pub(super) struct Jobs {
    active: Option<Arc<AtomicBool>>,
    pending: Option<String>,
    size: (u32, u32),
}

struct Job {
    path: String,
    size: (u32, u32),
    cancelled: Arc<AtomicBool>,
}

impl Jobs {
    pub(super) fn set_viewport(&mut self, width: f32, height: f32, scale: f32) {
        // Leave room for the title, status bar, preview header/footer and padding.
        let pixels = |logical: f32| (logical * scale).ceil().clamp(1., 2048.) as u32;
        self.size = (pixels(width - 50.), pixels(height - 216.));
    }

    fn cancel(&mut self) {
        self.pending = None;
        if let Some(flag) = &self.active {
            flag.store(true, Ordering::Relaxed);
        }
    }

    fn request(&mut self, path: String) -> Option<Job> {
        self.cancel();
        self.pending = Some(path);
        self.next()
    }

    fn next(&mut self) -> Option<Job> {
        if self.active.is_some() {
            return None;
        }
        let path = self.pending.take()?;
        let cancelled = Arc::new(AtomicBool::new(false));
        self.active = Some(cancelled.clone());
        Some(Job {
            path,
            size: self.size,
            cancelled,
        })
    }

    fn finish(&mut self) -> bool {
        self.active
            .take()
            .is_some_and(|flag| !flag.load(Ordering::Relaxed))
    }
}

impl Drop for Jobs {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Job {
    fn run(self) -> (Preview, Option<Arc<RenderImage>>) {
        if self.cancelled.load(Ordering::Relaxed) {
            return (Preview::default(), None);
        }
        self.prepare(search::preview_file(&self.path))
    }

    fn prepare(&self, mut payload: Preview) -> (Preview, Option<Arc<RenderImage>>) {
        // Match exactly what is rendered, including expanded code tabs.
        if payload.kind == "code" && payload.text.contains('\t') {
            payload.text = payload.text.replace('\t', "    ");
        }
        let image = payload.image.take().and_then(|bytes| {
            // No encoded data enters GPUI's asset cache or the window state.
            match image::decode(&payload.extension, &bytes, self.size, &self.cancelled) {
                Ok(image) => Some(Arc::new(image)),
                Err(reason) => {
                    payload.kind = "info";
                    payload.reason = Some(reason);
                    None
                }
            }
        });
        (payload, image)
    }
}

impl Search {
    fn release_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(image) = self.preview.take().and_then(|state| state.image) {
            cx.drop_image(image, None);
        }
    }

    pub(super) fn close_preview(&mut self, cx: &mut Context<Self>) {
        self.preview_jobs.cancel();
        self.release_preview(cx);
        cx.notify();
    }

    pub(super) fn start_preview(&mut self, index: usize, cx: &mut Context<Self>) {
        self.release_preview(cx);
        let Some(item) = self.results.get(index) else {
            self.close_preview(cx);
            return;
        };
        self.preview = Some(PreviewState {
            name: item.name.clone(),
            path: item.full_path.clone(),
            loading: true,
            payload: None,
            image: None,
            pretty: false,
            find: None,
            scroll: Default::default(),
        });
        let first = self.preview_jobs.request(item.full_path.clone());
        cx.notify();
        let Some(mut job) = first else { return };
        cx.spawn(async move |this, cx| {
            loop {
                let (payload, image) = cx.background_spawn(async move { job.run() }).await;
                let Ok(Some(next)) = this.update(cx, |this, cx| {
                    if this.preview_jobs.finish()
                        && let Some(preview) = this.preview.as_mut()
                    {
                        preview.loading = false;
                        preview.payload = Some(payload);
                        preview.image = image;
                        cx.notify();
                    }
                    this.preview_jobs.next()
                }) else {
                    break;
                };
                job = next;
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_and_metadata_fallback_both_release_encoded_bytes() {
        let mut jobs = Jobs::default();
        jobs.set_viewport(668., 620., 1.25);
        let job = jobs.request("sample.svg".into()).unwrap();
        for (width, expected) in [(64, None), (16_385, Some("image-too-large"))] {
            let svg =
                format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="8"/>"#);
            let (payload, image) = job.prepare(Preview {
                ok: true,
                kind: "image",
                extension: "svg".into(),
                path: job.path.clone(),
                image: Some(svg.into_bytes()),
                ..Default::default()
            });
            assert_eq!(payload.path, job.path);
            assert_eq!(
                payload.kind,
                if expected.is_none() { "image" } else { "info" }
            );
            assert_eq!(payload.reason, expected);
            assert_eq!(image.is_some(), expected.is_none());
            assert!(payload.image.is_none());
        }
    }

    #[test]
    fn switch_close_and_reopen_only_accept_latest() {
        let mut jobs = Jobs::default();
        jobs.set_viewport(668., 620., 1.25);
        let first = jobs.request("first".into()).unwrap();
        assert_eq!(first.size, (773, 505));
        for i in 1..=50 {
            assert!(jobs.request(i.to_string()).is_none());
        }
        assert!(first.cancelled.load(Ordering::Relaxed));
        assert!(!jobs.finish());
        let second = jobs.next().unwrap();
        assert_eq!(second.path, "50");
        assert!(jobs.request("queued".into()).is_none());
        jobs.cancel();
        assert!(second.cancelled.load(Ordering::Relaxed));
        assert!(jobs.pending.is_none());
        assert!(jobs.request("reopened".into()).is_none());
        assert!(!jobs.finish());
        assert_eq!(jobs.next().unwrap().path, "reopened");
        assert!(jobs.finish());
        assert!(jobs.next().is_none());
    }

    #[test]
    fn closed_window_cancels_active_and_discards_late_results() {
        let mut jobs = Jobs::default();
        let first = jobs.request("first".into()).unwrap();
        jobs.cancel();
        assert!(first.cancelled.load(Ordering::Relaxed));
        assert!(!jobs.finish());
        assert!(jobs.next().is_none());
        let last = jobs.request("last".into()).unwrap();
        drop(jobs);
        assert!(last.cancelled.load(Ordering::Relaxed));
    }
}
