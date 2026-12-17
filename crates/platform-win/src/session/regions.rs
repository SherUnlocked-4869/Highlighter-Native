//! One outstanding geometry query per screenshot. The worker only sees a
//! window identity and a physical point. No pixels, control names or text.
use super::{inherited, invalid};
use std::io::{self, Read, Write};

pub const DEPTH: usize = 32;
pub type Bounds = [i32; 4];

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Query {
    pub window: usize,
    pub pid: u32,
    pub x: i32,
    pub y: i32,
}

impl Query {
    pub fn ask(self, out: &mut impl Write, input: &mut impl Read) -> io::Result<Vec<Bounds>> {
        let mut request = [0u8; 24];
        request[..4].copy_from_slice(b"HLR1");
        request[4..12].copy_from_slice(&self.window.to_le_bytes());
        request[12..16].copy_from_slice(&self.pid.to_le_bytes());
        request[16..20].copy_from_slice(&self.x.to_le_bytes());
        request[20..].copy_from_slice(&self.y.to_le_bytes());
        out.write_all(&request)?;
        let mut count = [0u8; 1];
        input.read_exact(&mut count)?;
        let n = count[0] as usize;
        if n > DEPTH {
            return Err(invalid());
        }
        let mut data = [0u8; DEPTH * 16];
        input.read_exact(&mut data[..n * 16])?;
        Ok(data[..n * 16]
            .chunks_exact(16)
            .map(|row| {
                std::array::from_fn(|i| {
                    i32::from_le_bytes(row[4 * i..4 * i + 4].try_into().unwrap())
                })
            })
            .collect())
    }
}

pub fn serve(mut hit: impl FnMut(Query) -> Vec<Bounds>) -> io::Result<()> {
    let (mut input, mut output, _) = inherited()?;
    let mut request = [0u8; 24];
    loop {
        input.read_exact(&mut request)?;
        if &request[..4] != b"HLR1" {
            return Err(invalid());
        }
        let query = Query {
            window: usize::from_le_bytes(request[4..12].try_into().unwrap()),
            pid: u32::from_le_bytes(request[12..16].try_into().unwrap()),
            x: i32::from_le_bytes(request[16..20].try_into().unwrap()),
            y: i32::from_le_bytes(request[20..].try_into().unwrap()),
        };
        let rects = hit(query);
        let n = rects.len().min(DEPTH);
        let mut response = Vec::with_capacity(1 + n * 16);
        response.push(n as u8);
        for rect in &rects[..n] {
            for value in rect {
                response.extend_from_slice(&value.to_le_bytes());
            }
        }
        output.write_all(&response)?;
    }
}
