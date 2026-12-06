use std::{collections::HashMap, future::Future, pin::Pin};

use url::Url;

use crate::{
    CancellationToken, Error, MediaCandidate, Playlist, PlaylistId, Result, Track, VideoId,
    net::Transport,
};

pub type ClientFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + Send + 'a>>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub metadata: bool,
    pub media_formats: bool,
}

/// Context for a trusted, application-supplied client. Use this transport for JSON requests
/// so metadata and media share the same routing, destination checks and cancellation.
#[derive(Clone, Copy)]
pub struct ClientRequest<'a> {
    pub(crate) net: &'a Transport,
    pub(crate) cancel: &'a CancellationToken,
}

impl<'a> ClientRequest<'a> {
    pub fn cancellation(self) -> &'a CancellationToken {
        self.cancel
    }

    /// Read a bounded JSON response from an HTTPS endpoint.
    pub async fn get_json(self, url: &Url) -> Result<serde_json::Value> {
        self.net.json(url, None, self.cancel).await
    }
}

/// Clients are tried in registration order for the operations they advertise.
/// Return `UnsupportedOperation` to let the source try the next applicable client.
pub trait YoutubeClient: Send + Sync {
    fn name(&self) -> &'static str;

    fn capabilities(&self) -> Capabilities;

    /// Whether this provider supports ordinary YouTube video search.
    fn supports_search(&self) -> bool {
        false
    }

    fn search<'a>(
        &'a self,
        _query: &'a str,
        _limit: usize,
        _request: ClientRequest<'a>,
    ) -> ClientFuture<'a, Vec<Track>> {
        Box::pin(async { Err(Error::UnsupportedOperation) })
    }

    /// Whether this provider supports YouTube playlist loading.
    fn supports_playlists(&self) -> bool {
        false
    }

    fn playlist<'a>(
        &'a self,
        _id: &'a PlaylistId,
        _limit: usize,
        _request: ClientRequest<'a>,
    ) -> ClientFuture<'a, Playlist> {
        Box::pin(async { Err(Error::UnsupportedOperation) })
    }

    fn metadata<'a>(
        &'a self,
        _id: VideoId,
        _request: ClientRequest<'a>,
    ) -> ClientFuture<'a, Track> {
        Box::pin(async { Err(Error::UnsupportedOperation) })
    }

    fn formats<'a>(
        &'a self,
        _id: VideoId,
        _request: ClientRequest<'a>,
    ) -> ClientFuture<'a, Vec<MediaCandidate>> {
        Box::pin(async { Err(Error::UnsupportedOperation) })
    }
}

/// A catalog mapping YouTube IDs to operator-supplied, authorized media renditions.
/// Catalog entries are injected by the application. User input can select a video ID only.
#[derive(Default)]
pub struct AuthorizedMedia {
    entries: HashMap<VideoId, Vec<MediaCandidate>>,
}

impl AuthorizedMedia {
    pub fn insert(&mut self, id: VideoId, formats: Vec<MediaCandidate>) -> Result<()> {
        if formats.is_empty() || formats.len() > 64 {
            return Err(Error::Configuration(
                "each media entry requires 1–64 renditions",
            ));
        }
        self.entries.insert(id, formats);
        Ok(())
    }
}

impl YoutubeClient for AuthorizedMedia {
    fn name(&self) -> &'static str {
        "authorized-media"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            metadata: false,
            media_formats: true,
        }
    }

    fn formats<'a>(
        &'a self,
        id: VideoId,
        _request: ClientRequest<'a>,
    ) -> ClientFuture<'a, Vec<MediaCandidate>> {
        Box::pin(async move {
            self.entries
                .get(&id)
                .cloned()
                .ok_or(Error::UnsupportedOperation)
        })
    }
}
