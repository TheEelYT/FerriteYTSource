use serde_json::Value;

use crate::{
    Error, PlaylistId, Result, Track, VideoId,
    search::{rendered_video, text},
};

/// The ordered batch returned by a YouTube playlist load.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Playlist {
    pub id: PlaylistId,
    pub title: Option<String>,
    pub tracks: Vec<Track>,
    /// The video selected by the input watch link, even when outside the returned batch.
    pub selected: Option<VideoId>,
    /// Unavailable entries visible in the pages fetched. YouTube may hide some entries.
    pub skipped_unavailable: usize,
    /// The load stopped at a track or page limit with entries or pages remaining.
    pub has_more: bool,
}

impl Playlist {
    pub fn new(id: PlaylistId) -> Self {
        Self {
            id,
            title: None,
            tracks: Vec::new(),
            selected: None,
            skipped_unavailable: 0,
            has_more: false,
        }
    }
}

pub(crate) struct Page {
    pub tracks: Vec<Track>,
    pub skipped: usize,
    pub continuation: Option<String>,
}

pub(crate) fn initial_page(response: &Value, id: &PlaylistId) -> Result<(Option<String>, Page)> {
    validate_alerts(response)?;
    let contents = response.get("contents").ok_or(Error::InvalidResponse)?;
    let (list, items) = match find_list(contents) {
        Some(list) => (Some(list), list_items(list)?),
        None if has_empty_message(contents)
            && response
                .pointer("/metadata/playlistMetadataRenderer")
                .is_some() =>
        {
            (None, &[][..])
        }
        None => return Err(Error::InvalidResponse),
    };
    for reported in [
        response
            .pointer("/header/playlistHeaderRenderer/playlistId")
            .and_then(Value::as_str),
        list.and_then(|value| value.get("playlistId"))
            .and_then(Value::as_str),
    ]
    .into_iter()
    .flatten()
    {
        if reported != id.as_str() {
            return Err(Error::InvalidResponse);
        }
    }
    let title = [
        "/metadata/playlistMetadataRenderer/title",
        "/header/playlistHeaderRenderer/title",
        "/header/pageHeaderRenderer/pageTitle",
        "/sidebar/playlistSidebarRenderer/items/0/playlistSidebarPrimaryInfoRenderer/title",
    ]
    .into_iter()
    .find_map(|path| response.pointer(path).and_then(text));
    Ok((title, page(items, list)?))
}

pub(crate) fn continuation_page(response: &Value) -> Result<Page> {
    validate_alerts(response)?;
    if let Some(list) = response.pointer("/continuationContents/playlistVideoListContinuation") {
        return page(list_items(list)?, Some(list));
    }
    let items = [
        "onResponseReceivedActions",
        "onResponseReceivedEndpoints",
        "onResponseReceivedCommands",
    ]
    .into_iter()
    .filter_map(|key| response.get(key).and_then(Value::as_array))
    .flatten()
    .filter_map(|action| {
        action
            .pointer("/appendContinuationItemsAction/continuationItems")
            .or_else(|| action.pointer("/reloadContinuationItemsCommand/continuationItems"))
            .and_then(Value::as_array)
    })
    .find(|items| {
        items.is_empty()
            || items.iter().any(|item| {
                item.get("playlistVideoRenderer").is_some()
                    || item.get("playlistPanelVideoRenderer").is_some()
                    || item.get("continuationItemRenderer").is_some()
            })
    })
    .ok_or(Error::InvalidResponse)?;
    page(items, None)
}

fn page(items: &[Value], legacy_list: Option<&Value>) -> Result<Page> {
    let mut result = Page {
        tracks: Vec::new(),
        skipped: 0,
        continuation: None,
    };
    for item in items {
        if let Some(renderer) = item
            .get("playlistVideoRenderer")
            .or_else(|| item.get("playlistPanelVideoRenderer"))
        {
            if let Some(track) = rendered_video(renderer) {
                result.tracks.push(track);
            } else {
                result.skipped += 1;
            }
        } else if let Some(continuation) = item.get("continuationItemRenderer") {
            let token = continuation
                .pointer("/continuationEndpoint/continuationCommand/token")
                .or_else(|| {
                    continuation.pointer("/button/buttonRenderer/command/continuationCommand/token")
                })
                .ok_or(Error::InvalidResponse)?;
            set_continuation(&mut result.continuation, token)?;
        }
    }
    if let Some(token) = legacy_list
        .and_then(|list| list.pointer("/continuations/0/nextContinuationData/continuation"))
    {
        set_continuation(&mut result.continuation, token)?;
    }
    Ok(result)
}

fn set_continuation(current: &mut Option<String>, value: &Value) -> Result<()> {
    let token = value
        .as_str()
        .filter(|token| {
            !token.is_empty()
                && token.len() <= 8192
                && token.bytes().all(|byte| byte.is_ascii_graphic())
        })
        .ok_or(Error::InvalidResponse)?;
    if let Some(current) = current {
        if current != token {
            return Err(Error::InvalidResponse);
        }
    } else {
        *current = Some(token.to_owned());
    }
    Ok(())
}

fn list_items(list: &Value) -> Result<&[Value]> {
    if !list.is_object() {
        return Err(Error::InvalidResponse);
    }
    match list.get("contents") {
        Some(Value::Array(items)) => Ok(items),
        None if list.get("continuations").is_none() => Ok(&[]),
        _ => Err(Error::InvalidResponse),
    }
}

fn find_list(value: &Value) -> Option<&Value> {
    if let Some(list) = value.get("playlistVideoListRenderer") {
        return Some(list);
    }
    browse_children(value).find_map(find_list)
}

fn has_empty_message(value: &Value) -> bool {
    value
        .pointer("/messageRenderer/text")
        .and_then(text)
        .is_some_and(|message| {
            let message = message.trim().to_ascii_lowercase();
            message.contains("playlist has no videos")
                || message.contains("no videos in this playlist")
        })
        || browse_children(value).any(has_empty_message)
}

fn browse_children(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten().chain(
        [
            "singleColumnBrowseResultsRenderer",
            "twoColumnBrowseResultsRenderer",
            "tabs",
            "tabRenderer",
            "content",
            "sectionListRenderer",
            "contents",
            "itemSectionRenderer",
        ]
        .into_iter()
        .filter_map(|key| value.get(key)),
    )
}

fn validate_alerts(response: &Value) -> Result<()> {
    if let Some(alert) = response
        .get("alerts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|value| value.get("alertRenderer"))
        .find(|alert| alert.get("type").and_then(Value::as_str) == Some("ERROR"))
    {
        let message = alert
            .get("text")
            .and_then(text)
            .unwrap_or_default()
            .to_ascii_lowercase();
        return Err(
            if message.contains("private") || message.contains("sign in") {
                Error::AuthenticationRequired
            } else if message.contains("does not exist")
                || message.contains("not found")
                || message.contains("unavailable")
            {
                Error::NotFound
            } else {
                Error::AccessDenied
            },
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn reads_legacy_continuation_and_rejects_conflicting_tokens() {
        let result = json!({"continuationContents":{"playlistVideoListContinuation":{
            "contents":[{"playlistVideoRenderer":{"videoId":"abcDEF01_-z","lengthSeconds":"42"}}],
            "continuations":[{"nextContinuationData":{"continuation":"page-two"}}],
        }}});
        let page = continuation_page(&result).unwrap();
        assert_eq!(page.tracks[0].duration.unwrap().as_secs(), 42);
        assert_eq!(page.continuation.as_deref(), Some("page-two"));
        let conflicting = json!({"continuationContents":{"playlistVideoListContinuation":{
            "contents":[{"continuationItemRenderer":{"continuationEndpoint":{
                "continuationCommand":{"token":"different"}
            }}}],
            "continuations":[{"nextContinuationData":{"continuation":"page-two"}}],
        }}});
        assert!(matches!(
            continuation_page(&conflicting),
            Err(Error::InvalidResponse)
        ));
    }

    #[test]
    fn distinguishes_empty_private_and_wrong_playlist_responses() {
        let id = "PL_fixture".parse().unwrap();
        let empty = json!({
            "metadata":{"playlistMetadataRenderer":{"title":"Empty playlist"}},
            "contents":{"sectionListRenderer":{"contents":[{"messageRenderer":{
                "text":{"simpleText":"This playlist has no videos."}
            }}]}}
        });
        let (title, page) = initial_page(&empty, &id).unwrap();
        assert_eq!(title.as_deref(), Some("Empty playlist"));
        assert!(page.tracks.is_empty());
        assert!(page.continuation.is_none());
        let private = json!({"alerts":[{"alertRenderer":{"type":"ERROR","text":{"simpleText":"This playlist is private."}}}]});
        assert!(matches!(
            initial_page(&private, &id),
            Err(Error::AuthenticationRequired)
        ));
        let mismatch = json!({"contents":{"playlistVideoListRenderer":{"playlistId":"PL_wrong","contents":[]}}});
        assert!(matches!(
            initial_page(&mismatch, &id),
            Err(Error::InvalidResponse)
        ));
    }
}
