//! Locate an explicitly attached source. Never execute an attached file or
//! decode an arbitrary path supplied by a task. Media stays in this overlay.
use super::*;
use gpui::EventEmitter;
use model::{
    Reference,
    ingress::{self, Media},
};
use platform_win::locale::{tr, tr_error};
use std::{
    io::Cursor,
    ptr::{null, null_mut},
    sync::atomic::{AtomicBool, Ordering},
};
use windows_sys::Win32::UI::{
    Controls::Dialogs::*,
    Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems, ShellExecuteW},
    WindowsAndMessaging::SW_SHOWNORMAL,
};

pub(crate) fn pick_file(w: &mut Window) -> Result<Option<Reference>, String> {
    let mut path = vec![0u16; 32_768];
    let title = platform_win::wide(tr("关联本地文件"));
    let filter = platform_win::wide(&format!("{}\0*.*\0", tr("所有文件")));
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as _,
        hwndOwner: home::handle(w).unwrap_or(null_mut()),
        lpstrTitle: title.as_ptr(),
        lpstrFilter: filter.as_ptr(),
        nFilterIndex: 1,
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as _,
        Flags: OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_EXPLORER
            | OFN_HIDEREADONLY
            | OFN_DONTADDTORECENT
            | OFN_NODEREFERENCELINKS,
        ..Default::default()
    };
    if unsafe { GetOpenFileNameW(&mut dialog) } == 0 {
        return if unsafe { CommDlgExtendedError() } == 0 {
            Ok(None)
        } else {
            Err("无法选择文件，请稍后重试。".into())
        };
    }
    let end = path.iter().position(|c| *c == 0).ok_or("文件路径过长")?;
    let target = String::from_utf16(&path[..end]).map_err(|_| "无法读取文件路径")?;
    ingress::local_file(&target)?;
    Ok(Some(Reference {
        kind: "文件".into(),
        target,
        offset_ms: None,
    }))
}

pub(crate) fn locate(reference: &Reference, w: &mut Window, _: &mut App) -> Result<(), String> {
    match (reference.kind.as_str(), reference.offset_ms) {
        ("网址", None) => {
            let url =
                ingress::web_address(&reference.target).ok_or("仅支持完整的 HTTP 或 HTTPS 网址")?;
            let wide = platform_win::wide(&url.target);
            let opened = unsafe {
                ShellExecuteW(
                    home::handle(w).unwrap_or(null_mut()),
                    windows_sys::core::w!("open"),
                    wide.as_ptr(),
                    null(),
                    null(),
                    SW_SHOWNORMAL,
                )
            };
            if opened as isize <= 32 {
                return Err("无法使用默认浏览器打开网址。".into());
            }
            Ok(())
        }
        ("文件", None) => {
            ingress::local_file(&reference.target)?;
            let path = platform_win::wide(&reference.target);
            unsafe {
                let item = ILCreateFromPathW(path.as_ptr());
                if item.is_null() {
                    return Err("文件已无法定位。".into());
                }
                let status = SHOpenFolderAndSelectItems(item, 0, null(), 0);
                ILFree(item);
                if status < 0 {
                    return Err("无法在资源管理器中定位文件。".into());
                }
            }
            Ok(())
        }
        _ => Err("来源引用无效，待办仍保留。".into()),
    }
}

struct Closed;
pub(super) struct Preview {
    pub(super) focus: FocusHandle,
    zoom_focus: FocusHandle,
    close_focus: FocusHandle,
    title: String,
    caption: String,
    pixels: Option<Arc<gpui::RenderImage>>,
    failed: bool,
    zoom: bool,
}

impl EventEmitter<Closed> for Preview {}

impl Page {
    pub(super) fn open_reference(
        &mut self,
        reference: &Reference,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.source_preview.is_some() {
            return;
        }
        if !matches!(reference.kind.as_str(), "截图历史" | "录屏标记") {
            if let Err(reason) = locate(reference, w, cx) {
                self.fail(tr_error(&reason), cx);
            }
            return;
        }
        let preview = cx.new(|cx| Preview::new(reference.clone(), w, cx));
        cx.subscribe_in(&preview, w, |this, _, _: &Closed, w, cx| {
            this.source_preview = None;
            w.focus(&this.focus, cx);
            this.show_request(w, cx);
            cx.notify();
        })
        .detach();
        self.source_preview = Some(preview);
        cx.notify();
    }
}

fn frame(png: Vec<u8>) -> Result<image::RgbaImage, &'static str> {
    use image::ImageDecoder;
    const BAD: &str = "无法显示原片画面";
    let mut reader = image::ImageReader::with_format(Cursor::new(png), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(96 * 1024 * 1024);
    limits.max_image_width = Some(32_768);
    limits.max_image_height = Some(32_768);
    reader.limits(limits);
    let decoder = reader.into_decoder().map_err(|_| BAD)?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > 9_437_184 {
        return Err("原片画面过大，无法预览");
    }
    let mut frame = image::DynamicImage::from_decoder(decoder)
        .map_err(|_| BAD)?
        .into_rgba8();
    for pixel in frame.pixels_mut() {
        pixel.0.swap(0, 2);
        pixel[3] = 255;
    }
    Ok(frame)
}

fn load(
    reference: Reference,
    stop: Arc<AtomicBool>,
) -> Result<(image::RgbaImage, String), &'static str> {
    let cancelled = || stop.load(Ordering::Relaxed);
    let media = ingress::preview(&reference, cancelled)?;
    if cancelled() {
        return Err("已关闭预览");
    }
    match media {
        Media::Screenshot {
            width,
            height,
            pixels,
            caption,
        } => {
            let pixels =
                image::RgbaImage::from_raw(width, height, pixels).ok_or("无法显示该截图")?;
            Ok((pixels, caption))
        }
        Media::Marker { png, at } => {
            let label = format!(
                "{} · {:02}:{:02}:{:02}.{:03}",
                tr("原片"),
                at / 3_600_000,
                at / 60_000 % 60,
                at / 1_000 % 60,
                at % 1_000
            );
            Ok((frame(png)?, label))
        }
    }
}

impl Preview {
    fn new(reference: Reference, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        w.focus(&focus, cx);
        let title = tr(&reference.kind).to_owned();
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        cx.on_release(move |this, cx| {
            cancel.store(true, Ordering::Relaxed);
            if let Some(image) = this.pixels.take() {
                cx.drop_image(image, None);
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { load(reference, stop) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((image, caption)) => {
                        this.pixels =
                            Some(Arc::new(gpui::RenderImage::new([image::Frame::new(image)])));
                        this.caption = caption;
                    }
                    Err(message) => {
                        this.failed = true;
                        let reason = tr_error(message);
                        this.caption = platform_win::tr_format!(
                            "{reason}。待办仍保留。",
                            "{reason}. The task is unchanged.",
                            "{reason}。待辦仍保留。"
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
        Self {
            focus,
            zoom_focus: cx.focus_handle().tab_index(0).tab_stop(true),
            close_focus: cx.focus_handle().tab_index(0).tab_stop(true),
            title,
            caption: tr("正在定位来源…").into(),
            pixels: None,
            failed: false,
            zoom: false,
        }
    }
}

impl Render for Preview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = colors();
        let head = row()
            .h(px(44.))
            .px(px(12.))
            .flex_none()
            .gap(px(8.))
            .child(bold(self.title.clone()).flex_none())
            .child(fill())
            .when(self.pixels.is_some(), |d| {
                d.child(
                    button(
                        "source-zoom",
                        if self.zoom { "适应窗口" } else { "放大" },
                        "\u{e71e}",
                    )
                    .track_focus(&self.zoom_focus)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.zoom ^= true;
                        cx.notify();
                    })),
                )
            })
            .child(
                small("source-close", "关闭", "\u{e711}")
                    .track_focus(&self.close_focus)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Closed))),
            );
        let body = div()
            .id("source-media")
            .min_h_0()
            .flex_1()
            .bg(rgb(c.canvas))
            .map(|d| {
                if let Some(image) = &self.pixels {
                    let pixels = gpui::img(image.clone()).object_fit(gpui::ObjectFit::Contain);
                    if self.zoom {
                        d.overflow_scroll()
                            .child(pixels.w(gpui::relative(2.)).h(gpui::relative(2.)))
                    } else {
                        d.overflow_hidden().child(pixels.size_full())
                    }
                } else {
                    d.flex()
                        .justify_center()
                        .items_center()
                        .p(px(16.))
                        .text_color(rgb(if self.failed { c.danger } else { c.secondary }))
                        .child(self.caption.clone())
                }
            });
        veil()
            .id("source-preview")
            .tab_group()
            .role(Role::Dialog)
            .aria_label(self.title.clone())
            .track_focus(&self.focus)
            .flex()
            .items_center()
            .justify_center()
            .p(px(10.))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, w, cx| {
                cx.stop_propagation();
                if event.is_held {
                    return;
                }
                let mods = event.keystroke.modifiers;
                match event.keystroke.key.as_str() {
                    "escape" => cx.emit(Closed),
                    "tab" if !mods.control && !mods.alt && !mods.platform => {
                        // Only Close is available while loading or after failure.
                        // Once loaded, Tab in either direction cycles the two buttons.
                        let zoom = this.pixels.is_some()
                            && (this.close_focus.is_focused(w)
                                || (this.focus.is_focused(w) && !mods.shift));
                        w.focus(
                            if zoom {
                                &this.zoom_focus
                            } else {
                                &this.close_focus
                            },
                            cx,
                        );
                    }
                    _ => (),
                }
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(
                crate::home::popup::dialog(column()).overflow_hidden()
                    .size_full()
                    .max_w(px(1200.))
                    .max_h(px(900.))
                    .child(head)
                    .child(body)
                    .when(self.pixels.is_some(), |d| {
                        d.child(muted(self.caption.clone()).flex_none().p(px(10.)))
                    }),
            )
    }
}

#[test]
fn source_still_is_bgra_and_invalid_data_does_not_render() {
    let rgba = image::RgbaImage::from_pixel(2, 1, image::Rgba([12, 24, 48, 255]));
    let mut png = Cursor::new(Vec::new());
    rgba.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let still = frame(png.into_inner()).unwrap();
    assert_eq!(still.get_pixel(1, 0).0, [48, 24, 12, 255]);
    assert!(frame(vec![0; 32]).is_err());
}
