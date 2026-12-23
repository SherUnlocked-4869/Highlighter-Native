//! An opted-in Winc gesture can send one small Gray8 mask before the
//! clipboard handshake or button click. No screenshots or paths on this pipe.
use super::{Kind, Pipe, bounded_text, invalid};
use std::io::{self, Read, Write};

const UNITS: usize = 320;
const BORDER: u32 = 8;
pub struct WincMask {
    pub width: u32,
    pub height: u32,
    pub gray: Vec<u8>,
}

fn size(width: u32, height: u32) -> io::Result<usize> {
    let (Some(w), Some(h)) = (
        width.checked_sub(BORDER * 2),
        height.checked_sub(BORDER * 2),
    ) else {
        return Err(invalid());
    };
    if !(4..=2600).contains(&w) || !(10..=300).contains(&h) || w * h > 240_000 {
        return Err(invalid());
    }
    Ok((width * height) as usize)
}

fn previewable(text: &str) -> bool {
    bounded_text(text, UNITS)
        && text.split('\n').count() <= 6
        && text
            .split('\n')
            .all(|line| !line.trim().is_empty() && !line.chars().any(char::is_control))
}

impl Pipe {
    // A direct UIA result skips this request. A zero-length reply to a real
    // mask means the worker was busy or unavailable. A rejected request
    // closes the session and must never cause a second recognition attempt.
    pub fn winc_ocr(&mut self, mask: Option<&WincMask>) -> io::Result<Option<String>> {
        if self.kind != Kind::Text || !self.sender || self.serial != Some(1) {
            return Err(invalid());
        }
        let Some(mask) = mask else {
            self.output.write_all(&[0; 8])?;
            self.output.flush()?;
            return Ok(None);
        };
        if mask.gray.len() != size(mask.width, mask.height)? {
            return Err(invalid());
        }
        self.output.write_all(&mask.width.to_le_bytes())?;
        self.output.write_all(&mask.height.to_le_bytes())?;
        self.output.write_all(&mask.gray)?;
        self.output.flush()?;
        let mut header = [0; 2];
        self.input.read_exact(&mut header)?;
        let length = u16::from_le_bytes(header) as usize;
        if length == 0 {
            return Ok(None);
        }
        if length > UNITS * 3 {
            return Err(invalid());
        }
        let mut bytes = vec![0; length];
        self.input.read_exact(&mut bytes)?;
        let text = String::from_utf8(bytes).map_err(|_| invalid())?;
        previewable(&text).then_some(Some(text)).ok_or_else(invalid)
    }

    pub fn serve_winc_ocr(
        &mut self,
        recognize: impl FnOnce(WincMask) -> io::Result<Option<String>>,
    ) -> io::Result<()> {
        if self.kind != Kind::Text || self.sender || self.serial != Some(1) {
            return Err(invalid());
        }
        let mut header = [0; 8];
        self.input.read_exact(&mut header)?;
        if header == [0; 8] {
            return Ok(());
        }
        let width = u32::from_le_bytes(header[..4].try_into().unwrap());
        let height = u32::from_le_bytes(header[4..].try_into().unwrap());
        let mut gray = vec![0; size(width, height)?];
        self.input.read_exact(&mut gray)?;
        match recognize(WincMask {
            width,
            height,
            gray,
        })? {
            None => self.output.write_all(&[0; 2])?,
            Some(text) if previewable(&text) => {
                self.output.write_all(&(text.len() as u16).to_le_bytes())?;
                self.output.write_all(text.as_bytes())?;
            }
            Some(_) => return Err(invalid()),
        }
        self.output.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mask_and_preview_limits_reject_invalid_sizes_and_unshown_text() {
        assert_eq!(size(20, 26).unwrap(), 520);
        assert_eq!(size(816, 316).unwrap(), 257856);
        for (w, h) in [
            (0, 26),
            (19, 26),
            (22, 25),
            (817, 316),
            (2617, 30),
            (200, 317),
            (u32::MAX, u32::MAX),
        ] {
            assert!(size(w, h).is_err());
        }
        assert!(previewable("中文\nSecond line"));
        assert!(previewable(&"字".repeat(320)));
        for text in [
            "",
            "\ntext",
            "a\r\nb",
            "a\n\nb",
            "a\u{0}",
            "1\n2\n3\n4\n5\n6\n7",
            &"🚀".repeat(161),
        ] {
            assert!(!previewable(text));
        }
    }

    #[test]
    fn ocr_can_skip_succeed_or_defer_without_consuming_a_click() {
        use super::super::{Ack, Offer};
        for (sent, warm) in [(false, false), (true, true), (true, false)] {
            let (requests, write) = std::io::pipe().unwrap();
            let (replies, respond) = std::io::pipe().unwrap();
            let host = std::thread::spawn(move || {
                let mut p = Pipe::host(requests, respond, Kind::Text).unwrap();
                let mut got_mask = false;
                p.serve_winc_ocr(|m| {
                    got_mask = true;
                    assert_eq!((m.width, m.height, m.gray.len()), (20, 26, 520));
                    Ok(warm.then(|| "选词".to_string()))
                })
                .unwrap();
                assert_eq!(got_mask, sent);
                p.serve_selection_source(|_| panic!("unexpected copy"))
                    .unwrap();
                assert!(matches!(p.receive(), Ok(Offer::Text(s)) if s=="test"));
                p.respond(Ack::Stored).unwrap();
            });
            let mut client = Pipe::open(replies, write, Kind::Text, false).unwrap();
            let mask = sent.then(|| WincMask {
                width: 20,
                height: 26,
                gray: vec![255; 520],
            });
            let reply = client.winc_ocr(mask.as_ref()).unwrap();
            assert_eq!(reply.as_deref(), warm.then_some("选词"));
            client.selection_source(None).unwrap();
            assert_eq!(client.offer_text("test").unwrap(), Ack::Stored);
            host.join().unwrap();
        }
    }
}
