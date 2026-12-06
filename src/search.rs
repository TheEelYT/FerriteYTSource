use std::{collections::HashSet, time::Duration};

use serde_json::Value;
use url::Url;

use crate::{Error, Result, Track, source::clean_thumbnail};

/// Extract video entries from the ordinary search index in displayed order.
pub(crate) fn video_results(response: &Value, limit: usize) -> Result<Vec<Track>> {
    let sections = [
        "/contents/sectionListRenderer/contents",
        "/contents/twoColumnSearchResultsRenderer/primaryContents/sectionListRenderer/contents",
        "/contents/singleColumnSearchResultsRenderer/primaryContents/sectionListRenderer/contents",
    ]
    .into_iter()
    .find_map(|path| response.pointer(path).and_then(Value::as_array))
    .ok_or(Error::InvalidResponse)?;
    let mut seen = HashSet::new();
    Ok(sections
        .iter()
        .filter_map(|section| section.pointer("/itemSectionRenderer/contents")?.as_array())
        .flatten()
        .filter_map(video_track)
        .filter(|track| seen.insert(track.id))
        .take(limit)
        .collect())
}

fn video_track(item: &Value) -> Option<Track> {
    let item = item.pointer("/richItemRenderer/content").unwrap_or(item);
    let video = [
        "compactVideoRenderer",
        "videoRenderer",
        "videoWithContextRenderer",
    ]
    .into_iter()
    .find_map(|key| item.get(key))?;
    rendered_video(video)
}

pub(crate) fn rendered_video(video: &Value) -> Option<Track> {
    if video.get("isPlayable").and_then(Value::as_bool) == Some(false)
        || video
            .get("unplayableText")
            .is_some_and(|value| !value.is_null())
        || video.get("upcomingEventData").is_some()
        || video.get("isLive").and_then(Value::as_bool) == Some(true)
        || video
            .get("badges")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|badge| {
                matches!(
                    badge
                        .pointer("/metadataBadgeRenderer/style")
                        .and_then(Value::as_str),
                    Some(
                        "BADGE_STYLE_TYPE_LIVE_NOW"
                            | "BADGE_STYLE_TYPE_PREMIERE"
                            | "BADGE_STYLE_TYPE_MEMBERS_ONLY"
                    )
                )
            })
        || video
            .get("thumbnailOverlays")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|overlay| {
                matches!(
                    overlay
                        .pointer("/thumbnailOverlayTimeStatusRenderer/style")
                        .and_then(Value::as_str),
                    Some("LIVE" | "UPCOMING")
                )
            })
    {
        return None;
    }
    let id = video.get("videoId")?.as_str()?.parse().ok()?;
    let title = ["title", "headline"]
        .into_iter()
        .find_map(|key| text(video.get(key)?));
    let owner = ["ownerText", "longBylineText", "shortBylineText"]
        .into_iter()
        .find_map(|key| video.get(key));
    let duration = video
        .get("lengthSeconds")
        .and_then(|seconds| seconds.as_u64().or_else(|| seconds.as_str()?.parse().ok()))
        .map(Duration::from_secs)
        .or_else(|| {
            video
                .get("lengthText")
                .and_then(text)
                .and_then(|value| duration(&value))
        });
    let thumbnail = video
        .pointer("/thumbnail/thumbnails")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let url = clean_thumbnail(Url::parse(entry.get("url")?.as_str()?).ok()?)?;
            let width = entry
                .get("width")
                .and_then(Value::as_u64)
                .unwrap_or_default();
            Some((width, url))
        })
        .max_by_key(|(width, _)| *width)
        .map(|(_, url)| url);
    Some(Track {
        title,
        channel: owner.and_then(text),
        channel_id: owner
            .and_then(|owner| owner.pointer("/runs/0/navigationEndpoint/browseEndpoint/browseId"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        duration,
        thumbnail,
        ..Track::new(id)
    })
}

pub(crate) fn text(value: &Value) -> Option<String> {
    if let Some(text) = value
        .as_str()
        .or_else(|| value.get("simpleText").and_then(Value::as_str))
    {
        return Some(text.to_owned());
    }
    Some(
        value
            .get("runs")?
            .as_array()?
            .iter()
            .filter_map(|run| run.get("text")?.as_str())
            .collect(),
    )
}

fn duration(text: &str) -> Option<Duration> {
    let mut parts = text.trim().split(':');
    let leading: u64 = parts.next()?.parse().ok()?;
    let mut total = leading;
    let mut count = 1;
    for part in parts {
        let value = part.parse::<u64>().ok()?;
        if part.len() != 2 || value >= 60 || count == 3 {
            return None;
        }
        total = total.checked_mul(60)?.checked_add(value)?;
        count += 1;
    }
    (count > 1).then(|| Duration::from_secs(total))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn returns_ordered_unique_video_tracks_with_display_metadata() {
        let response = json!({"contents":{"twoColumnSearchResultsRenderer":{"primaryContents":{
            "sectionListRenderer":{"contents":[{"itemSectionRenderer":{"contents":[
                {"channelRenderer":{"channelId":"ignored"}},
                {"videoRenderer":{"videoId":"invalid"}},
                {"videoRenderer":{"videoId":"abcdefghijk","upcomingEventData":{}}},
                {"videoRenderer":{"videoId":"abcdefghij1","thumbnailOverlays":[
                    {"thumbnailOverlayTimeStatusRenderer":{"style":"LIVE"}}
                ]}},
                {"videoRenderer":{
                    "videoId":"abcDEF01_-z",
                    "title":{"runs":[{"text":"Test "},{"text":"tone"}]},
                    "ownerText":{"runs":[{"text":"Ferrite","navigationEndpoint":{"browseEndpoint":{"browseId":"UCfixture"}}}]},
                    "lengthText":{"simpleText":"1:02:03"},
                    "thumbnail":{"thumbnails":[
                        {"url":"https://example.org/tracker","width":999},
                        {"url":"https://i.ytimg.com/fixture?key=do-not-keep","width":99}
                    ]}
                }},
                {"compactVideoRenderer":{"videoId":"abcDEF01_-z","title":{"simpleText":"Duplicate"}}},
                {"compactVideoRenderer":{"videoId":"abcDEF01_-x","title":{"simpleText":"Second"}}}
            ]}}]}
        }}}});
        let tracks = video_results(&response, 2).unwrap();
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].title.as_deref(), Some("Test tone"));
        assert_eq!(tracks[0].channel.as_deref(), Some("Ferrite"));
        assert_eq!(tracks[0].channel_id.as_deref(), Some("UCfixture"));
        assert_eq!(tracks[0].duration, Some(Duration::from_secs(3723)));
        assert_eq!(
            tracks[0].thumbnail.as_ref().unwrap().as_str(),
            "https://i.ytimg.com/fixture"
        );
        assert_eq!(tracks[1].title.as_deref(), Some("Second"));
        assert_eq!(video_results(&response, 1).unwrap(), tracks[..1]);
    }

    #[test]
    fn distinguishes_a_recognized_empty_page_from_an_unexpected_response() {
        let empty = json!({"contents":{"sectionListRenderer":{"contents":[]}}});
        assert!(video_results(&empty, 3).unwrap().is_empty());
        assert_eq!(video_results(&json!({}), 3), Err(Error::InvalidResponse));
    }
}
