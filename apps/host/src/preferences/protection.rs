//! Windows account protection shared by preferences, transcripts and backups.
use std::io;
use std::ptr::{null, null_mut};
use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};
use zeroize::Zeroize;

pub(crate) struct Blob(CRYPT_INTEGER_BLOB);
impl Blob {
    pub(crate) fn transform(input: &[u8], seal: bool) -> io::Result<Self> {
        Self::with_entropy(input, seal, &[])
    }
    pub(crate) fn with_entropy(input: &[u8], seal: bool, extra: &[u8]) -> io::Result<Self> {
        let entropy = CRYPT_INTEGER_BLOB {
            cbData: extra
                .len()
                .try_into()
                .map_err(|_| io::ErrorKind::InvalidInput)?,
            pbData: extra.as_ptr().cast_mut(),
        };
        let entropy_ptr = if extra.is_empty() { null() } else { &entropy };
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
                    entropy_ptr,
                    null(),
                    null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut dst.0,
                )
            } else {
                CryptUnprotectData(
                    &src,
                    null_mut(),
                    entropy_ptr,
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
    pub(crate) fn data(&self) -> &[u8] {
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
