//! Additional screenshots use the first editor's inherited handles. Check
//! available space and review state before transmitting any more pixels.
use super::{inherited, invalid, source_size};
use std::{
    fs::File,
    io::{self, Read, Write},
};

pub const MAX_SOURCES: usize = 12;
pub const MAX_BYTES: usize = 128 * 1024 * 1024;
pub const ACCEPTED: u8 = 1;
pub const BROKEN: u8 = 2;
pub const FINISHED: u8 = 3;
pub const LIMIT: u8 = 4;
pub const BUSY: u8 = 5;
pub const EXPIRED: u8 = 6;

pub struct Page {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

pub struct Inbox {
    input: File,
    output: File,
    used: usize,
    count: usize,
}

fn read_page(input: &mut File, width: u32, height: u32) -> io::Result<Page> {
    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    input.read_exact(&mut pixels)?;
    Ok(Page {
        width,
        height,
        pixels,
    })
}

pub fn open() -> io::Result<(Page, Inbox)> {
    let (mut input, output, _) = inherited()?;
    let (w, h) = source_size(&mut input)?;
    let page = read_page(&mut input, w, h)?;
    let used = page.pixels.len();
    Ok((
        page,
        Inbox {
            input,
            output,
            used,
            count: 1,
        },
    ))
}

impl Inbox {
    /// Called on a dedicated reader once the editor has opened. The UI checks
    /// again on delivery in case review ended during a transfer.
    pub fn serve(mut self, mut respond: impl FnMut(u64, Option<Page>) -> u8) -> io::Result<()> {
        self.output.write_all(&[ACCEPTED])?;
        loop {
            let (w, h) = source_size(&mut self.input)?;
            let mut deadline = [0; 8];
            self.input.read_exact(&mut deadline)?;
            let deadline = u64::from_le_bytes(deadline);
            let bytes = w as usize * h as usize * 4;
            let ready = if self.count >= MAX_SOURCES || bytes > MAX_BYTES - self.used {
                LIMIT
            } else {
                respond(deadline, None)
            };
            self.output.write_all(&[ready])?;
            if ready != ACCEPTED {
                continue;
            }
            let page = read_page(&mut self.input, w, h)?;
            let status = respond(deadline, Some(page));
            if status == ACCEPTED {
                self.count += 1;
                self.used += bytes;
            }
            self.output.write_all(&[status])?;
        }
    }
}

pub fn response(reply: &mut impl Read) -> io::Result<u8> {
    let mut result = [0u8; 1];
    reply.read_exact(&mut result)?;
    match result[0] {
        ACCEPTED | FINISHED | LIMIT | BUSY | EXPIRED => Ok(result[0]),
        _ => Err(invalid()),
    }
}

pub fn offer(
    out: &mut impl Write,
    reply: &mut impl Read,
    width: u32,
    height: u32,
    deadline: u64,
) -> io::Result<u8> {
    out.write_all(b"HLS1")?;
    out.write_all(&width.to_le_bytes())?;
    out.write_all(&height.to_le_bytes())?;
    out.write_all(&deadline.to_le_bytes())?;
    response(reply)
}
