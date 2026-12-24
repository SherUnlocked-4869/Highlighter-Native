//! Replace one complete setting at a time. A missing record may use defaults,
//! but a corrupt or undecryptable record must never be treated as missing.
use crate::preferences::{self, Blob};
use serde::{Serialize, de::DeserializeOwned};
use zeroize::Zeroizing;

/// Per-user DPAPI envelopes, scoped to settings for this application.
#[derive(Clone, Copy)]
pub(super) enum AiPreference {
    Providers,
    Toolbar,
    ImageTranslationConsent,
}
impl AiPreference {
    fn key(self) -> &'static str {
        match self {
            Self::Providers => "AIProvidersV1",
            Self::Toolbar => "AIToolbarV1",
            Self::ImageTranslationConsent => "AIImageTranslationConsentV1",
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
