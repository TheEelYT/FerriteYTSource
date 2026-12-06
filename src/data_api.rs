use std::time::Duration;

use hyper::header::{HeaderName, HeaderValue};
use serde::Deserialize;
use url::Url;

use crate::{
    Capabilities, ClientFuture, ClientRequest, Error, Result, Track, VideoId, YoutubeClient,
};

/// Retrieves public video metadata through YouTube's documented Data API.
pub struct DataApi {
    key: HeaderValue,
}

impl DataApi {
    pub fn new(api_key: &str) -> Result<Self> {
        if api_key.is_empty()
            || api_key.len() > 256
            || !api_key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            return Err(Error::Configuration("invalid YouTube Data API key"));
        }
        let mut key = HeaderValue::from_str(api_key)
            .map_err(|_| Error::Configuration("invalid YouTube Data API key"))?;
        key.set_sensitive(true);
        Ok(Self { key })
    }
}

impl YoutubeClient for DataApi {
    fn name(&self) -> &'static str {
        "youtube-data-api"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            metadata: true,
            media_formats: false,
        }
    }

    fn metadata<'a>(&'a self, id: VideoId, request: ClientRequest<'a>) -> ClientFuture<'a, Track> {
        Box::pin(async move {
            let mut url = Url::parse("https://www.googleapis.com/youtube/v3/videos")
                .expect("constant Data API URL");
            url.query_pairs_mut()
                .append_pair("id", id.as_str())
                .append_pair("part", "snippet,contentDetails")
                .append_pair("fields", "items(id,snippet(title,channelTitle,channelId,liveBroadcastContent,thumbnails),contentDetails(duration))");
            let value = request
                .net
                .json(
                    &url,
                    Some((HeaderName::from_static("x-goog-api-key"), self.key.clone())),
                    request.cancel,
                )
                .await?;
            metadata(id, value)
        })
    }
}

#[derive(Deserialize)]
struct Response {
    items: Vec<Item>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    id: String,
    snippet: Option<Snippet>,
    content_details: Option<Details>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Snippet {
    title: Option<String>,
    channel_title: Option<String>,
    channel_id: Option<String>,
    live_broadcast_content: Option<String>,
    thumbnails: Option<std::collections::HashMap<String, Thumbnail>>,
}

#[derive(Deserialize)]
struct Details {
    duration: Option<String>,
}

#[derive(Deserialize)]
struct Thumbnail {
    url: Option<String>,
}

pub(crate) fn metadata(id: VideoId, value: serde_json::Value) -> Result<Track> {
    let mut response: Response =
        serde_json::from_value(value).map_err(|_| Error::InvalidResponse)?;
    if response.items.is_empty() {
        return Err(Error::NotFound);
    }
    if response.items.len() != 1 || response.items[0].id != id.as_str() {
        return Err(Error::InvalidResponse);
    }
    let item = response.items.pop().ok_or(Error::InvalidResponse)?;
    let snippet = item.snippet.unwrap_or_default();
    let thumbnail = snippet.thumbnails.and_then(|options| {
        ["maxres", "standard", "high", "medium", "default"]
            .iter()
            .find_map(|key| {
                options
                    .get(*key)?
                    .url
                    .as_ref()
                    .and_then(|value| Url::parse(value).ok())
                    .and_then(crate::source::clean_thumbnail)
            })
    });
    let is_live = match snippet.live_broadcast_content.as_deref() {
        Some("live") => Some(true),
        Some("none" | "upcoming") => Some(false),
        _ => None,
    };
    let duration = item
        .content_details
        .and_then(|details| parse_duration(details.duration?.as_str()));
    Ok(Track {
        title: snippet.title,
        channel: snippet.channel_title,
        channel_id: snippet.channel_id,
        duration,
        thumbnail,
        is_live,
        ..Track::new(id)
    })
}

fn parse_duration(s: &str) -> Option<Duration> {
    let mut s = s.strip_prefix('P')?;
    let mut seconds = 0u64;
    let mut has_component = false;
    if let Some((days, rest)) = s.split_once('D') {
        seconds = days.parse::<u64>().ok()?.checked_mul(86_400)?;
        s = rest;
        has_component = true;
    }
    if !s.is_empty() {
        s = s.strip_prefix('T')?;
        if s.is_empty() {
            return None;
        }
        for (unit, multiplier) in [('H', 3600), ('M', 60), ('S', 1)] {
            if let Some((quantity, rest)) = s.split_once(unit) {
                seconds =
                    seconds.checked_add(quantity.parse::<u64>().ok()?.checked_mul(multiplier)?)?;
                s = rest;
                has_component = true;
            }
        }
    }
    (has_component && s.is_empty()).then(|| Duration::from_secs(seconds))
}
