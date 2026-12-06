use std::{collections::HashSet, sync::Arc, time::Duration};

use bytes::Bytes;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use url::Url;

use crate::{
    AudioFormat, CancellationToken, Capabilities, ClientFuture, ClientRequest, Error, FormatPolicy,
    InputOptions, MediaCandidate, NetworkOptions, Playlist, PlaylistId, Result, VideoId,
    YoutubeClient, YoutubeInput,
    net::{MediaDownload, Transport, bounded},
};

/// Stable queue identity and optional display metadata, independent of media locators.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Track {
    pub id: VideoId,
    pub title: Option<String>,
    pub channel: Option<String>,
    pub channel_id: Option<String>,
    pub duration: Option<Duration>,
    pub thumbnail: Option<Url>,
    pub is_live: Option<bool>,
    pub playlist: Option<PlaylistId>,
    pub start: Option<Duration>,
}

impl Track {
    pub const fn new(id: VideoId) -> Self {
        Self {
            id,
            title: None,
            channel: None,
            channel_id: None,
            duration: None,
            thumbnail: None,
            is_live: None,
            playlist: None,
            start: None,
        }
    }

    pub fn canonical_url(&self) -> String {
        self.id.canonical_url()
    }

    fn sanitize_metadata(&mut self) {
        self.title = clean_text(self.title.take(), 256);
        self.channel = clean_text(self.channel.take(), 256);
        self.channel_id = clean_text(self.channel_id.take(), 128);
        self.thumbnail = self.thumbnail.take().and_then(clean_thumbnail);
    }
}

#[derive(Clone)]
pub struct YoutubeSourceConfig {
    pub input: InputOptions,
    pub network: NetworkOptions,
    pub format: FormatPolicy,
    pub max_resolutions: usize,
    pub max_downloads: usize,
    pub metadata_enabled: bool,
    pub media_enabled: bool,
}

impl Default for YoutubeSourceConfig {
    fn default() -> Self {
        Self {
            input: InputOptions::default(),
            network: NetworkOptions::default(),
            format: FormatPolicy::default(),
            max_resolutions: 8,
            max_downloads: 8,
            metadata_enabled: true,
            media_enabled: true,
        }
    }
}

/// Cloneable source with shared transport and capacity limits.
#[derive(Clone)]
pub struct YoutubeSource(Arc<Source>);

struct Source {
    config: YoutubeSourceConfig,
    net: Transport,
    clients: Vec<Arc<dyn YoutubeClient>>,
    resolutions: Arc<Semaphore>,
    downloads: Arc<Semaphore>,
}

impl YoutubeSource {
    /// Supply only enabled clients, in preferred order. Clones share their capacity limits.
    pub fn new(config: YoutubeSourceConfig, clients: Vec<Arc<dyn YoutubeClient>>) -> Result<Self> {
        if !(1..=32).contains(&clients.len())
            || !(1..=1024).contains(&config.max_resolutions)
            || !(1..=1024).contains(&config.max_downloads)
        {
            return Err(Error::Configuration(
                "expected 1–32 clients and 1–1024 slots per operation",
            ));
        }
        let net = Transport::new(config.network.clone())?;
        let resolutions = Arc::new(Semaphore::new(config.max_resolutions));
        let downloads = Arc::new(Semaphore::new(config.max_downloads));
        let source = Self(Arc::new(Source {
            config,
            net,
            clients,
            resolutions,
            downloads,
        }));
        let caps = source.capabilities();
        tracing::debug!(
            metadata = caps.metadata,
            media_formats = caps.media_formats,
            "YouTube source initialized"
        );
        Ok(source)
    }

    pub fn capabilities(&self) -> Capabilities {
        Capabilities {
            metadata: self.0.config.metadata_enabled
                && self
                    .0
                    .clients
                    .iter()
                    .any(|client| client.capabilities().metadata),
            media_formats: self.0.config.media_enabled
                && self
                    .0
                    .clients
                    .iter()
                    .any(|client| client.capabilities().media_formats),
        }
    }

    pub fn supports_search(&self) -> bool {
        self.0.clients.iter().any(|client| client.supports_search())
    }

    pub fn supports_playlists(&self) -> bool {
        self.0
            .clients
            .iter()
            .any(|client| client.supports_playlists())
    }

    #[cfg(test)]
    pub(crate) fn trust_test_root(&mut self, der: &[u8]) {
        Arc::get_mut(&mut self.0).unwrap().net.trust_test_root(der);
    }

    #[cfg(test)]
    pub(crate) fn pin_test_origins(&mut self, origins: Vec<&'static str>) {
        Arc::get_mut(&mut self.0)
            .unwrap()
            .net
            .pin_test_origins(origins);
    }

    pub fn parse(&self, input: &str) -> Result<Option<YoutubeInput>> {
        self.0.config.input.parse(input)
    }

    /// Resolve metadata without requesting any media bytes.
    pub async fn resolve(&self, input: &str, cancel: &CancellationToken) -> Result<Track> {
        let (id, playlist, start) = match self.parse(input)? {
            Some(YoutubeInput::Video {
                id,
                playlist,
                start,
            }) => (id, playlist, start),
            Some(_) => return Err(Error::UnsupportedOperation),
            None => return Err(Error::Unrecognized),
        };
        if !self.0.config.metadata_enabled {
            return Err(Error::UnsupportedOperation);
        }
        let mut track = self
            .resolve_with(
                cancel,
                |client| client.capabilities().metadata,
                move |client, request| client.metadata(id, request),
            )
            .await?;
        if track.id != id {
            return Err(Error::InvalidResponse);
        }
        track.sanitize_metadata();
        track.start = start;
        track.playlist = playlist;
        Ok(track)
    }

    /// Search ordinary YouTube videos using plain text or an enabled `ytsearch:` prefix.
    /// Returns at most `limit` distinct results in service order. The limit must be 1–50.
    /// An empty list means no matches. Media availability is checked when playback opens.
    pub async fn search(
        &self,
        input: &str,
        limit: usize,
        cancel: &CancellationToken,
    ) -> Result<Vec<Track>> {
        if !(1..=50).contains(&limit) {
            return Err(Error::InvalidInput("search result limit must be 1–50"));
        }
        let query = self.0.config.input.youtube_query(input)?;
        let tracks = self
            .resolve_with(
                cancel,
                |client| client.supports_search(),
                move |client, request| client.search(query, limit, request),
            )
            .await?;
        let mut seen = HashSet::new();
        Ok(tracks
            .into_iter()
            .filter(|track| seen.insert(track.id))
            .take(limit)
            .map(|mut track| {
                track.sanitize_metadata();
                track.playlist = None;
                track.start = None;
                track
            })
            .collect())
    }

    /// Load up to `limit` tracks from a YouTube playlist ID or a link containing `list=`.
    /// The limit must be 1–500. Repeated videos retain their original playlist positions.
    /// A watch link records its selected video independently of the returned batch.
    pub async fn load_playlist(
        &self,
        input: &str,
        limit: usize,
        cancel: &CancellationToken,
    ) -> Result<Playlist> {
        if !(1..=500).contains(&limit) {
            return Err(Error::InvalidInput("playlist track limit must be 1–500"));
        }
        let (id, selected) = self.0.config.input.playlist_selection(input)?;
        if id.as_str().starts_with("RD") {
            return Err(Error::UnsupportedOperation);
        }
        let mut playlist = self
            .resolve_with(
                cancel,
                |client| client.supports_playlists(),
                |client, request| client.playlist(&id, limit, request),
            )
            .await?;
        if playlist.id != id {
            return Err(Error::InvalidResponse);
        }
        playlist.title = clean_text(playlist.title.take(), 256);
        playlist.selected = selected;
        if playlist.tracks.len() > limit {
            playlist.tracks.truncate(limit);
            playlist.has_more = true;
        }
        for track in &mut playlist.tracks {
            track.sanitize_metadata();
            track.playlist = Some(id.clone());
            track.start = None;
        }
        Ok(playlist)
    }

    /// Enumerate media formats without exposing their temporary URLs or downloading their bodies.
    pub async fn formats(
        &self,
        id: VideoId,
        cancel: &CancellationToken,
    ) -> Result<Vec<AudioFormat>> {
        Ok(self
            .candidates(id, cancel)
            .await?
            .into_iter()
            .filter(|candidate| !candidate.expired())
            .map(|candidate| candidate.format)
            .collect())
    }

    /// Resolve a fresh candidate and stream it under the configured resource limits.
    /// The caller owns format decoding. The FerritePlayer adapter applies its own compatibility filter.
    pub async fn open_media(&self, id: VideoId, cancel: &CancellationToken) -> Result<MediaStream> {
        self.open_matching(id, cancel, |_| true).await
    }

    pub(crate) async fn open_matching(
        &self,
        id: VideoId,
        cancel: &CancellationToken,
        supported: impl Fn(AudioFormat) -> bool,
    ) -> Result<MediaStream> {
        bounded(cancel, self.0.config.network.operation_timeout, async {
            let candidates = self.candidates(id, cancel).await?;
            let mut best = None;
            let mut best_score = None;
            let mut expired = false;
            for candidate in candidates {
                if !supported(candidate.format) {
                    continue;
                }
                let Some(score) = self.0.config.format.score(candidate.format) else {
                    continue;
                };
                if candidate.expired() {
                    expired = true;
                } else if best_score.is_none_or(|best| score > best) {
                    best = Some(candidate);
                    best_score = Some(score);
                }
            }
            let candidate = best.ok_or(if expired {
                Error::Expired
            } else {
                Error::UnsupportedFormat
            })?;
            let permit = self
                .0
                .downloads
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| Error::Cancelled)?;
            if candidate.expired() {
                return Err(Error::Expired);
            }
            let download = self.0.net.open_media(&candidate, cancel).await?;
            tracing::debug!(format = ?candidate.format, "media stream opened");
            Ok(MediaStream {
                format: candidate.format,
                source: self.0.clone(),
                download,
                cancel: cancel.clone(),
                permit: Some(permit),
            })
        })
        .await
    }

    async fn candidates(
        &self,
        id: VideoId,
        cancel: &CancellationToken,
    ) -> Result<Vec<MediaCandidate>> {
        if !self.0.config.media_enabled {
            return Err(Error::UnsupportedOperation);
        }
        let result = self
            .resolve_with(
                cancel,
                |client| client.capabilities().media_formats,
                move |client, request| client.formats(id, request),
            )
            .await;
        match result {
            Err(Error::UnsupportedOperation) if self.capabilities().media_formats => {
                Err(Error::MediaUnavailable)
            }
            Ok(formats) if formats.len() > 64 => Err(Error::LimitExceeded),
            Ok(formats) if formats.is_empty() => Err(Error::MediaUnavailable),
            other => other,
        }
    }

    async fn resolve_with<'a, T>(
        &'a self,
        cancel: &'a CancellationToken,
        supports: impl Fn(&dyn YoutubeClient) -> bool,
        operation: impl Fn(&'a dyn YoutubeClient, ClientRequest<'a>) -> ClientFuture<'a, T>,
    ) -> Result<T> {
        bounded(cancel, self.0.config.network.operation_timeout, async {
            let _permit = self
                .0
                .resolutions
                .acquire()
                .await
                .map_err(|_| Error::Cancelled)?;
            for client in &self.0.clients {
                if supports(client.as_ref()) {
                    tracing::debug!(client = client.name(), "trying YouTube source client");
                    let request = ClientRequest {
                        net: &self.0.net,
                        cancel,
                    };
                    match operation(client.as_ref(), request).await {
                        Err(Error::UnsupportedOperation) => continue,
                        result => return result,
                    }
                }
            }
            Err(Error::UnsupportedOperation)
        })
        .await
    }
}

/// Pull-based HTTP media reader. Drop or cancel it to release the connection.
pub struct MediaStream {
    format: AudioFormat,
    source: Arc<Source>,
    download: MediaDownload,
    cancel: CancellationToken,
    permit: Option<OwnedSemaphorePermit>,
}

impl MediaStream {
    pub fn format(&self) -> AudioFormat {
        self.format
    }

    pub async fn next_chunk(&mut self) -> Result<Option<Bytes>> {
        let result = self.download.next(&self.source.net, &self.cancel).await;
        if !matches!(result, Ok(Some(_))) {
            self.permit = None;
        }
        result
    }
}

fn clean_text(value: Option<String>, limit: usize) -> Option<String> {
    let value: String = value?.chars().filter(|&ch| {
        !ch.is_control() && !matches!(ch, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    }).take(limit).collect();
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

pub(crate) fn clean_thumbnail(mut url: Url) -> Option<Url> {
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.as_str().len() > 1024
        || !matches!(url.host_str(), Some("i.ytimg.com" | "img.youtube.com"))
    {
        return None;
    }
    url.set_query(None);
    url.set_fragment(None);
    Some(url)
}
