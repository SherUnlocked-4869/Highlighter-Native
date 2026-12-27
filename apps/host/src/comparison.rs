//! A single review window owns both panes. The pipe carries text, paragraph
//! bounds and a read-only child-local mapping handle, never image bytes.
pub mod audit;
pub mod image;
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};

#[derive(Serialize, Deserialize)]
pub struct Row {
    /// First immutable OCR line. Unlike the display order, this survives a rescan.
    pub id: usize,
    /// Source image coordinates [left, top, width, height] before zoom.
    pub bounds: [i32; 4],
    pub kind: String,
    pub source: String,
    pub translation: String,
    pub skipped: bool,
    pub busy: bool,
    pub edited: bool,
    pub restorable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit: Option<audit::Audit>,
}
impl Row {
    pub fn missing(&self) -> bool {
        !self.skipped && self.translation.is_empty()
    }
}

/// Only in memory for the life of a pin. No text or pixels are persisted.
#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct ReadingPosition {
    pub active: usize,
    pub first: usize,
    pub offset: f32,
    pub font: u8,
    pub source: bool,
    pub split: f32,
    /// 0 fits the width, -1 fits the entire image, otherwise physical percent.
    pub zoom: i32,
    pub origin: [f32; 2],
}

#[derive(Serialize, Deserialize)]
pub enum Request {
    /// Do not hide the native pin until the first frame is available.
    Ready(usize),
    Return {
        original: bool,
        position: ReadingPosition,
        rect: [i32; 4],
        draft: bool,
    },
    RetryMissing,
    SetSkipped {
        ids: Vec<usize>,
        skipped: bool,
    },
    Hidden(ReadingPosition),
    Edit(usize, String),
    Restore(usize),
    Retry(usize),
}

#[derive(Serialize, Deserialize)]
pub enum Update {
    Open {
        owner: usize,
        image: image::ImageRef,
        activate: bool,
        resume: Option<ReadingPosition>,
        rect: [i32; 4],
        active: usize,
        items: Vec<Row>,
        error: Option<String>,
    },
    Focus(usize, Option<ReadingPosition>),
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
pub mod proofread;

#[cfg(test)]
mod tests {
    use super::*;

    fn paragraph(id: usize) -> Row {
        Row {
            id,
            bounds: [24, id as i32 * 50, 303, 48],
            kind: "list-link".to_owned(),
            source: format!("Item {id}"),
            translation: format!("条目 {id}"),
            skipped: false,
            busy: false,
            edited: false,
            restorable: false,
            audit: None,
        }
    }

    #[test]
    fn older_rows_without_audit_remain_unchecked() {
        let old = serde_json::json!({
            "id": 14, "bounds": [0, 0, 10, 10], "kind": "body", "source": "100",
            "translation": "10", "skipped": false, "busy": false, "edited": false,
            "restorable": false
        });
        let row: Row = serde_json::from_value(old).unwrap();
        assert!(row.audit.is_none());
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
            split: 0.45,
            zoom: 125,
            origin: [15., 820.5],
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
        let mut replies = Vec::new();
        Request::Ready(123).send(&mut replies).unwrap();
        Request::Return {
            original: true,
            position: restored,
            rect: [-1800, 20, -820, 810],
            draft: true,
        }
        .send(&mut replies)
        .unwrap();
        let mut pipe = replies.as_slice();
        assert!(matches!(
            Request::receive(&mut pipe).unwrap(),
            Request::Ready(123)
        ));
        let Request::Return {
            original,
            position,
            rect,
            draft,
        } = Request::receive(&mut pipe).unwrap()
        else {
            panic!()
        };
        assert!(original && draft && pipe.is_empty());
        assert_eq!(rect, [-1800, 20, -820, 810]);
        assert_eq!(
            (position.split, position.zoom, position.origin),
            (0.45, 125, [15., 820.5])
        );
    }

    #[test]
    fn review_frames_keep_ids_across_reordering_and_hide() {
        let mut pipe = vec![];
        let rect = [-920, 40, -520, 760];
        Update::Open {
            owner: 17,
            image: image::ImageRef {
                handle: 0x1_0000_0020,
                width: 520,
                height: 19800,
            },
            activate: false,
            resume: None,
            rect,
            active: 4,
            items: vec![paragraph(0), paragraph(4)],
            error: Some("翻译超时，已保留原文".into()),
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
            matches!(Update::receive(&mut input).unwrap(),Update::Open{image,activate:false,active:4,rect:r,error:Some(e),..}
                if r == rect && image.handle == 0x1_0000_0020 && image.height == 19800 && e.contains("超时"))
        );
        let Update::Rows { items, .. } = Update::receive(&mut input).unwrap() else {
            panic!()
        };
        assert_eq!(items[2].id, 4);
        assert_eq!(items[2].bounds, [24, 200, 303, 48]);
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

    #[test]
    fn skip_and_restore_keep_immutable_ids_over_the_pipe() {
        for skipped in [true, false] {
            let mut req = Vec::new();
            Request::SetSkipped {
                ids: vec![8, 2, 4],
                skipped,
            }
            .send(&mut req)
            .unwrap();
            assert!(matches!(Request::receive(&mut req.as_slice()).unwrap(),
                Request::SetSkipped { ids, skipped:s } if s == skipped && ids == [8,2,4]));
            let mut row = paragraph(8);
            row.translation.clear();
            row.skipped = skipped;
            let mut reply = Vec::new();
            Update::Rows {
                items: vec![row],
                error: None,
            }
            .send(&mut reply)
            .unwrap();
            assert!(matches!(Update::receive(&mut reply.as_slice()).unwrap(),
                Update::Rows { items, .. } if items[0].skipped == skipped && items[0].missing() != skipped));
        }
    }
}
