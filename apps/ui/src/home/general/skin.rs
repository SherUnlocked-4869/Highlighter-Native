//! One static image behind the home UI. Decode outside the UI thread,
//! retaining only the scaled GPUI image, even while a slider is moving.
use super::*;
use highlighter_host::settings::skin as settings;
use image::{ImageDecoder, ImageFormat, ImageReader};
use std::{io::BufReader, sync::Arc};

const PATH: &str = "皮肤图片路径";
const TOO_LARGE: &str = "图片过大，请选择不超过 1677 万像素的图片";
const DECODE: &str = "无法解码图片，请选择有效的 PNG、JPG、WebP 或 BMP 文件";
const MAX_EDGE: u32 = 1600;

fn decode(path: &str) -> Result<image::RgbaImage, &'static str> {
    let file = settings::open_image(path)?;
    let mut reader = ImageReader::new(BufReader::new(file))
        .with_guessed_format()
        .map_err(|_| DECODE)?;
    if !matches!(
        reader.format(),
        Some(ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP | ImageFormat::Bmp)
    ) {
        return Err(DECODE);
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(32_768);
    limits.max_image_height = Some(32_768);
    limits.max_alloc = Some(80 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|_| DECODE)?;
    let (w, h) = decoder.dimensions();
    if w == 0
        || h == 0
        || u64::from(w) * u64::from(h) > 16_777_216
        || decoder.total_bytes() > 64 * 1024 * 1024
    {
        return Err(TOO_LARGE);
    }
    let orientation = decoder.orientation().ok();
    let mut picture = image::DynamicImage::from_decoder(decoder).map_err(|_| DECODE)?;
    if w.max(h) > MAX_EDGE {
        picture = picture.thumbnail(MAX_EDGE, MAX_EDGE);
    }
    if let Some(orientation) = orientation {
        picture.apply_orientation(orientation);
    }
    let mut pixels = picture.into_rgba8();
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Ok(pixels)
}

pub(super) struct Skin {
    pub(super) opacity: u32,
    field: Entity<input::TextInput>,
    saved: String,
    requested: String,
    image: Option<Arc<gpui::RenderImage>>,
    error: Option<&'static str>,
    loading: bool,
    picking: bool,
}

impl Skin {
    #[cfg(all(test, todo_view_tests))]
    pub(super) fn synthetic(w: &mut Window, cx: &mut Context<Home>) -> Self {
        Self {
            field: crate::home::fixture::compact_field(cx, w, PATH, ""),
            saved: String::new(), requested: String::new(), image: None, opacity: 0,
            error: None, loading: false, picking: false,
        }
    }

    pub(super) fn prepare() -> impl FnOnce(&mut Window, &mut Context<Home>) -> Self {
        let result = settings::path();
        let error = result.as_ref().err().copied();
        let saved = result.unwrap_or_default();
        let opacity = settings::opacity();
        move |w, cx| {
            let field = input::field(cx, w, PATH, r"D:\Pictures\skin.jpg", 0, saved.clone());
            field.update(cx, |field, _| field.compact = true);
            cx.on_blur(&field.focus_handle(cx), w, |home, w, cx| {
                let entry = home.general.skin.field.read(cx);
                if !entry.composing() {
                    let value = entry.query().trim().trim_matches('"').to_owned();
                    home.set_skin_path(value, w, cx);
                }
            })
            .detach();
            cx.on_release(|home, cx| {
                if let Some(image) = home.general.skin.image.take() {
                    cx.drop_image(image, None);
                }
            })
            .detach();
            Self {
                field,
                requested: saved.clone(),
                saved,
                error,
                opacity,
                image: None,
                loading: false,
                picking: false,
            }
        }
    }

    fn discard(&mut self, w: &mut Window, cx: &mut App) {
        if let Some(current) = self.image.take() {
            cx.drop_image(current, Some(w));
        }
    }
}

impl General {
    pub(in crate::home) fn skin_field(&self, name: &str) -> Option<&Entity<input::TextInput>> {
        match name {
            PATH => Some(&self.skin.field),
            style::NAME => Some(&self.style.field),
            _ => None,
        }
    }

    pub(in crate::home) fn background(&self) -> Option<Div> {
        let skin = &self.skin;
        skin.image
            .as_ref()
            .filter(|_| skin.opacity > 0 && !super::high_contrast())
            .map(|image| {
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .overflow_hidden()
                    .child(
                        gpui::img(image.clone())
                            .size_full()
                            .object_fit(gpui::ObjectFit::Cover)
                            .opacity(skin.opacity as f32 / 100.),
                    )
            })
    }

    pub(in crate::home) fn surface(&self, color: u32) -> gpui::Rgba {
        let mut fill = rgb(color);
        if self.skin.image.is_some() && self.skin.opacity > 0 && !super::high_contrast() {
            fill.a = 0.9;
        }
        fill
    }
}

impl Home {
    fn set_skin_path(&mut self, path: String, w: &mut Window, cx: &mut Context<Self>) {
        let skin = &mut self.general.skin;
        let path = path.strip_prefix(r"\\?\").unwrap_or(&path).to_owned();
        if path.len() > settings::MAX_PATH_BYTES {
            skin.requested = skin.saved.clone();
            skin.error = Some("图片路径过长");
            input::notify_after_edit(cx);
            return;
        }
        input::sync_text(&skin.field, &path, w, cx);
        if path.is_empty() && (!skin.saved.is_empty() || skin.error.is_some()) {
            if !settings::set_path("") {
                skin.error = Some("无法清除皮肤图片");
                input::notify_after_edit(cx);
                return;
            }
            skin.saved.clear();
        }
        skin.requested = path;
        skin.error = None;
        self.load_skin(w, cx);
        cx.notify();
    }

    pub(in crate::home) fn load_skin(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let skin = &mut self.general.skin;
        if skin.requested.is_empty() || skin.opacity == 0 {
            skin.discard(w, cx);
        }
        // Keep the previous skin until a replacement is usable. A zero-alpha
        // saved skin needs no IO, but a newly entered path is still verified.
        if skin.loading
            || skin.requested.is_empty()
            || (skin.requested == skin.saved && (skin.image.is_some() || skin.opacity == 0))
        {
            return;
        }
        skin.loading = true;
        let request = skin.requested.clone();
        cx.spawn_in(w, async move |view, cx| {
            let (path, result) = cx
                .background_spawn(async move {
                    let image = decode(&request);
                    (request, image)
                })
                .await;
            let _ = view.update_in(cx, |home, w, cx| {
                let skin = &mut home.general.skin;
                skin.loading = false;
                if skin.requested != path {
                    // Coalesce successive edits into one latest request.
                    home.load_skin(w, cx);
                } else {
                    match result {
                        Err(message) => skin.error = Some(message),
                        Ok(_) if path != skin.saved && !settings::set_path(&path) => {
                            skin.error = Some("无法保存皮肤图片路径");
                        }
                        Ok(data) => {
                            skin.discard(w, cx);
                            skin.saved = path;
                            skin.error = None;
                            if skin.opacity > 0 {
                                skin.image =
                                    Some(Arc::new(gpui::RenderImage::new([image::Frame::new(
                                        data,
                                    )])));
                            }
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn pick_skin(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.general.skin.picking {
            return;
        }
        self.general.skin.picking = true;
        let prompt = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("选择皮肤图片").into()),
        });
        cx.spawn_in(w, async move |view, cx| {
            let choice = prompt.await;
            let _ = view.update_in(cx, |home, w, cx| {
                home.general.skin.picking = false;
                match choice {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths
                            .into_iter()
                            .next()
                            .and_then(|p| p.into_os_string().into_string().ok())
                        {
                            home.set_skin_path(path, w, cx);
                        } else {
                            home.general.skin.error = Some("图片路径无法显示，请重新选择");
                        }
                    }
                    Ok(Ok(None)) => (),
                    _ => home.general.skin.error = Some("无法打开图片选择窗口"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn skin_path_row(&self, cx: &Context<Self>) -> Div {
        let skin = &self.general.skin;
        let entry = div()
            .min_w_0()
            .w(gpui::relative(0.42))
            .px(px(5.))
            .border_1()
            .rounded(edge(6.))
            .border_color(rgb(if skin.error.is_some() {
                0xc95753
            } else {
                0xd3dfec
            }))
            .bg(rgb(0xffffff))
            .capture_key_down(cx.listener(|home, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "enter" && !home.general.skin.field.read(cx).composing() {
                    w.focus(&home.focus, cx);
                    cx.stop_propagation();
                }
            }))
            .child(skin.field.clone());
        self.spot(PATH, row())
            .child(
                label(PATH, "本地 PNG、JPG、WebP 或 BMP，清空路径可移除。")
                    .when(skin.loading, |d| d.child(note("正在载入图片…")))
                    .when_some(skin.error, |d, error| {
                        d.child(note(error).text_color(rgb(0xb42318)))
                    }),
            )
            .child(entry)
            .child(
                action_button("pick-skin", tr("选择").into(), false, !skin.picking)
                    .flex_none()
                    .aria_label(tr("选择皮肤图片"))
                    .when(!skin.picking, |b| {
                        b.tab_index(0)
                            .on_click(cx.listener(|home, _, w, cx| home.pick_skin(w, cx)))
                    }),
            )
    }
}
