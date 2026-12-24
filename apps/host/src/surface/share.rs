//! Opt-in private copy for the static editor. Retain the clipboard sequence
//! from before OCR, then bind the user's review to exactly one rendered DIB.
use super::*;
use crate::settings::PrivacyRules;

#[derive(Clone, Copy)]
pub(super) struct Intent {
    bitmap: HBITMAP,
    prior: (u32, HWND),
    rules: PrivacyRules,
}

#[derive(Clone, Copy)]
pub(super) enum Scan {
    Applied(usize),
    NoMatches,
    Manual,
}

#[derive(Clone, Copy)]
pub(super) struct Ticket {
    pub(super) source: HWND,
    pub(super) scan: Scan,
    intent: Intent,
    crop: Area,
    revision: u64,
}

fn eligible(c: &Canvas) -> bool {
    !c.pinned
        && c.editing
        && c.pass.interactive()
        && !c.editor.whiteboard
        && c.editor.reedit.is_none()
        && c.editor.tool != Tool::Watermark
        && !c.editor.composing
        && !c.editor.busy()
        && !reannotate::saving(c)
}

fn clipboard() -> (u32, HWND) {
    unsafe { (GetClipboardSequenceNumber(), GetClipboardOwner()) }
}

fn stale() -> &'static str {
    pick(
        "截图、规则或剪贴板已变化，请重新复核",
        "Capture, rules or clipboard changed. Review again.",
        "截圖、規則或剪貼簿已變化，請重新複核",
    )
}

fn unavailable() -> &'static str {
    pick(
        "未能打开分享复核，未复制",
        "Could not open the review. Nothing copied.",
        "無法開啟分享複核，未複製",
    )
}

fn notice(source: HWND, reason: &'static str) {
    update(source, |c| {
        c.editor.status = Some(reason);
        unsafe {
            SetTimer(source, FEEDBACK, 4500, None);
            InvalidateRect(source, null_mut(), 0);
        }
    });
}

pub(super) fn begin(source: HWND, rules: PrivacyRules) -> Result<Intent, &'static str> {
    if viewer::active() {
        return Err(pick(
            "请先关闭已有预览",
            "Close the other preview first.",
            "請先關閉現有預覽",
        ));
    }
    let prior = clipboard();
    if prior.0 == 0 {
        return Err("无法核对剪贴板，未复制");
    }
    let bitmap = CANVASES
        .with_borrow(|all| all.get(&source).filter(|c| eligible(c)).map(|c| c.bmp))
        .ok_or_else(unavailable)?;
    Ok(Intent {
        bitmap,
        prior,
        rules,
    })
}

impl Intent {
    fn valid(self, c: &Canvas, prior: (u32, HWND), rules: PrivacyRules) -> bool {
        self.prior.0 != 0
            && self.prior == prior
            && self.rules == rules
            && c.bmp == self.bitmap
            && eligible(c)
    }
}

impl Ticket {
    fn new(source: HWND, c: &Canvas, intent: Intent, scan: Scan) -> Self {
        Self {
            source,
            scan,
            intent,
            crop: c.selection,
            revision: c.editor.content_key(),
        }
    }

    fn matches(self, c: &Canvas) -> bool {
        eligible(c)
            && self.intent.bitmap == c.bmp
            && self.crop == c.selection
            && self.revision == c.editor.content_key()
    }

    pub(super) fn current(self) -> bool {
        CANVASES.with_borrow(|all| all.get(&self.source).is_some_and(|c| self.matches(c)))
    }

    pub(super) fn same_owner(self) -> bool {
        CANVASES.with_borrow(|all| {
            all.get(&self.source)
                .is_some_and(|c| c.bmp == self.intent.bitmap)
        })
    }

    pub(super) fn publish(self, dialog: HWND, packed: dib::Packed) -> Result<(), &'static str> {
        let valid = || {
            self.current()
                && pin::focused(dialog)
                && unsafe {
                    GetWindow(dialog, GW_OWNER) == self.source && IsWindowVisible(self.source) != 0
                }
        };
        if !valid() || self.intent.prior != clipboard() || self.intent.rules != PrivacyRules::load()
        {
            return Err(stale());
        }
        let host = unsafe { GetWindow(self.source, GW_OWNER) };
        // The clipboard lock rechecks both sequence and owner. Never enter
        // gallery::Writes, export, OCR indexing, or a model request here.
        packed.publish_review(host, self.intent.prior, valid)
    }

    pub(super) fn finish(self, result: Result<(), &'static str>) {
        if !self.same_owner() {
            return;
        }
        match result {
            Ok(()) if self.current() => unsafe {
                DestroyWindow(self.source);
            },
            Ok(()) => notice(self.source, "已复制图片并标记跳过历史"),
            Err(reason) => notice(self.source, reason),
        }
    }
}

fn flattened(c: &Canvas) -> Option<Snapshot> {
    // Matte transparent corners too, so no invisible RGB values can be
    // recovered by a clipboard reader. Preview and copy the very same pixels.
    Snapshot::finished(c).map(Snapshot::opaque)
}

pub(super) fn preview(source: HWND, intent: Intent, scan: Scan) {
    let prior = clipboard();
    let rules = PrivacyRules::load();
    if !session::foreground(source) || viewer::active() {
        notice(source, unavailable());
        return;
    }
    let result = CANVASES.with_borrow(|all| {
        let c = all.get(&source).ok_or_else(stale)?;
        if !intent.valid(c, prior, rules) {
            return Err(stale());
        }
        let image = flattened(c).ok_or_else(unavailable)?;
        Ok((c.screen, Ticket::new(source, c, intent, scan), image))
    });
    match result {
        Ok((screen, ticket, image)) => {
            if !viewer::review(screen, ticket, image) {
                notice(source, unavailable());
            }
        }
        Err(reason) => notice(source, reason),
    }
}

#[cfg(test)]
pub(super) fn test_ticket(c: &Canvas) -> Ticket {
    Ticket::new(
        null_mut(),
        c,
        Intent {
            bitmap: c.bmp,
            prior: (77, 10usize as HWND),
            rules: PrivacyRules::default(),
        },
        Scan::Manual,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn canvas(value: u8) -> Canvas {
        let a = Area {
            x: 0,
            y: 0,
            w: 130,
            h: 80,
        };
        let mut c = Canvas::allocate_dib(a, BitmapSource::Fill(value)).unwrap();
        c.selection = Area {
            x: 23,
            y: 4,
            w: 96,
            h: 59,
        };
        c.editing = true;
        c
    }

    #[test]
    fn stale_clipboard_or_rules_never_validate_even_on_manual_fallback() {
        let c = canvas(40);
        let intent = test_ticket(&c).intent;
        let rules = intent.rules;
        assert!(intent.valid(&c, intent.prior, rules));
        for prior in [
            (0, intent.prior.1),
            (78, intent.prior.1),
            (77, 11usize as HWND),
        ] {
            assert!(!intent.valid(&c, prior, rules));
        }
        assert!(!intent.valid(
            &c,
            intent.prior,
            PrivacyRules {
                bank_card: true,
                ..rules
            }
        ));
        assert!(!intent.valid(&canvas(40), intent.prior, rules));
        assert!(
            !Intent {
                prior: (0, null_mut()),
                ..intent
            }
            .valid(&c, (0, null_mut()), rules)
        );
    }

    #[test]
    fn review_expires_on_crop_mask_annotation_style_and_editor_changes() {
        let mut c = canvas(99);
        let ticket = test_ticket(&c);
        assert!(ticket.matches(&c));
        c.selection.x += 1;
        assert!(!ticket.matches(&c));
        c.selection.x -= 1;
        c.editor.whiteboard = true;
        assert!(!ticket.matches(&c));
        c.editor.whiteboard = false;
        c.pinned = true;
        assert!(!ticket.matches(&c));
        c.pinned = false;
        c.editor.output.enabled = true;
        assert!(!ticket.matches(&c));
        c.editor.output.enabled = false;
        assert!(ticket.matches(&c));
        c.editor.redact(&[c.selection]).unwrap();
        assert!(!ticket.matches(&c));
        let ticket = test_ticket(&c);
        c.editor.pick(Tool::Box);
        c.editor.begin((40, 25));
        c.editor.extend((75, 40), true);
        assert!(!ticket.matches(&c));
    }

    #[test]
    fn only_reviewed_opaque_pixels_and_dib_header_remain_when_masked() {
        let mut bytes = None;
        for value in [0, 124, 255] {
            let mut c = canvas(value);
            c.editor.redact(&[c.selection]).unwrap();
            c.editor.output.enabled = true;
            let image = flattened(&c).unwrap();
            assert!(!image.alpha);
            let (w, h, pixels) = image.frame();
            let encoded = dib::Packed::pack_ref(&image)
                .unwrap()
                .inspect(|d| d.to_vec())
                .unwrap();
            let start = size_of::<BITMAPINFOHEADER>();
            assert_eq!(encoded.len(), start + (w * h * 4) as usize);
            let (sent_pixels, rest) = encoded[start..].as_chunks::<4>();
            let (shown_pixels, tail) = pixels.as_chunks::<4>();
            assert!(rest.is_empty() && tail.is_empty());
            assert_eq!(sent_pixels.len(), shown_pixels.len());
            for (sent, seen) in sent_pixels.iter().zip(shown_pixels) {
                assert_eq!(&sent[..3], &seen[..3]);
                assert_eq!(sent[3], 255);
            }
            if let Some(previous) = &bytes {
                assert!(previous == &encoded);
            }
            bytes = Some(encoded);
        }
    }
}
