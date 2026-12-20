//! Only a finished pin can be shared. Its source is the flattened, redacted
//! crop used by OCR, independent of the position, zoom or visible viewport.
use super::*;
use crate::{
    comparison::image::{self, ImageRef},
    ui_process::UiChild,
};
use std::{io, os::windows::io::OwnedHandle};

pub(super) struct Snapshot {
    mapping: OwnedHandle,
    width: u32,
    height: u32,
}

impl Snapshot {
    pub(super) fn share(&self, child: &UiChild) -> io::Result<ImageRef> {
        Ok(ImageRef {
            handle: child.share_readonly_mapping(&self.mapping)?,
            width: self.width,
            height: self.height,
        })
    }
}

pub(super) fn capture(hwnd: HWND) -> io::Result<Snapshot> {
    CANVASES.with_borrow(|all| {
        let canvas = all.get(&hwnd).ok_or(io::ErrorKind::NotFound)?;
        capture_pin(canvas)
    })
}

fn capture_pin(canvas: &Canvas) -> io::Result<Snapshot> {
    let a = canvas.selection;
    if !canvas.pinned || !canvas.pass.interactive() || a.x < 0 || a.y < 0 || a.w <= 0 || a.h <= 0 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // Do not assume the selected bitmap is the source DIB or trust the
    // window rectangle. A clipped BitBlt may otherwise return success.
    let mut bitmap = BITMAP::default();
    let size = size_of::<BITMAP>() as i32;
    if unsafe {
        GetCurrentObject(canvas.dc, OBJ_BITMAP as u32) != canvas.bmp
            || GetObjectW(canvas.bmp, size, (&raw mut bitmap).cast()) != size
    } || a.x.checked_add(a.w).is_none_or(|end| end > bitmap.bmWidth)
        || a.y.checked_add(a.h).is_none_or(|end| end > bitmap.bmHeight)
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let (width, height) = (a.w as u32, a.h as u32);
    let mapping = image::create(width, height, |mapping, offset| {
        draw(canvas, mapping, offset)
    })?;
    Ok(Snapshot {
        mapping,
        width,
        height,
    })
}

struct Target(HDC, HBITMAP);
impl Drop for Target {
    fn drop(&mut self) {
        unsafe {
            if !self.0.is_null() {
                DeleteDC(self.0);
            }
            if !self.1.is_null() {
                DeleteObject(self.1);
            }
        }
    }
}

// The destination DIB lives directly in the anonymous section. Never create
// another full-size intermediate bitmap or copy the pin's editable history.
fn draw(canvas: &Canvas, mapping: HANDLE, offset: u32) -> io::Result<()> {
    let Area { w, h, .. } = canvas.selection;
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let mut bits = null_mut();
        let mut target = Target(CreateCompatibleDC(canvas.dc), null_mut());
        if target.0.is_null() {
            return Err(io::Error::last_os_error());
        }
        target.1 = CreateDIBSection(target.0, &info, DIB_RGB_COLORS, &mut bits, mapping, offset);
        if target.1.is_null() || bits.is_null() {
            return Err(io::Error::last_os_error());
        }
        let old = SelectObject(target.0, target.1);
        if old.is_null() {
            return Err(io::Error::last_os_error());
        }
        // Same crop path as OCR's Snapshot::render. It also flattens any
        // remaining annotations, with solid masks painted last.
        let copied = canvas.draw(target.0, true);
        let detached = SelectObject(target.0, old) == target.1;
        if GdiFlush() == 0 || !copied || !detached {
            return Err(io::Error::last_os_error());
        }
        // BI_RGB does not define alpha after a blit. Match OCR's white
        // background for premultiplied pins and normalize all alpha to 255.
        let count = w as usize * h as usize;
        if canvas.premultiplied {
            for pixel in std::slice::from_raw_parts_mut(bits.cast::<[u8; 4]>(), count) {
                let white = 255 - pixel[3];
                for channel in &mut pixel[..3] {
                    *channel = channel.saturating_add(white);
                }
                pixel[3] = 255;
            }
        } else {
            for pixel in std::slice::from_raw_parts_mut(bits.cast::<u32>(), count) {
                *pixel |= 0xff00_0000;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::comparison::{Request, Update};
    use std::io::{Read, Write};
    use std::os::windows::io::IntoRawHandle;

    // Synthetic pixels only. Neither a desktop DC nor a window is opened.
    fn sample(bottom_up: bool) -> Canvas {
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            assert!(!dc.is_null());
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: 4,
                    biHeight: if bottom_up { 4 } else { -4 },
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = null_mut();
            let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            assert!(!bits.is_null());
            let old = SelectObject(dc, bmp);
            assert!(!old.is_null());
            for i in 0..16 {
                let v = i as u8;
                bits.cast::<[u8; 4]>()
                    .add(i)
                    .write([v, 20 + v, 40 + v, 128]);
            }
            Canvas {
                dc,
                bmp,
                old,
                screen: Area {
                    x: -1200,
                    y: 80,
                    w: 1,
                    h: 1,
                },
                selection: Area {
                    x: 1,
                    y: 1,
                    w: 2,
                    h: 2,
                },
                zoom: zoom::Zoom::default(),
                notices: Notices::default(),
                anchor: None,
                smart: None,
                editor: Editor::default(),
                output_panel: None,
                premultiplied: false,
                editing: true,
                pinned: true,
                pass: pin::Mode::default(),
                caption: vec![],
                paints: 0,
            }
        }
    }

    fn receive(snapshot: Snapshot) -> image::Image {
        image::Image::open(ImageRef {
            handle: snapshot.mapping.into_raw_handle() as usize,
            width: snapshot.width,
            height: snapshot.height,
        })
        .unwrap()
    }

    // Exercise DuplicateHandle into a second process and the byte stream
    // without starting a desktop UI. The test binary is not a product host,
    // so this tests framing and pixels, not the installed peer identity.
    #[test]
    #[ignore = "only spawned as the subprocess of review_mapping_crosses_processes"]
    fn read_synthetic_review() {
        if !std::env::args().any(|v| v == "--exact") {
            return;
        }
        let mut input = io::stdin().lock();
        let mut header = [0u8; 4];
        input.read_exact(&mut header).unwrap();
        assert_eq!(&header, platform_win::session::PARAGRAPH_PROTOCOL);
        let Update::Open { image, rect, .. } = Update::receive(&mut input).unwrap() else {
            panic!()
        };
        assert_eq!(rect, [-1400, 100, -300, 890]);
        let image = image::Image::open(image).unwrap();
        assert_eq!(&image.pixels()[..4], &[5, 25, 45, 255]);
        assert_eq!(&image.pixels()[12..], &[10, 30, 50, 255]);
        Request::Ready(12345)
            .send(&mut io::stdout().lock())
            .unwrap();
    }

    #[test]
    fn review_mapping_crosses_processes() {
        let mut child = UiChild::spawn(
            &std::env::current_exe().unwrap(),
            &[
                "--exact",
                "surface::ocr::snapshot::tests::read_synthetic_review",
                "--ignored",
            ],
            true,
        )
        .unwrap();
        let snapshot = capture_pin(&sample(false)).unwrap();
        let image = snapshot.share(&child).unwrap();
        drop(snapshot);
        let mut pipe = child.stdin.take().unwrap();
        pipe.write_all(platform_win::session::PARAGRAPH_PROTOCOL)
            .unwrap();
        Update::Open {
            owner: 1,
            image,
            rect: [-1400, 100, -300, 890],
            activate: false,
            resume: None,
            active: 0,
            items: vec![],
            error: None,
        }
        .send(&mut pipe)
        .unwrap();
        drop(pipe);
        assert!(child.wait_ms(10000));
        let mut output = Vec::new();
        child
            .stdout
            .take()
            .unwrap()
            .read_to_end(&mut output)
            .unwrap();
        let mut expected = Vec::new();
        Request::Ready(12345).send(&mut expected).unwrap();
        assert!(
            output.windows(expected.len()).any(|w| w == expected),
            "{}",
            String::from_utf8_lossy(&output)
        );
    }

    #[test]
    fn top_down_and_bottom_up_crops_preserve_a_flattened_mask() {
        for bottom_up in [false, true] {
            let canvas = sample(bottom_up);
            // The top-left pixel of this crop has already been blacked out.
            assert_ne!(unsafe { SetPixelV(canvas.dc, 1, 1, 0) }, 0);
            let shared = capture_pin(&canvas).unwrap();
            drop(canvas);
            let image = receive(shared);
            assert_eq!(
                (image.width(), image.height(), image.pixels().len()),
                (2, 2, 16)
            );
            assert_eq!(&image.pixels()[..4], &[0, 0, 0, 255]);
            let values = if bottom_up { [10, 5, 6] } else { [6, 9, 10] };
            for (p, v) in image.pixels()[4..].as_chunks::<4>().0.iter().zip(values) {
                assert_eq!(*p, [v, 20 + v, 40 + v, 255]);
            }
        }
    }

    #[test]
    fn annotated_pin_shares_only_rendered_pixels_with_masks_on_top() {
        let mut canvas = sample(false);
        canvas.editor.tool = Tool::Mask;
        canvas.editor.begin((0, 0));
        canvas.editor.extend((3, 3), true);
        canvas.editor.tool = Tool::Pen;
        canvas.editor.begin((1, 1));
        canvas.editor.extend((2, 2), true);
        assert!(canvas.editor.marked());
        let image = receive(capture_pin(&canvas).unwrap());
        assert_eq!(image.pixels(), &[0, 0, 0, 255].repeat(4));
        assert_ne!(unsafe { GetPixel(canvas.dc, 1, 1) }, 0);
    }

    #[test]
    fn decorated_pin_matches_ocr_white_composite() {
        let mut canvas = sample(false);
        canvas.premultiplied = true;
        let image = receive(capture_pin(&canvas).unwrap());
        assert_eq!(&image.pixels()[..4], &[132, 152, 172, 255]);
    }

    #[test]
    fn editor_and_out_of_bounds_crops_never_leave_the_host() {
        let mut canvas = sample(false);
        canvas.pinned = false;
        assert!(capture_pin(&canvas).is_err());
        canvas.pinned = true;
        canvas.selection.x = 3;
        assert!(capture_pin(&canvas).is_err());
        canvas.selection.x = -1;
        assert!(capture_pin(&canvas).is_err());
    }
}
