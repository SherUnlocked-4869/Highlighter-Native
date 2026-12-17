//! One request at a time on inherited, private pipes. No files, URLs or
//! paths are accepted. A malformed frame invalidates the whole connection.
use serde::{Deserialize, Serialize};

pub const ARG: &str = "--local-ocr-v2";
pub const READY: &[u8; 4] = b"HLO2";
pub const MAX_REPLY: usize = 1024 * 1024;
pub const MAX_BYTES: usize = 96 * 1024;
pub const MAX_LINES: usize = 2048;
pub const MAX_SIDE: u32 = 3000;
pub const MAX_INPUT: u32 = MAX_SIDE * MAX_SIDE;

// Request: little-endian u32 width, u32 height, angle flag, confidence
// percentage (u8), channel count (u8). Exactly width * height * channels
// packed top-down bytes follow, either Gray8 (1) or RGB8 (3).
// Response: little-endian u32 length, then UTF-8 JSON of this enum.
#[derive(Serialize, Deserialize)]
pub enum Reply {
    Text(Vec<Row>),
    TooLong,
}

#[derive(Serialize, Deserialize)]
pub struct Row {
    pub text: String,
    pub bounds: Option<[u32; 4]>,
}
