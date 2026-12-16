//! Replace one complete setting at a time. A missing record may use defaults,
//! but a corrupt or undecryptable record must never be treated as missing.
use crate::preferences;
use serde::{Serialize, de::DeserializeOwned};
use std::{
    io,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};
use zeroize::{Zeroize, Zeroizing};

/// Per-user DPAPI envelopes, scoped to settings for this application.
#[derive(Clone, Copy)]
pub(super) enum AiPreference {
    Providers,
    Defaults,
    Toolbar,
}
impl AiPreference {
    fn key(self) -> &'static str {
        match self {
            Self::Providers => "AIProvidersV1",
            Self::Defaults => "AIDefaultsV1",
            Self::Toolbar => "AIToolbarV1",
        }
    }
    fn load(self) -> Result<Option<Vec<u8>>, ()> {
        preferences::binary(self.key(), 2 * 1024 * 1024)
    }
    fn save(self, sealed: &[u8]) -> bool {
        !sealed.is_empty()
            && sealed.len() <= 2 * 1024 * 1024
            && preferences::set_binary(self.key(), sealed)
    }
}

pub(super) struct Blob(CRYPT_INTEGER_BLOB);
impl Blob {
    pub(super) fn transform(input: &[u8], seal: bool) -> io::Result<Self> {
        let src = CRYPT_INTEGER_BLOB {
            cbData: input
                .len()
                .try_into()
                .map_err(|_| io::ErrorKind::InvalidInput)?,
            pbData: input.as_ptr().cast_mut(),
        };
        let mut dst = Self(CRYPT_INTEGER_BLOB::default());
        let ok = unsafe {
            if seal {
                CryptProtectData(
                    &src,
                    null(),
                    null(),
                    null(),
                    null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut dst.0,
                )
            } else {
                CryptUnprotectData(
                    &src,
                    null_mut(),
                    null(),
                    null(),
                    null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut dst.0,
                )
            }
        };
        if ok == 0 || dst.0.pbData.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(dst)
    }
    pub(super) fn data(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.0.pbData, self.0.cbData as usize) }
    }
}
impl Drop for Blob {
    fn drop(&mut self) {
        unsafe {
            if !self.0.pbData.is_null() {
                std::slice::from_raw_parts_mut(self.0.pbData, self.0.cbData as usize).zeroize();
                LocalFree(self.0.pbData.cast());
            }
        }
    }
}
pub(super) fn load<T: DeserializeOwned + Default>(key: AiPreference) -> Result<T, String> {
    let Some(data) = key.load().map_err(|_| "无法读取当前用户的设置")? else {
        return Ok(T::default());
    };
    let source = Blob::transform(&data, false).map_err(|_| "无法使用当前 Windows 帐户解密设置")?;
    serde_json::from_slice(source.data()).map_err(|_| "保存的设置格式无效，请检查数据".into())
}

pub(super) fn save<T: Serialize>(key: AiPreference, value: &T) -> Result<(), String> {
    let raw = Zeroizing::new(serde_json::to_vec(value).map_err(|_| "无法编码设置")?);
    let sealed = Blob::transform(&raw, true).map_err(|_| "无法加密设置，未保存")?;
    if !key.save(sealed.data()) {
        return Err("无法写入当前用户的设置，请检查配置大小和写入权限".into());
    }
    Ok(())
}
