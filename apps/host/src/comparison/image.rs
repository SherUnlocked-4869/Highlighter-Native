//! A single immutable, top-down BGRA crop. The mapping has no file or name.
//! The pipe transfers a one-use handle in the review process, never a pointer.
use serde::{Deserialize, Serialize};
use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::{HANDLE, INVALID_HANDLE_VALUE},
    System::Memory::*,
};

const MAX_PIXELS: u32 = 33_554_432; // Same bound as surface::dib::Snapshot.
const TAG: [u8; 8] = *b"HLBGRA01";
const END: [u8; 8] = *b"HLBGEND1";
// DWORD aligned for CreateDIBSection. The end tag also checks for truncation
// within the final page, where mapping a larger view may otherwise succeed.
const HEADER: usize = 24;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ImageRef {
    pub handle: usize,
    pub width: u32,
    pub height: u32,
}

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

fn length(width: u32, height: u32) -> io::Result<usize> {
    let pixels = width.checked_mul(height).ok_or_else(invalid)?;
    if pixels == 0 || pixels > MAX_PIXELS {
        return Err(invalid());
    }
    Ok(HEADER + pixels as usize * 4 + END.len())
}

struct View(MEMORY_MAPPED_VIEW_ADDRESS);
impl View {
    fn map(handle: HANDLE, access: u32, len: usize) -> io::Result<Self> {
        let address = unsafe { MapViewOfFile(handle, access, 0, 0, len) };
        if address.Value.is_null() {
            return Err(io::Error::last_os_error());
        }
        let view = Self(address);
        // An unrelated, reserved section can map successfully without
        // committing the pages that contain even the signature.
        let mut info = MEMORY_BASIC_INFORMATION::default();
        if unsafe {
            VirtualQuery(
                address.Value,
                &mut info,
                size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        } == 0
            || info.State != MEM_COMMIT
            || info.Protect & (PAGE_GUARD | PAGE_NOACCESS) != 0
            || info.RegionSize < len
        {
            return Err(invalid());
        }
        Ok(view)
    }
}
impl Drop for View {
    fn drop(&mut self) {
        unsafe {
            UnmapViewOfFile(self.0);
        }
    }
}

// The host draws directly into the mapping. No write view or GDI object
// survives this call. Never give the child access to a partially drawn image.
pub(crate) fn create(
    width: u32,
    height: u32,
    paint: impl FnOnce(HANDLE, u32) -> io::Result<()>,
) -> io::Result<OwnedHandle> {
    let len = length(width, height)?;
    let raw = unsafe {
        CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            null(),
            PAGE_READWRITE,
            0,
            len as u32,
            null(),
        )
    };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    let mapping = unsafe { OwnedHandle::from_raw_handle(raw) };
    paint(raw, HEADER as u32)?;
    let view = View::map(raw, FILE_MAP_WRITE, len)?;
    let data = unsafe { std::slice::from_raw_parts_mut(view.0.Value.cast::<u8>(), len) };
    data[..8].copy_from_slice(&TAG);
    data[8..12].copy_from_slice(&width.to_le_bytes());
    data[12..16].copy_from_slice(&height.to_le_bytes());
    data[16..HEADER].copy_from_slice(&(len as u64).to_le_bytes());
    data[len - END.len()..].copy_from_slice(&END);
    Ok(mapping)
}

pub struct Image {
    view: View,
    width: u32,
    height: u32,
    size: usize,
}

// SAFETY: The complete image is sealed before handoff. Only a read mapping
// survives, independent of the process handles, and slices borrow its lifetime.
unsafe impl Send for Image {}
unsafe impl Sync for Image {}

impl Image {
    /// TestPlatform only. Use an anonymous zero-filled frame, never the
    /// clipboard, desktop or a real review session.
    #[cfg(feature = "ui-test-fixtures")]
    pub fn synthetic(width: u32, height: u32) -> io::Result<Self> {
        use std::os::windows::io::IntoRawHandle;
        let frame = create(width, height, |_, _| Ok(()))?;
        Self::open(ImageRef {
            handle: frame.into_raw_handle() as usize,
            width,
            height,
        })
    }

    pub fn open(r: ImageRef) -> io::Result<Self> {
        if (r.handle as isize) <= 0 || r.handle & 3 != 0 {
            return Err(invalid());
        }
        // Do not turn an unverified pipe value into an OwnedHandle. A stale
        // number might now refer to a pipe, event or unrelated section.
        let raw = r.handle as HANDLE;
        let header = View::map(raw, FILE_MAP_READ, HEADER)?;
        let data = unsafe { std::slice::from_raw_parts(header.0.Value.cast::<u8>(), HEADER) };
        if data[..8] != TAG {
            return Err(invalid());
        }
        // This transfer handle belongs to us. Close it even on a malformed
        // frame. The successful mapping holds the section alive by itself.
        let mapping = unsafe { OwnedHandle::from_raw_handle(raw) };
        let len = length(r.width, r.height)?;
        if data[8..12] != r.width.to_le_bytes()
            || data[12..16] != r.height.to_le_bytes()
            || data[16..HEADER] != (len as u64).to_le_bytes()
        {
            return Err(invalid());
        }
        let view = View::map(mapping.as_raw_handle(), FILE_MAP_READ, len)?;
        let tail = unsafe {
            view.0
                .Value
                .cast::<u8>()
                .add(len - END.len())
                .cast::<[u8; 8]>()
                .read()
        };
        if tail != END {
            return Err(invalid());
        }
        Ok(Self {
            view,
            width: r.width,
            height: r.height,
            size: len - HEADER - END.len(),
        })
    }

    pub fn pixels(&self) -> &[u8] {
        // SAFETY: open checked the bounded length and mapped the entire span.
        unsafe { std::slice::from_raw_parts(self.view.0.Value.cast::<u8>().add(HEADER), self.size) }
    }
    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::io::IntoRawHandle;

    fn transfer(mapping: OwnedHandle, width: u32, height: u32) -> ImageRef {
        ImageRef {
            handle: mapping.into_raw_handle() as usize,
            width,
            height,
        }
    }

    #[test]
    fn dimensions_are_bounded_before_painting_or_mapping() {
        for (w, h) in [(0, 1), (1, 0), (u32::MAX, 2), (8192, 4097)] {
            assert!(create(w, h, |_, _| panic!("must not paint")).is_err());
        }
        assert_eq!(
            length(8192, 4096).unwrap(),
            HEADER + 128 * 1024 * 1024 + END.len()
        );
        let section = create(3, 2, |_, _| Ok(())).unwrap();
        assert!(Image::open(transfer(section, 2, 3)).is_err());
    }

    #[test]
    fn malformed_frames_and_unrelated_handles_are_rejected() {
        for handle in [0, usize::MAX, 1] {
            assert!(
                Image::open(ImageRef {
                    handle,
                    width: 1,
                    height: 1
                })
                .is_err()
            );
        }
        let (mut reader, mut writer) = io::pipe().unwrap();
        let input = ImageRef {
            handle: reader.as_raw_handle() as usize,
            width: 1,
            height: 1,
        };
        assert!(Image::open(input).is_err());
        // Invalid transport values cannot take ownership of an unrelated pipe.
        use std::io::{Read, Write};
        writer.write_all(b"ok").unwrap();
        let mut copy = [0; 2];
        reader.read_exact(&mut copy).unwrap();
        assert_eq!(&copy, b"ok");

        let other = create(2, 2, |_, _| Ok(())).unwrap();
        let view = View::map(other.as_raw_handle(), FILE_MAP_WRITE, HEADER).unwrap();
        unsafe { view.0.Value.cast::<u8>().write(0) };
        drop(view);
        let input = ImageRef {
            handle: other.as_raw_handle() as usize,
            width: 2,
            height: 2,
        };
        assert!(Image::open(input).is_err());
        assert!(View::map(other.as_raw_handle(), FILE_MAP_READ, HEADER).is_ok());
    }

    #[test]
    fn invalid_payload_length_and_incomplete_last_page_are_rejected() {
        for offset in [16, length(2, 2).unwrap() - 1] {
            let section = create(2, 2, |_, _| Ok(())).unwrap();
            let view = View::map(
                section.as_raw_handle(),
                FILE_MAP_WRITE,
                length(2, 2).unwrap(),
            )
            .unwrap();
            unsafe { view.0.Value.cast::<u8>().add(offset).write(0) };
            drop(view);
            assert!(Image::open(transfer(section, 2, 2)).is_err());
        }
    }
}
