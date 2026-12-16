//! Inherited pipes carry text and local paragraph numbers, never image
//! pixels, model credentials, executable commands or destination paths.
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};

#[derive(Serialize, Deserialize)]
pub struct Row {
    pub source: String,
    pub translation: String,
    pub busy: bool,
    pub edited: bool,
    pub restorable: bool,
}

#[derive(Serialize, Deserialize)]
pub enum Request {
    Focus(usize),
    Edit(usize, String),
    Restore(usize),
    Retry(usize),
}

#[derive(Serialize, Deserialize)]
pub enum Update {
    Open {
        owner: usize,
        rect: [i32; 4],
        active: usize,
        items: Vec<Row>,
    },
    Focus(usize),
    Changed {
        index: usize,
        item: Row,
        error: Option<String>,
        saved: bool,
    },
}

macro_rules! frame {
    ($ty:ty, $size:expr) => {
        impl $ty {
            pub fn send(&self, pipe: &mut impl Write) -> io::Result<()> {
                let bytes = serde_json::to_vec(self)?;
                if bytes.len() > $size {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                pipe.write_all(&(bytes.len() as u32).to_le_bytes())?;
                pipe.write_all(&bytes)
            }
            pub fn receive(pipe: &mut impl Read) -> io::Result<Self> {
                let mut size = [0; 4];
                pipe.read_exact(&mut size)?;
                let size = u32::from_le_bytes(size) as usize;
                if size == 0 || size > $size {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                let mut bytes = vec![0; size];
                pipe.read_exact(&mut bytes)?;
                Ok(serde_json::from_slice(&bytes)?)
            }
        }
    };
}

frame!(Request, 160 * 1024);
frame!(Update, 2 * 1024 * 1024);
