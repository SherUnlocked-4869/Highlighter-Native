//! OCR is a user action on one in-memory bitmap. No file or clipboard access.
use super::preview::{Completion, Request};
use super::*;
use highlighter_host::{local_ocr::Options, settings};
use std::sync::atomic::{AtomicBool, Ordering};

fn check_cancel(cancel: &AtomicBool) -> Result<(), &'static str> {
    if cancel.load(Ordering::Acquire) {
        return Err("识别已取消");
    }
    Ok(())
}

fn recognize_bitmap(
    content: Content,
    cancel: &AtomicBool,
    #[cfg(feature = "input-probe")] on_ocr: Option<async_channel::Sender<media_probe::Request>>,
) -> Result<String, &'static str> {
    check_cancel(cancel)?;
    if !highlighter_host::settings::enabled(highlighter_host::settings::OCR) {
        return Err("请在「设置 → 文字识别」启用文字识别");
    }
    // Archived originals may require decryption. Only materialize the one
    // running request, and check again before handing its pixels to OCR.
    let image = content.original()?;
    drop(content);
    check_cancel(cancel)?;
    #[cfg(feature = "input-probe")]
    if let Some(tx) = on_ocr {
        return recognize_tracked(image, cancel, tx);
    }
    let (width, height) = (image.width(), image.height());
    let lines = highlighter_host::local_ocr::recognize_bgra(
        width,
        height,
        image.pixels(),
        false, // Bitmap normalizes both clipboard and screenshot rows to top-down.
        [0, 0, width, height],
        cancel,
    )
    .map_err(|reason| match reason {
        "识字失败，原图已保留" => "本机识别失败，原图已保留",
        "超过本机识别尺寸限制" => "超过本机识别尺寸限制，请缩小截图范围",
        "文字过多，请缩小识字范围" => "识别文字超长，请缩小范围",
        "文字过长或格式异常" => "文字超长或格式异常，原图已保留",
        other => other,
    })?;
    drop(image);
    collect_text(lines.into_iter().map(|line| Ok(line.text)), cancel)
}

fn collect_text(
    lines: impl Iterator<Item = Result<String, &'static str>>,
    cancel: &AtomicBool,
) -> Result<String, &'static str> {
    let mut text = String::new();
    for (n, line) in lines.enumerate() {
        check_cancel(cancel)?;
        let line = line?;
        if n > 0 {
            text.push_str("\r\n");
        }
        if text.len().saturating_add(line.len()) > 3 * 32768 {
            return Err("识别文字超长，请缩小范围");
        }
        text.push_str(&line);
    }
    if text.trim().is_empty() {
        return Ok(String::new());
    }
    if text.contains('\0') || text.encode_utf16().count() > 32768 {
        return Err("文字超长或格式异常，原图已保留");
    }
    Ok(text)
}

// The existing overlap hook needs the live WinRT operation handle. No
// production path, or feature build without that hook, needs a second engine.
#[cfg(feature = "input-probe")]
fn recognize_tracked(
    image: formats::Bitmap,
    cancel: &AtomicBool,
    tx: async_channel::Sender<media_probe::Request>,
) -> Result<String, &'static str> {
    use windows::{
        Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
        Media::Ocr::OcrEngine,
        Storage::Streams::DataWriter,
        Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    };
    struct Runtime;
    impl Drop for Runtime {
        fn drop(&mut self) {
            unsafe {
                RoUninitialize();
            }
        }
    }

    const ERROR: &str = "本机识别失败，原图已保留";
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED).map_err(|_| ERROR)?;
    }
    let _runtime = Runtime;
    let engine = OcrEngine::TryCreateFromUserProfileLanguages()
        .map_err(|_| "未找到可用的 Windows OCR 语言")?;
    let limit = OcrEngine::MaxImageDimension().map_err(|_| ERROR)?;
    let (width, height) = (image.width(), image.height());
    if width.max(height) > limit {
        return Err("超过本机识别尺寸限制，请缩小截图范围");
    }
    let data = DataWriter::new().map_err(|_| ERROR)?;
    let mut gray = vec![0; width as usize];
    for row in image.pixels().chunks_exact(width as usize * 4) {
        check_cancel(cancel)?;
        for (v, &[b, g, r, _]) in gray.iter_mut().zip(row.as_chunks::<4>().0) {
            *v = ((u32::from(r) * 77 + u32::from(g) * 150 + u32::from(b) * 29 + 128) >> 8) as u8;
        }
        data.WriteBytes(&gray).map_err(|_| ERROR)?;
    }
    drop(image);
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &data.DetachBuffer().map_err(|_| ERROR)?,
        BitmapPixelFormat::Gray8,
        width as i32,
        height as i32,
    )
    .map_err(|_| ERROR)?;
    check_cancel(cancel)?;
    let request = engine.RecognizeAsync(&bitmap).map_err(|_| ERROR)?;
    let _ = tx.try_send(request.clone());
    drop(tx);
    let result = request.join().map_err(|_| ERROR)?;
    let lines = result.Lines().map_err(|_| ERROR)?;
    let count = lines.Size().map_err(|_| ERROR)?;
    collect_text(
        (0..count).map(|n| {
            lines
                .GetAt(n)
                .and_then(|v| v.Text())
                .map(|text| text.to_string())
                .map_err(|_| ERROR)
        }),
        cancel,
    )
}

impl Panel {
    fn show_result(&mut self, text: Option<Arc<str>>, cx: &mut Context<Self>) {
        let from_preview = self.preview;
        self.invalidate_intent();
        if !from_preview {
            // Direct tile actions have no picture preview underneath. Give the
            // result its own revision without starting a second image decode.
            self.preview_revision += 1;
            self.preview = true;
        }
        self.sheet = sheet::Sheet::default();
        self.sheet.initial_status = self.status;
        self.sheet.ocr = Some(from_preview);
        self.nav.scroll = gpui::ScrollHandle::new();
        self.extracted = text;
        self.ocr_note = None;
        cx.notify();
    }

    pub(super) fn recognize(&mut self, id: usize, cx: &mut Context<Self>) {
        if self.selected != Some(id)
            || self.sheet.ocr.is_some()
            || self.recognition.current(Some(id), self.preview_revision)
        {
            return;
        }
        self.confirming = false;
        self.ocr_note = None;
        if !settings::enabled(settings::OCR) {
            let reason = "请在「设置 → 文字识别」启用文字识别";
            if self.preview {
                self.ocr_note = Some(reason);
            } else {
                self.status = reason;
            }
            cx.notify();
            return;
        }
        if let Some(text) = self.history.cached_ocr(id, Options::load().recognition_key()) {
            self.show_result(Some(text), cx);
            return;
        }
        self.run_ocr(
            Request {
                id,
                revision: self.preview_revision,
            },
            cx,
        );
    }

    fn run_ocr(&mut self, request: Request, cx: &mut Context<Self>) {
        let Some(item) = self.history.get(request.id).filter(|v| v.content.image()) else {
            return;
        };
        let start = self.recognition.start_or_queue(request);
        cx.notify();
        if !start {
            return;
        }
        let list_intent = (!self.preview).then_some(self.intent);
        let image = item.content.clone();
        let key = Options::load().recognition_key();
        let cancel = self.recognition.cancel_on_change();
        #[cfg(feature = "input-probe")]
        let on_ocr = self.on_ocr.take();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    recognize_bitmap(
                        image,
                        &cancel,
                        #[cfg(feature = "input-probe")]
                        on_ocr,
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                // Keep the list usable during recognition. Never replace a new
                // selection, a later query or a new window session with old text.
                let same_tile = list_intent == Some(this.intent)
                    && !this.parked
                    && !this.preview
                    && this.selected == Some(request.id)
                    && this.preview_revision == request.revision
                    && !this.publishing
                    && this.pending_copy.is_none()
                    && this.search_ready(cx);
                let visible = if same_tile {
                    Some(request)
                } else {
                    this.visible_preview()
                }
                .filter(|next| this.history.get(next.id).is_some_and(|v| v.content.image()));
                cx.notify();
                // A completed result can satisfy an explicit re-request for
                // the same bitmap. Never reuse a cancellation or an error.
                let completion = if result.is_ok() {
                    this.recognition.finish_ocr(request, visible)
                } else {
                    this.recognition.finish(request, visible)
                };
                match completion {
                    Completion::Ignore => return,
                    Completion::Start(next) => return this.run_ocr(next, cx),
                    Completion::Display => match result {
                        Ok(text) => {
                            let text = (!text.is_empty()).then(|| Arc::<str>::from(text));
                            if Options::load().recognition_key() == key {
                                this.history.replace_ocr(request.id, key, text.clone());
                            }
                            this.show_result(text, cx);
                            if !this.parked {
                                let focus = this.nav.handle(Stop::History).clone();
                                let _ = this.window.update(cx, |_, w, cx| w.focus(&focus, cx));
                            }
                        }
                        Err(reason) if this.preview => this.ocr_note = Some(reason),
                        Err(reason) => this.status = reason,
                    },
                }
            });
        })
        .detach();
    }
    pub(super) fn keep_text(&mut self, id: usize, cx: &mut Context<Self>) {
        if !self.preview || self.selected != Some(id) || self.sheet.saving.is_some() {
            return;
        }
        let Some(text) = &self.extracted else {
            return;
        };
        let text = text.clone();
        let revision = self.preview_revision;
        self.sheet.saving = Some(cx.spawn(async move |panel, cx| {
            let mut prepared = cx
                .background_spawn(async move { Item::new(Content::Text(text.to_string())) })
                .await;
            if let Ok(item) = &mut prepared {
                item.verify_duplicate(&panel, cx).await;
            }
            let _ = panel.update(cx, |this, cx| {
                if this.preview_revision != revision || this.selected != Some(id) || !this.preview {
                    return;
                }
                this.sheet.saving.take();
                this.store_text(id, prepared, cx);
            });
        }));
    }
    fn store_text(
        &mut self,
        id: usize,
        prepared: Result<Item, &'static str>,
        cx: &mut Context<Self>,
    ) {
        match prepared.and_then(|item| self.history.insert_preserving(item, Some(id))) {
            Ok(new_id) => {
                self.refresh(Some(new_id), cx);
                self.status = if self.selected == Some(new_id) {
                    "已另存文字，原图已保留"
                } else {
                    "已收录文字，切到全部并清空搜索词可查看"
                };
            }
            Err(reason) => self.status = reason,
        }
        cx.notify();
    }
}
