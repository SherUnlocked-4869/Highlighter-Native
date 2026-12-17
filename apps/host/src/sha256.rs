//! Streaming SHA-256 for history revisions and backup files.
use std::ptr::null_mut;
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_HASH_HANDLE, BCRYPT_SHA256_ALG_HANDLE, BCryptCreateHash, BCryptDestroyHash,
    BCryptFinishHash, BCryptHashData,
};

const HASH: &str = "无法计算 SHA-256 校验值。";

pub(crate) struct Sha256(BCRYPT_HASH_HANDLE);
impl Sha256 {
    pub fn new() -> Result<Self, &'static str> {
        let mut hash = null_mut();
        if unsafe {
            BCryptCreateHash(
                BCRYPT_SHA256_ALG_HANDLE,
                &mut hash,
                null_mut(),
                0,
                std::ptr::null(),
                0,
                0,
            )
        } < 0
        {
            return Err(HASH);
        }
        Ok(Self(hash))
    }
    pub fn update(&mut self, data: &[u8]) -> Result<(), &'static str> {
        let len = u32::try_from(data.len()).map_err(|_| HASH)?;
        (unsafe { BCryptHashData(self.0, data.as_ptr(), len, 0) } >= 0)
            .then_some(())
            .ok_or(HASH)
    }
    pub fn finish(self) -> Result<[u8; 32], &'static str> {
        let mut digest = [0u8; 32];
        (unsafe { BCryptFinishHash(self.0, digest.as_mut_ptr(), 32, 0) } >= 0)
            .then_some(digest)
            .ok_or(HASH)
    }
}
impl Drop for Sha256 {
    fn drop(&mut self) {
        unsafe {
            BCryptDestroyHash(self.0);
        }
    }
}
