//! Native YouTube metadata, adaptive audio resolution, and streaming for FerritePlayer.
#![forbid(unsafe_code)]

mod client;
mod data_api;
mod format;
mod innertube;
mod input;
mod net;
#[cfg(feature = "player")]
mod player;
mod playlist;
mod search;
mod source;
#[cfg(test)]
#[path = "../tests/internal/source.rs"]
mod tests;

pub use client::{AuthorizedMedia, Capabilities, ClientFuture, ClientRequest, YoutubeClient};
pub use data_api::DataApi;
pub use format::{AudioCodec, AudioContainer, AudioFormat, FormatPolicy, MediaCandidate};
pub use innertube::InnerTube;
pub use input::{InputOptions, PlaylistId, SearchKind, VideoId, YoutubeInput};
pub use net::{NetworkOptions, Proxy};
pub use playlist::Playlist;
pub use source::{MediaStream, Track, YoutubeSource, YoutubeSourceConfig};
pub use tokio_util::sync::CancellationToken;

pub type Result<T> = std::result::Result<T, Error>;

/// Errors use fixed messages and never include request URLs, media locators or credentials.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    #[error("invalid configuration: {0}")]
    Configuration(&'static str),
    #[error("invalid YouTube input: {0}")]
    InvalidInput(&'static str),
    #[error("input is not a recognized YouTube video")]
    Unrecognized,
    #[error("no enabled client supports this operation")]
    UnsupportedOperation,
    #[error("no matching video was found")]
    NotFound,
    #[error("no authorized media was supplied for this video")]
    MediaUnavailable,
    #[error("the media locator has expired")]
    Expired,
    #[error("none of the offered media formats meets the playback policy")]
    UnsupportedFormat,
    #[error("the audio locators require a YouTube player script")]
    PlayerScriptRequired,
    #[error("the destination or redirect was denied")]
    DestinationDenied,
    #[error("proxy configuration conflicts with the requested route")]
    ProxyRoute,
    #[error("the configured proxy failed")]
    ProxyFailure,
    #[error("the remote service requires authentication")]
    AuthenticationRequired,
    #[error("the remote service denied access")]
    AccessDenied,
    #[error("the YouTube media CDN denied the audio request (HTTP {status})")]
    MediaAccessDenied { status: u16 },
    #[error("the media is geographically restricted")]
    GeoRestricted,
    #[error("the remote service rate-limited the request")]
    RateLimited,
    #[error("the remote service failed temporarily")]
    Temporary,
    #[error("the network request failed")]
    Network,
    #[error("the operation timed out")]
    Timeout,
    #[error("the operation was cancelled")]
    Cancelled,
    #[error("the remote response was malformed or unexpected")]
    InvalidResponse,
    #[error("the response exceeded the configured limit")]
    LimitExceeded,
    #[error("the response ended before the advertised length")]
    Truncated,
}
