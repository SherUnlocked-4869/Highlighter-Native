//! Exclusive playback paths. A failed process activation has no access to
//! the default endpoint branch. Microphone selection is independent.
use super::*;
use crate::{
    recording::{
        ERROR_APP_TARGET,
        process_audio::{self, Binding},
    },
    settings::recording::RecordingSettings,
};
use windows::Win32::Media::Audio::{AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, WAVE_FORMAT_PCM};

#[derive(Debug, PartialEq, Eq)]
pub(in crate::recording) enum Route<B = Arc<Binding>> {
    System,
    Application(B),
    Microphone(String),
}

impl<B> Route<B> {
    pub fn plan(
        settings: &RecordingSettings,
        window: bool,
        binding: Option<B>,
    ) -> Result<Vec<(Self, u32)>, u8> {
        let mut requests = Vec::new();
        let scoped = window && settings.application_audio();
        if scoped != binding.is_some() {
            return Err(ERROR_APP_TARGET);
        }
        if settings.audio_system {
            let route = match binding {
                Some(binding) => Self::Application(binding),
                None => Self::System,
            };
            requests.push((route, settings.audio_system_gain));
        }
        if settings.audio_microphone {
            requests.push((
                Self::Microphone(settings.audio_microphone_device_id.clone()),
                settings.audio_microphone_gain,
            ));
        }
        Ok(requests)
    }

    pub fn source(&self) -> Source {
        match self {
            Self::System => Source::System,
            Self::Application(_) => Source::Application,
            Self::Microphone(_) => Source::Microphone,
        }
    }
}

pub(super) enum Format {
    Native(*mut WAVEFORMATEX),
    Pcm(WAVEFORMATEX),
}

impl Format {
    pub fn ptr(&self) -> *const WAVEFORMATEX {
        match self {
            Self::Native(p) => *p,
            Self::Pcm(format) => format,
        }
    }
}

impl Drop for Format {
    fn drop(&mut self) {
        if let Self::Native(p) = self {
            unsafe { CoTaskMemFree(Some((*p).cast())) };
        }
    }
}

impl Route {
    pub fn check(&self) -> Result<(), String> {
        if let Self::Application(binding) = self
            && !binding.live()
        {
            return Err("application no longer active".to_owned());
        }
        Ok(())
    }

    pub(super) fn client(&self, stop: &AtomicBool) -> Result<(IAudioClient, Format, u32), String> {
        // The virtual process loopback device has no chosen hardware mix
        // format. Request shared stereo PCM and let Windows convert to it.
        let (endpoint, selected, flags) = match self {
            Self::Application(binding) => {
                let client = process_audio::activate(binding, stop)?;
                return Ok((
                    client,
                    Format::Pcm(WAVEFORMATEX {
                        wFormatTag: WAVE_FORMAT_PCM as u16,
                        nChannels: 2,
                        nSamplesPerSec: MIX_RATE,
                        nAvgBytesPerSec: MIX_RATE * 4,
                        nBlockAlign: 4,
                        wBitsPerSample: 16,
                        cbSize: 0,
                    }),
                    AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
                ));
            }
            Self::Microphone(id) => (eCapture, id.trim(), 0),
            Self::System => (eRender, "", AUDCLNT_STREAMFLAGS_LOOPBACK),
        };
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
                .map_err(|_| "audio enumerator unavailable")?;
        let device = if !selected.is_empty() {
            let wide: Vec<u16> = selected.encode_utf16().chain([0]).collect();
            unsafe { enumerator.GetDevice(PCWSTR(wide.as_ptr())) }
                .map_err(|_| "selected microphone unavailable")?
        } else {
            unsafe { enumerator.GetDefaultAudioEndpoint(endpoint, eConsole) }
                .map_err(|_| "audio endpoint unavailable")?
        };
        let client: IAudioClient =
            unsafe { device.Activate(CLSCTX_ALL, None) }.map_err(|_| "audio client unavailable")?;
        let format = unsafe { client.GetMixFormat() }.map_err(|_| "audio format unavailable")?;
        if format.is_null() {
            return Err("empty audio format".into());
        }
        Ok((client, Format::Native(format), flags))
    }
}

#[test]
fn scoped_playback_never_resolves_to_default_and_microphone_selection_is_independent() {
    let mut settings = RecordingSettings::default();
    assert_eq!(
        Route::<u32>::plan(&settings, true, None).unwrap(),
        [(Route::System, 100)]
    );
    settings.audio_window_only = true;
    settings.audio_microphone = true;
    settings.audio_microphone_device_id = "chosen".into();
    assert_eq!(
        Route::<u32>::plan(&settings, true, None),
        Err(ERROR_APP_TARGET)
    );
    let microphone = (Route::Microphone("chosen".into()), 100);
    assert_eq!(
        Route::plan(&settings, true, Some(15)).unwrap(),
        [
            (Route::Application(15), 100),
            (Route::Microphone("chosen".into()), 100)
        ]
    );
    assert_eq!(
        Route::<u32>::plan(&settings, false, None).unwrap(),
        [(Route::System, 100), microphone]
    );
    assert_eq!(
        Route::plan(&settings, false, Some(15)),
        Err(ERROR_APP_TARGET)
    );
    settings.audio_system = false;
    assert_eq!(
        Route::plan(&settings, true, Some(15)),
        Err(ERROR_APP_TARGET)
    );
    assert_eq!(
        Route::<u32>::plan(&settings, true, None).unwrap(),
        [(Route::Microphone("chosen".into()), 100)]
    );
}
