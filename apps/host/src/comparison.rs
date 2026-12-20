//! Inherited pipes carry text and local paragraph numbers, never image
//! pixels, model credentials, executable commands or destination paths.
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};

#[derive(Serialize, Deserialize)]
pub struct Row {
    /// First immutable OCR line. Unlike the display order, this survives a rescan.
    pub id: usize,
    pub kind: String,
    pub source: String,
    pub translation: String,
    pub busy: bool,
    pub edited: bool,
    pub restorable: bool,
}

/// Only in memory for the life of a pin. No text or pixels are persisted.
#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct ReadingPosition {
    pub active: usize,
    pub first: usize,
    pub offset: f32,
    pub font: u8,
    pub source: bool,
}

#[derive(Serialize, Deserialize)]
pub enum Request {
    Focus(usize),
    Scroll(usize),
    RetryMissing,
    Hidden(ReadingPosition),
    Edit(usize, String),
    Restore(usize),
    Retry(usize),
}

#[derive(Serialize, Deserialize)]
pub enum Update {
    Open {
        owner: usize,
        activate: bool,
        resume: Option<ReadingPosition>,
        rect: [i32; 4],
        active: usize,
        items: Vec<Row>,
    },
    Focus(usize),
    Scroll(usize),
    Place([i32; 4]),
    Hide,
    Rows {
        items: Vec<Row>,
        error: Option<String>,
    },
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

#[cfg(test)]
mod tests {
    use super::*;

    fn paragraph(id: usize) -> Row {
        Row {
            id,
            kind: "list-link".to_owned(),
            source: format!("Item {id}"),
            translation: format!("条目 {id}"),
            busy: false,
            edited: false,
            restorable: false,
        }
    }

    #[test]
    fn hiding_restores_only_local_reading_settings() {
        let mut data = vec![];
        let state = ReadingPosition {
            active: 8,
            first: 4,
            offset: 46.5,
            font: 20,
            source: true,
        };
        Request::Hidden(state).send(&mut data).unwrap();
        let Request::Hidden(restored) = Request::receive(&mut data.as_slice()).unwrap() else {
            panic!()
        };
        assert_eq!(
            (
                restored.active,
                restored.first,
                restored.offset,
                restored.font,
                restored.source
            ),
            (8, 4, 46.5, 20, true)
        );
    }

    #[test]
    fn review_frames_keep_ids_across_reordering_and_hide() {
        let mut pipe = vec![];
        let rect = [-920, 40, -520, 760];
        Update::Open {
            owner: 17,
            activate: false,
            resume: None,
            rect,
            active: 4,
            items: vec![paragraph(0), paragraph(4)],
        }
        .send(&mut pipe)
        .unwrap();
        Update::Rows {
            items: vec![paragraph(0), paragraph(8), paragraph(4)],
            error: None,
        }
        .send(&mut pipe)
        .unwrap();
        Update::Scroll(4).send(&mut pipe).unwrap();
        Update::Hide.send(&mut pipe).unwrap();
        let mut input = pipe.as_slice();
        assert!(
            matches!(Update::receive(&mut input).unwrap(),Update::Open{activate:false,active:4,rect:r,..} if r==rect)
        );
        let Update::Rows { items, .. } = Update::receive(&mut input).unwrap() else {
            panic!()
        };
        assert_eq!(items[2].id, 4);
        assert_eq!(items[2].kind, "list-link");
        assert!(matches!(
            Update::receive(&mut input).unwrap(),
            Update::Scroll(4)
        ));
        assert!(matches!(Update::receive(&mut input).unwrap(), Update::Hide));
        assert!(input.is_empty());
        let mut reply = vec![];
        Request::Edit(4, "手改".into()).send(&mut reply).unwrap();
        assert!(
            matches!(Request::receive(&mut reply.as_slice()).unwrap(), Request::Edit(id,_) if id==items[2].id)
        );
    }
}
