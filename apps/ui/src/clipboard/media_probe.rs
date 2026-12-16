//! Synthetic selection delivered while one Windows OCR request is active.
//! By default this uses an in-process EDIT. Explicit isolated mode can only
//! send the fixed fixture to a verified child on a separate window station.
use super::*;
use gpui::Keystroke;
use std::{cell::Cell, ptr::null_mut, time::Instant};
use windows_future::{AsyncStatus, IAsyncOperation};
use windows_sys::{Win32::Graphics::Gdi::*, core::w};

pub(super) type Request = IAsyncOperation<windows::Media::Ocr::OcrResult>;
const SAMPLE: &str = "选区 😀\r\n第二行";
const LINES: [&str; 3] = ["24680", "13579", "54321"];

fn printed() -> Result<formats::Bitmap, &'static str> {
    const W: i32 = 780;
    const H: i32 = 480;
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: 40,
            biWidth: W,
            biHeight: -H,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return Err("memory dc");
        }
        let mut bits = null_mut();
        let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let font = CreateFontW(
            -76,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET.into(),
            0,
            0,
            ANTIALIASED_QUALITY.into(),
            0,
            w!("Arial"),
        );
        let ready = !bits.is_null()
            && !font.is_null()
            && !bmp.is_null()
            && !SelectObject(dc, bmp).is_null()
            && !SelectObject(dc, font).is_null()
            && PatBlt(dc, 0, 0, W, H, WHITENESS) != 0
            && LINES.iter().enumerate().all(|(i, line)| {
                TextOutW(
                    dc,
                    74,
                    32 + 150 * i as i32,
                    platform_win::wide(line).as_ptr(),
                    line.len() as i32,
                ) != 0
            })
            && GdiFlush() != 0;
        let out = if ready {
            let mut dib = vec![0; 40];
            dib[0] = 40;
            dib[4..8].copy_from_slice(&W.to_le_bytes());
            dib[8..12].copy_from_slice(&(-H).to_le_bytes());
            dib[12] = 1;
            dib[14] = 32;
            dib.extend_from_slice(std::slice::from_raw_parts(
                bits.cast(),
                (W * H * 4) as usize,
            ));
            formats::Bitmap::from_dib(&dib)
        } else {
            Err("printed fixture")
        };
        DeleteDC(dc);
        DeleteObject(bmp);
        DeleteObject(font);
        out
    }
}

struct Check {
    start: Instant,
    image: usize,
    file: usize,
    text: usize,
    receipt: Rc<Cell<Option<bool>>>,
    isolated: Option<highlighter_host::IsolatedEdit>,
}

pub(super) fn start(
    view: Entity<Panel>,
    w: &mut Window,
    cx: &mut App,
    isolated: Option<highlighter_host::IsolatedEdit>,
) {
    if isolated.is_some() != isolated_mode() {
        std::process::exit(3);
    }
    let check = Check {
        start: Instant::now(),
        image: 0,
        file: 0,
        text: 0,
        receipt: Rc::default(),
        isolated,
    };
    let step = move |w: &mut Window, cx: &mut App| check.run(view, w, cx, 0);
    step(w, cx);
}

fn key(w: &mut Window, cx: &mut App, name: &'static str) {
    w.dispatch_keystroke(Keystroke::parse(name).unwrap(), cx);
}

impl Check {
    fn run(mut self, view: Entity<Panel>, w: &mut Window, cx: &mut App, n: u8) {
        match self.advance(&view, w, cx, n) {
            Ok(Some(next)) => {
                w.refresh();
                w.on_next_frame(move |w, cx| self.run(view, w, cx, next));
            }
            Ok(None) => {
                if isolated_mode() {
                    println!(
                        "private_edit=confirmed secondary=1 WM_PASTE=1 ocr_overlap=1 control_unchanged=1 helper_exited=1 ms={}",
                        self.start.elapsed().as_millis()
                    );
                    cx.quit();
                    return;
                }
                println!(
                    "media-probe passed secondary=1 ocr_lines=3 receipt=1 unchanged=1 preserved=1 formats=3 ms={}",
                    self.start.elapsed().as_millis()
                );
                cx.quit();
            }
            Err(reason) => {
                eprintln!("media-probe failed step={n} reason={reason}");
                if isolated_mode() {
                    std::process::exit(4);
                }
                cx.quit();
            }
        }
    }
    fn advance(
        &mut self,
        view: &Entity<Panel>,
        w: &mut Window,
        cx: &mut App,
        n: u8,
    ) -> Result<Option<u8>, &'static str> {
        if self.start.elapsed().as_secs() > 12 {
            return Err("deadline");
        }
        let v = view.read(cx);
        if !w
            .display(cx)
            .zip(cx.primary_display())
            .is_some_and(|(d, p)| d.id() != p.id())
            || v.reading
            || v.recording.is_some()
            || v.publishing
            || (isolated_mode() && w.is_window_active())
        {
            return Err("isolation");
        }
        match n {
            0 => {
                key(w, cx, "ctrl-shift-m");
                let bitmap = printed()?;
                view.update(cx, |this, cx| -> Result<(), &'static str> {
                    if !this.media {
                        return Err("media key");
                    }
                    self.file = this.history.insert(Item::new(Content::Files(vec![
                        "Z:\\samples\\虚构样本.txt".into(),
                    ]))?)?;
                    self.image = this.history.insert(Item::new(Content::Image(bitmap))?)?;
                    self.text = this.history.add(SAMPLE.into())?;
                    this.refresh(Some(self.text), cx);
                    Ok(())
                })?;
            }
            1 => {
                if v.selected != Some(self.text) || v.list.bounds_for_item(1).is_none() {
                    return Err("visible rows");
                }
                let isolated = self.isolated.take();
                if isolated_mode() && isolated.is_none() {
                    return Err("isolated EDIT ticket already consumed");
                }
                let mut local = if isolated.is_none() {
                    Some(controlled::Target::new()?)
                } else {
                    None
                };
                let (tx, rx) = async_channel::bounded::<Request>(1);
                let id = v.selected.ok_or("no selection")?;
                let image = self.image;
                let receipt = self.receipt.clone();
                let panel = view.clone();
                cx.spawn(async move |cx| {
                    let Ok(request) = rx.recv().await else {
                        receipt.set(Some(false));
                        return;
                    };
                    let before = request.Status().ok();
                    let selected = cx.update(|cx| {
                        let view = panel.read(cx);
                        let Content::Text(text) = &view.history.get(id)?.content else {return None};
                        // Dispatch only the original selected sample, during
                        // the expected preview. Reject any intervening edit.
                        (text == SAMPLE && view.preview && view.selected == Some(image)
                            && view.history.len() == 3 && !view.publishing
                            && view.recording.is_none() && !view.reading)
                            .then(|| text.clone())
                    });
                    let Some(text) = selected else {
                        receipt.set(Some(false));
                        return;
                    };
                    if let Some(target) = isolated {
                        if before != Some(AsyncStatus::Started) {
                            receipt.set(Some(false));
                            return;
                        }
                        // Blocking IPC and process teardown stay off GPUI. Take
                        // the second OCR timestamp immediately after receipt.
                        let result = cx.background_spawn(async move { target.deliver(&text) }).await;
                        let overlap = request.Status().ok() == Some(AsyncStatus::Started);
                        let Ok(finish) = result else {
                            receipt.set(Some(false));
                            return;
                        };
                        let exited = cx.background_spawn(async move { finish() }).await;
                        println!("private_edit_ack=true ocr_started_both_sides={overlap} helper_exited={exited}");
                        receipt.set(Some(overlap && exited));
                        return;
                    }
                    let ack = local.as_mut().is_some_and(|target| target.deliver(&text).is_ok());
                    let after = request.Status().ok();
                    let overlap =
                        before == Some(AsyncStatus::Started) && after == Some(AsyncStatus::Started);
                    println!("owned_edit ack={ack} ocr_started_both_sides={overlap}");
                    receipt.set(Some(ack && overlap));
                })
                .detach();
                view.update(cx, |this, _| this.on_ocr = Some(tx));
                key(w, cx, "down");
                key(w, cx, "ctrl-p");
            }
            2 => {
                if v.selected != Some(self.image) || !v.preview {
                    return Err("image preview");
                }
                if v.large.is_none() && v.scaling.current(Some(self.image), v.preview_revision) {
                    return Ok(Some(2));
                }
                if v.large.is_none() {
                    return Err("missing image preview");
                }
                view.update(cx, |this, cx| this.recognize(self.image, cx));
            }
            3 => {
                if v.recognition.busy() || (isolated_mode() && self.receipt.get().is_none()) {
                    return Ok(Some(3));
                }
                let text = v.extracted.as_ref().ok_or("recognition")?;
                if text.split_whitespace().collect::<String>() != LINES.concat()
                    || text.lines().count() != 3
                {
                    return Err("ocr mismatch");
                }
                if self.receipt.get() != Some(true) {
                    return Err("receipt or concurrency");
                }
                view.update(cx, |this, cx| this.keep_text(self.image, cx));
            }
            4 => {
                if v.history.len() != 4 || v.large.is_some() || v.history.get(self.image).is_none()
                {
                    return Err("retain source");
                }
                for id in [self.file, self.image, self.text] {
                    let item = v.history.get(id).ok_or("missing format")?;
                    drop(native::prepare(&item.content)?);
                }
                view.update(cx, |this, cx| {
                    this.refresh(Some(self.file), cx);
                    this.toggle_preview(cx);
                });
            }
            _ => {
                if !v.preview || v.selected != Some(self.file) || v.large.is_some() {
                    return Err("file preview");
                }
                return Ok(None);
            }
        }
        Ok(Some(n + 1))
    }
}
