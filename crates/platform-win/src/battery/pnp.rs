use std::{fs::File, os::windows::fs::OpenOptionsExt, ptr::null};
use windows_sys::{
    Win32::{
        Devices::{DeviceAndDriverInstallation::*, Properties::*},
        Foundation::DEVPROPKEY,
        Storage::FileSystem::{FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE},
    },
    core::GUID,
};

// Config Manager uses character counts for lists, byte counts for properties.
// Retry once if a device arrives between sizing and fetching the MULTI_SZ.
fn list(
    size: impl Fn(&mut u32) -> CONFIGRET,
    fetch: impl Fn(&mut [u16]) -> CONFIGRET,
) -> Option<Vec<String>> {
    for _ in 0..2 {
        let mut n = 0;
        match size(&mut n) {
            CR_SUCCESS if n <= 262_144 => {}
            CR_NO_SUCH_DEVNODE | CR_NO_SUCH_VALUE | CR_NO_SUCH_REGISTRY_KEY => return Some(vec![]),
            _ => return None,
        }
        if n <= 1 {
            return Some(vec![]);
        }
        let mut buf = vec![0; n as usize];
        match fetch(&mut buf) {
            CR_BUFFER_SMALL => continue,
            CR_SUCCESS => {
                return Some(
                    buf.split(|&u| u == 0)
                        .take_while(|s| !s.is_empty())
                        .map(String::from_utf16_lossy)
                        .collect(),
                );
            }
            _ => return None,
        }
    }
    None
}

pub(super) fn devices(bus: &str) -> Option<Vec<String>> {
    let bus = crate::wide(bus);
    let flags = CM_GETIDLIST_FILTER_PRESENT | CM_GETIDLIST_FILTER_ENUMERATOR;
    list(
        |n| unsafe { CM_Get_Device_ID_List_SizeW(n, bus.as_ptr(), flags) },
        |b| unsafe { CM_Get_Device_ID_ListW(bus.as_ptr(), b.as_mut_ptr(), b.len() as u32, flags) },
    )
}

pub(super) fn paths(class: &GUID, instance: Option<&str>) -> Option<Vec<String>> {
    let id = instance.map(crate::wide);
    let ptr = id.as_ref().map_or(null(), |s| s.as_ptr());
    let flags = CM_GET_DEVICE_INTERFACE_LIST_PRESENT;
    list(
        |n| unsafe { CM_Get_Device_Interface_List_SizeW(n, class, ptr, flags) },
        |b| unsafe {
            CM_Get_Device_Interface_ListW(class, ptr, b.as_mut_ptr(), b.len() as u32, flags)
        },
    )
}

/// Resolve an interface from the single present-device list. The symbolic
/// link is opaque: use the PnP instance ID for MI and container matching.
pub(super) fn interface_instance(path: &str) -> Option<String> {
    let mut buf = [0u16; 256];
    let mut bytes = size_of_val(&buf) as u32;
    let mut ty = 0;
    let status = unsafe {
        CM_Get_Device_Interface_PropertyW(
            crate::wide(path).as_ptr(),
            &DEVPKEY_Device_InstanceId,
            &mut ty,
            buf.as_mut_ptr().cast(),
            &mut bytes,
            0,
        )
    };
    if status != CR_SUCCESS || ty != DEVPROP_TYPE_STRING || bytes < 4 || bytes % 2 != 0 {
        return None;
    }
    let units = buf.get(..bytes as usize / 2)?.strip_suffix(&[0])?;
    if units.contains(&0) {
        return None;
    }
    String::from_utf16(units).ok()
}

pub(super) fn open(path: &str) -> Option<File> {
    open_hid(path, true, true)
}

pub(super) fn open_hid(path: &str, read: bool, write: bool) -> Option<File> {
    let mut options = File::options();
    if !read && !write {
        options.access_mode(0);
    }
    options
        .read(read)
        .write(write)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_OVERLAPPED)
        .open(path)
        .ok()
}

pub(super) fn locate(id: &str) -> Option<u32> {
    let mut node = 0;
    let result = unsafe {
        CM_Locate_DevNodeW(
            &mut node,
            crate::wide(id).as_ptr(),
            CM_LOCATE_DEVNODE_NORMAL,
        )
    };
    (result == CR_SUCCESS).then_some(node)
}

pub(super) fn property(node: u32, key: DEVPROPKEY, buf: &mut [u8]) -> Option<(u32, usize)> {
    let mut ty = 0;
    let mut size = buf.len() as u32;
    let result =
        unsafe { CM_Get_DevNode_PropertyW(node, &key, &mut ty, buf.as_mut_ptr(), &mut size, 0) };
    (result == CR_SUCCESS && size as usize <= buf.len()).then_some((ty, size as usize))
}

pub(super) fn text(node: u32, key: DEVPROPKEY) -> Option<String> {
    let mut buf = [0; 1024];
    let (ty, n) = property(node, key, &mut buf)?;
    if !matches!(ty, DEVPROP_TYPE_STRING | DEVPROP_TYPE_STRING_LIST) || n % 2 != 0 {
        return None;
    }
    let units = buf[..n]
        .chunks_exact(2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]));
    let s: String = char::decode_utf16(units)
        .flatten()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_owned())
}

pub(super) fn container(node: u32) -> Option<[u8; 16]> {
    let mut id = [0; 16];
    if property(node, DEVPKEY_Device_ContainerId, &mut id)? != (DEVPROP_TYPE_GUID, 16)
        || id == [0; 16]
        || (id[..8] == [0; 8] && id[8..] == [255; 8])
    {
        return None;
    }
    Some(id)
}
