use std::{fmt, time::SystemTime};

use url::Url;

use crate::{Result, net};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AudioContainer {
    Wav,
    Flac,
    Mp3,
    Ogg,
    WebM,
    Mp4,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AudioCodec {
    Pcm,
    Flac,
    Mp3,
    Opus,
    AacLc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioFormat {
    pub container: AudioContainer,
    pub codec: AudioCodec,
    pub audio_only: bool,
    pub bitrate: Option<u32>,
    pub channels: Option<u16>,
    pub sample_rate: Option<u32>,
}

impl AudioFormat {
    pub const fn new(container: AudioContainer, codec: AudioCodec) -> Self {
        Self {
            container,
            codec,
            audio_only: true,
            bitrate: None,
            channels: None,
            sample_rate: None,
        }
    }

    #[cfg(feature = "player")]
    pub(crate) fn player_supported(self) -> bool {
        use AudioCodec as Codec;
        use AudioContainer as Container;
        match (self.container, self.codec) {
            (Container::Wav, Codec::Pcm)
            | (Container::Flac, Codec::Flac)
            | (Container::Mp3, Codec::Mp3) => true,
            (Container::Ogg, Codec::Opus) => cfg!(feature = "opus") && self.mono_or_stereo(),
            (Container::WebM, Codec::Opus) => cfg!(feature = "webm") && self.mono_or_stereo(),
            (Container::Mp4, Codec::AacLc) => cfg!(feature = "aac") && self.mono_or_stereo(),
            _ => false,
        }
    }

    #[cfg(feature = "player")]
    fn mono_or_stereo(self) -> bool {
        self.channels
            .is_none_or(|channels| matches!(channels, 1 | 2))
    }
}

/// Media supplied by a trusted client with authorization to use the locator.
/// Debug output omits the locator, which is stored separately from track metadata.
#[derive(Clone)]
pub struct MediaCandidate {
    pub format: AudioFormat,
    pub expires_at: Option<SystemTime>,
    pub(crate) url: Url,
    pub(crate) redirects: net::Redirects,
    pub(crate) content_length: Option<u64>,
}

impl MediaCandidate {
    pub fn new(url: &str, format: AudioFormat) -> Result<Self> {
        Ok(Self {
            url: net::parse_origin(url)?,
            format,
            expires_at: None,
            redirects: net::Redirects::SameOrigin,
            content_length: None,
        })
    }

    pub(crate) fn expired(&self) -> bool {
        self.expires_at
            .is_some_and(|expiry| expiry <= SystemTime::now())
    }
}

impl fmt::Debug for MediaCandidate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MediaCandidate")
            .field("format", &self.format)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

/// Selection preferences. A strict bitrate cap excludes formats with unknown bitrate.
#[derive(Clone, Debug)]
pub struct FormatPolicy {
    pub preferred_codec: Option<AudioCodec>,
    pub max_bitrate: Option<u32>,
}

impl Default for FormatPolicy {
    fn default() -> Self {
        Self {
            preferred_codec: Some(AudioCodec::Opus),
            max_bitrate: None,
        }
    }
}

impl FormatPolicy {
    pub(crate) fn score(&self, format: AudioFormat) -> Option<(bool, u32)> {
        if !format.audio_only
            || self
                .max_bitrate
                .is_some_and(|max| format.bitrate.is_none_or(|rate| rate > max))
        {
            return None;
        }
        Some((
            Some(format.codec) == self.preferred_codec,
            format.bitrate.unwrap_or(0),
        ))
    }
}
