use std::{
    collections::HashSet,
    time::{Duration, SystemTime},
};

use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use crate::{
    AudioCodec, AudioContainer, AudioFormat, Capabilities, ClientFuture, ClientRequest, Error,
    MediaCandidate, Playlist, PlaylistId, Result, Track, VideoId, YoutubeClient, net, playlist,
};

const PLAYER: &str = "https://youtubei.googleapis.com/youtubei/v1/player?prettyPrint=false";
const SEARCH: &str = "https://youtubei.googleapis.com/youtubei/v1/search?prettyPrint=false";
const BROWSE: &str = "https://youtubei.googleapis.com/youtubei/v1/browse?prettyPrint=false";
const VISITOR: &str = "https://youtubei.googleapis.com/youtubei/v1/visitor_id";
const DEFAULT_CLIENT_VERSION: &str = "1.65.10";
const MAX_PLAYLIST_PAGES: usize = 6;

/// Anonymous InnerTube player for metadata and directly playable adaptive audio.
/// The default uses the visionOS client. Select Android VR explicitly with
/// [Self::android_vr] or [Self::with_client_version].
pub struct InnerTube {
    name: &'static str,
    client: Value,
    user_agent: HeaderValue,
}

impl InnerTube {
    pub fn android_vr() -> Self {
        Self::with_client_version(DEFAULT_CLIENT_VERSION).expect("constant Android VR profile")
    }

    /// Set the Android VR client version for compatibility with the current service.
    pub fn with_client_version(version: &str) -> Result<Self> {
        if version.len() > 32
            || version.split('.').count() != 3
            || version
                .split('.')
                .any(|part| part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()))
        {
            return Err(Error::Configuration("invalid Android VR client version"));
        }
        let user_agent = HeaderValue::from_str(&format!(
            "com.google.android.apps.youtube.vr.oculus/{version} (Linux; Android 12L; Oculus Quest 3)"
        ))
        .map_err(|_| Error::Configuration("invalid Android VR user agent"))?;
        Ok(Self {
            name: "innertube-android-vr",
            client: json!({
                "clientName": "ANDROID_VR",
                "clientVersion": version,
                "androidSdkVersion": 32,
                "osName": "Android",
                "osVersion": "12L",
                "deviceMake": "Oculus",
                "deviceModel": "Quest 3",
                "hl": "en",
            }),
            user_agent,
        })
    }

    /// Select the visionOS player profile for this provider.
    pub fn vision_os() -> Self {
        Self {
            name: "innertube-visionos",
            client: json!({
                "clientName": "VISIONOS",
                "clientVersion": "1.02",
                "deviceMake": "Apple",
                "deviceModel": "RealityDevice17,1",
                "osName": "visionOS",
                "osVersion": "26.5.23O471",
                "hl": "en",
            }),
            user_agent: HeaderValue::from_static(
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15",
            ),
        }
    }

    async fn player(&self, id: VideoId, request: ClientRequest<'_>) -> Result<PlayerResponse> {
        let body = json!({
            "context": {"client": self.client},
            "videoId": id.as_str(),
        });
        let response = self.post(PLAYER, &body, request).await?;
        PlayerResponse::parse(id, response)
    }

    async fn post(
        &self,
        endpoint: &'static str,
        body: &Value,
        request: ClientRequest<'_>,
    ) -> Result<Value> {
        let headers = self.request_headers(request).await?;
        let url = Url::parse(endpoint).expect("constant InnerTube endpoint");
        request
            .net
            .post_json(&url, headers, body, request.cancel)
            .await
    }

    async fn request_headers(&self, request: ClientRequest<'_>) -> Result<HeaderMap> {
        let visitor = self.visitor(request).await?;
        let mut headers = HeaderMap::new();
        headers.insert(header::USER_AGENT, self.user_agent.clone());
        headers.insert(HeaderName::from_static("x-goog-visitor-id"), visitor);
        Ok(headers)
    }

    async fn load_playlist(
        &self,
        id: &PlaylistId,
        limit: usize,
        request: ClientRequest<'_>,
    ) -> Result<Playlist> {
        let headers = self.request_headers(request).await?;
        let url = Url::parse(BROWSE).expect("constant InnerTube browse endpoint");
        let body =
            json!({"context": {"client": self.client}, "browseId": format!("VL{}", id.as_str())});
        let (title, mut page) = {
            let response = request
                .net
                .post_json(&url, headers.clone(), &body, request.cancel)
                .await?;
            playlist::initial_page(&response, id)?
        };
        let mut result = Playlist::new(id.clone());
        result.title = title;
        let mut tokens = HashSet::new();
        for page_number in 1..=MAX_PLAYLIST_PAGES {
            let remaining = limit - result.tracks.len();
            result.has_more = page.tracks.len() > remaining || page.continuation.is_some();
            result
                .tracks
                .extend(page.tracks.into_iter().take(remaining));
            result.skipped_unavailable += page.skipped;
            let Some(token) = page.continuation else {
                break;
            };
            if result.tracks.len() == limit || page_number == MAX_PLAYLIST_PAGES {
                break;
            }
            if !tokens.insert(token.clone()) {
                return Err(Error::InvalidResponse);
            }
            let body = json!({"context": {"client": self.client}, "continuation": token});
            let response = request
                .net
                .post_json(&url, headers.clone(), &body, request.cancel)
                .await?;
            page = playlist::continuation_page(&response)?;
        }
        Ok(result)
    }

    async fn visitor(&self, request: ClientRequest<'_>) -> Result<HeaderValue> {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::USER_AGENT,
            HeaderValue::from_static("com.google.android.youtube/21.02.35 (Linux; Android 11)"),
        );
        let body = json!({
            "context": {
                "client": {
                    "clientName": "ANDROID",
                    "clientVersion": "21.02.35",
                    "androidSdkVersion": 30,
                },
            },
        });
        let url = Url::parse(VISITOR).expect("constant InnerTube visitor endpoint");
        let response = request
            .net
            .post_json(&url, headers, &body, request.cancel)
            .await?;
        let value = response
            .pointer("/responseContext/visitorData")
            .and_then(Value::as_str)
            .filter(|value| {
                !value.is_empty()
                    && value.len() <= 2048
                    && value.bytes().all(|byte| byte.is_ascii_graphic())
            })
            .ok_or(Error::InvalidResponse)?;
        let mut header = HeaderValue::from_str(value).map_err(|_| Error::InvalidResponse)?;
        header.set_sensitive(true);
        Ok(header)
    }
}

impl Default for InnerTube {
    fn default() -> Self {
        Self::vision_os()
    }
}

impl YoutubeClient for InnerTube {
    fn name(&self) -> &'static str {
        self.name
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            metadata: true,
            media_formats: true,
        }
    }

    fn supports_search(&self) -> bool {
        true
    }

    fn supports_playlists(&self) -> bool {
        true
    }

    fn playlist<'a>(
        &'a self,
        id: &'a PlaylistId,
        limit: usize,
        request: ClientRequest<'a>,
    ) -> ClientFuture<'a, Playlist> {
        Box::pin(self.load_playlist(id, limit, request))
    }

    fn search<'a>(
        &'a self,
        query: &'a str,
        limit: usize,
        request: ClientRequest<'a>,
    ) -> ClientFuture<'a, Vec<Track>> {
        Box::pin(async move {
            let body = json!({
                "context": {"client": self.client},
                "query": query,
                "params": "EgIQAQ==",
            });
            let response = self.post(SEARCH, &body, request).await?;
            crate::search::video_results(&response, limit)
        })
    }

    fn metadata<'a>(&'a self, id: VideoId, request: ClientRequest<'a>) -> ClientFuture<'a, Track> {
        Box::pin(async move { Ok(self.player(id, request).await?.track(id)) })
    }

    fn formats<'a>(
        &'a self,
        id: VideoId,
        request: ClientRequest<'a>,
    ) -> ClientFuture<'a, Vec<MediaCandidate>> {
        Box::pin(async move {
            self.player(id, request)
                .await?
                .candidates(SystemTime::now())
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlayerResponse {
    video_details: VideoDetails,
    streaming_data: Option<StreamingData>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VideoDetails {
    video_id: String,
    title: Option<String>,
    author: Option<String>,
    channel_id: Option<String>,
    length_seconds: Option<String>,
    thumbnail: Option<Thumbnails>,
    is_live: Option<bool>,
}

#[derive(Deserialize)]
struct Thumbnails {
    thumbnails: Vec<Thumbnail>,
}

#[derive(Deserialize)]
struct Thumbnail {
    url: String,
    width: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StreamingData {
    expires_in_seconds: Option<String>,
    #[serde(default)]
    adaptive_formats: Vec<AdaptiveFormat>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AdaptiveFormat {
    mime_type: Option<String>,
    url: Option<String>,
    signature_cipher: Option<String>,
    cipher: Option<String>,
    bitrate: Option<u32>,
    audio_channels: Option<u16>,
    audio_sample_rate: Option<String>,
    content_length: Option<String>,
    audio_track: Option<AudioTrack>,
    is_drc: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AudioTrack {
    audio_is_default: Option<bool>,
}

impl PlayerResponse {
    fn parse(id: VideoId, response: Value) -> Result<Self> {
        match response
            .pointer("/playabilityStatus/status")
            .and_then(Value::as_str)
        {
            Some("OK") => {}
            Some("LOGIN_REQUIRED" | "AGE_CHECK_REQUIRED") => {
                return Err(Error::AuthenticationRequired);
            }
            Some("ERROR" | "LIVE_STREAM_OFFLINE") => return Err(Error::MediaUnavailable),
            Some("UNPLAYABLE") if geographically_restricted(&response) => {
                return Err(Error::GeoRestricted);
            }
            Some(_) => return Err(Error::AccessDenied),
            None => return Err(Error::InvalidResponse),
        }
        let result: Self = serde_json::from_value(response).map_err(|_| Error::InvalidResponse)?;
        if result.video_details.video_id != id.as_str() {
            return Err(Error::InvalidResponse);
        }
        Ok(result)
    }

    fn track(self, id: VideoId) -> Track {
        let video = self.video_details;
        let thumbnail = video.thumbnail.and_then(|entries| {
            entries
                .thumbnails
                .into_iter()
                .filter_map(|entry| {
                    let url = crate::source::clean_thumbnail(Url::parse(&entry.url).ok()?)?;
                    Some((entry.width.unwrap_or_default(), url))
                })
                .max_by_key(|(width, _)| *width)
                .map(|(_, url)| url)
        });
        Track {
            title: video.title,
            channel: video.author,
            channel_id: video.channel_id,
            duration: video
                .length_seconds
                .as_deref()
                .and_then(|seconds| seconds.parse().ok())
                .map(Duration::from_secs),
            thumbnail,
            is_live: video.is_live,
            ..Track::new(id)
        }
    }

    fn candidates(self, now: SystemTime) -> Result<Vec<MediaCandidate>> {
        if self.video_details.is_live == Some(true) {
            return Err(Error::UnsupportedFormat);
        }
        let streaming = self.streaming_data.ok_or(Error::MediaUnavailable)?;
        let expires = streaming
            .expires_in_seconds
            .as_deref()
            .and_then(|seconds| seconds.parse().ok())
            .and_then(|seconds| now.checked_add(Duration::from_secs(seconds)));
        let mut candidates = Vec::new();
        let mut needs_script = false;
        let mut denied = false;
        for item in streaming.adaptive_formats {
            let Some(format) = item.audio_format() else {
                continue;
            };
            match item.candidate(format, expires) {
                Ok(candidate) => candidates.push(candidate),
                Err(Error::PlayerScriptRequired) => needs_script = true,
                Err(Error::DestinationDenied) => denied = true,
                Err(Error::UnsupportedFormat) => {}
                Err(error) => return Err(error),
            }
            if candidates.len() > 64 {
                return Err(Error::LimitExceeded);
            }
        }
        if candidates.is_empty() {
            return Err(if denied {
                Error::DestinationDenied
            } else if needs_script {
                Error::PlayerScriptRequired
            } else {
                Error::UnsupportedFormat
            });
        }
        Ok(candidates)
    }
}

impl AdaptiveFormat {
    fn audio_format(&self) -> Option<AudioFormat> {
        let mut mime = self.mime_type.as_deref()?.split(';');
        let media_type = mime.next()?.trim();
        let codec = mime
            .find_map(|part| part.trim().strip_prefix("codecs="))?
            .trim()
            .trim_matches('"');
        let (container, codec) = match (media_type, codec) {
            ("audio/webm", "opus") => (AudioContainer::WebM, AudioCodec::Opus),
            ("audio/mp4", "mp4a.40.2") => (AudioContainer::Mp4, AudioCodec::AacLc),
            _ => return None,
        };
        if self.is_drc == Some(true)
            || self
                .audio_track
                .as_ref()
                .is_some_and(|track| track.audio_is_default == Some(false))
        {
            return None;
        }
        Some(AudioFormat {
            bitrate: self.bitrate,
            channels: self.audio_channels,
            sample_rate: self
                .audio_sample_rate
                .as_deref()
                .and_then(|value| value.parse().ok()),
            ..AudioFormat::new(container, codec)
        })
    }

    fn candidate(self, format: AudioFormat, expires: Option<SystemTime>) -> Result<MediaCandidate> {
        let url = self
            .url
            .as_deref()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                if self.signature_cipher.is_some() || self.cipher.is_some() {
                    Error::PlayerScriptRequired
                } else {
                    Error::UnsupportedFormat
                }
            })?;
        let mut candidate = MediaCandidate::new(url, format)?;
        if !net::youtube_media_url(&candidate.url) {
            return Err(Error::DestinationDenied);
        }
        let url_expiry = candidate.url.query_pairs().find_map(|(key, value)| {
            if key != "expire" {
                return None;
            }
            SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(value.parse::<u64>().ok()?))
        });
        candidate.expires_at = expires.into_iter().chain(url_expiry).min();
        candidate.redirects = net::Redirects::YoutubeCdn;
        candidate.content_length = self
            .content_length
            .as_deref()
            .and_then(|value| value.parse::<u64>().ok())
            .or_else(|| {
                candidate.url.query_pairs().find_map(|(key, value)| {
                    (key == "clen").then(|| value.parse::<u64>().ok()).flatten()
                })
            })
            .filter(|&value| value > 0);
        Ok(candidate)
    }
}

fn geographically_restricted(response: &Value) -> bool {
    [
        "/playabilityStatus/reason",
        "/playabilityStatus/errorScreen/playerErrorMessageRenderer/subreason/simpleText",
        "/playabilityStatus/errorScreen/playerErrorMessageRenderer/subreason/runs/0/text",
    ]
    .into_iter()
    .filter_map(|path| response.pointer(path).and_then(Value::as_str))
    .any(|reason| {
        let reason = reason.to_ascii_lowercase();
        reason.contains("in your country") || reason.contains("in your region")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "abcDEF01_-z";

    #[test]
    fn classifies_denials_and_checks_video_identity() {
        let id = ID.parse().unwrap();
        for (status, error) in [
            ("LOGIN_REQUIRED", Error::AuthenticationRequired),
            ("CONTENT_CHECK_REQUIRED", Error::AccessDenied),
            ("ERROR", Error::MediaUnavailable),
        ] {
            assert!(matches!(
                PlayerResponse::parse(id, json!({"playabilityStatus": {"status": status}})),
                Err(actual) if actual == error
            ));
        }
        assert!(matches!(
            PlayerResponse::parse(
                id,
                json!({
                    "playabilityStatus": {"status": "UNPLAYABLE", "reason": "Unavailable in your country"},
                })
            ),
            Err(Error::GeoRestricted)
        ));
        assert!(matches!(
            PlayerResponse::parse(
                id,
                json!({
                    "playabilityStatus": {"status": "OK"},
                    "videoDetails": {"videoId": "abcDEF01_-x"},
                })
            ),
            Err(Error::InvalidResponse)
        ));
    }

    #[test]
    fn accepts_direct_audio_and_reports_cipher_only_or_foreign_urls() {
        let id = ID.parse().unwrap();
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1000);
        let decode = |format: Value| {
            PlayerResponse::parse(
                id,
                json!({
                    "playabilityStatus": {"status": "OK"},
                    "videoDetails": {"videoId": ID},
                    "streamingData": {"expiresInSeconds": "100", "adaptiveFormats": [format]},
                }),
            )
            .unwrap()
            .candidates(now)
        };
        let direct = decode(json!({
            "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"",
            "url": "https://r1.fixture.googlevideo.com/videoplayback?expire=1050&opaque=secret&clen=2048",
            "audioSampleRate": "48000",
        }))
        .unwrap();
        assert_eq!(direct[0].format.codec, AudioCodec::AacLc);
        assert_eq!(direct[0].format.sample_rate, Some(48000));
        assert_eq!(direct[0].expires_at, Some(now + Duration::from_secs(50)));
        assert_eq!(direct[0].content_length, Some(2048));
        assert!(!format!("{direct:?}").contains("secret"));
        assert!(matches!(
            decode(json!({
                "mimeType": "audio/webm; codecs=\"opus\"", "signatureCipher": "s=fixture",
            })),
            Err(Error::PlayerScriptRequired)
        ));
        assert!(matches!(
            decode(json!({
                "mimeType": "audio/webm; codecs=\"opus\"",
                "url": "https://googlevideo.com.example.org/videoplayback",
            })),
            Err(Error::DestinationDenied)
        ));
    }
}
