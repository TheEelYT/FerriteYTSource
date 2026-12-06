use std::{fmt, str::FromStr, time::Duration};

use url::Url;

use crate::{Error, Result};

const MAX_INPUT_BYTES: usize = 4096;

/// Validated, stable YouTube video identifier.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct VideoId([u8; 11]);

impl VideoId {
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.0).expect("validated ASCII video identifier")
    }

    pub fn canonical_url(&self) -> String {
        format!("https://www.youtube.com/watch?v={self}")
    }
}

impl fmt::Display for VideoId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for VideoId {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self> {
        if !value.bytes().all(id_byte) {
            return Err(Error::InvalidInput("invalid video identifier"));
        }
        value
            .as_bytes()
            .try_into()
            .map(Self)
            .map_err(|_| Error::InvalidInput("invalid video identifier"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaylistId(String);

impl PlaylistId {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn canonical_url(&self) -> String {
        format!("https://www.youtube.com/playlist?list={}", self.as_str())
    }
}

impl FromStr for PlaylistId {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self> {
        if (2..=128).contains(&value.len()) && value.bytes().all(id_byte) {
            Ok(Self(value.to_owned()))
        } else {
            Err(Error::InvalidInput("invalid playlist identifier"))
        }
    }
}

fn id_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchKind {
    Youtube,
    Music,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum YoutubeInput {
    Video {
        id: VideoId,
        playlist: Option<PlaylistId>,
        start: Option<Duration>,
    },
    Playlist(PlaylistId),
    Search {
        kind: SearchKind,
        query: String,
    },
}

#[derive(Clone, Debug)]
pub struct InputOptions {
    pub direct_video_ids: bool,
    pub direct_playlist_ids: bool,
    pub search_prefixes: bool,
}

impl Default for InputOptions {
    fn default() -> Self {
        Self {
            direct_video_ids: false,
            direct_playlist_ids: false,
            search_prefixes: true,
        }
    }
}

impl InputOptions {
    /// Returns `None` for inputs outside the source's URL and identifier space.
    /// A watch URL with a playlist still selects the video and retains the playlist context.
    pub fn parse(&self, input: &str) -> Result<Option<YoutubeInput>> {
        let input = checked_input(input)?;
        for (prefix, kind) in [
            ("ytsearch:", SearchKind::Youtube),
            ("ytmsearch:", SearchKind::Music),
        ] {
            if let Some(query) = input.strip_prefix(prefix) {
                if !self.search_prefixes {
                    return Err(Error::UnsupportedOperation);
                }
                return Ok(Some(YoutubeInput::Search {
                    kind,
                    query: checked_query(query)?.to_owned(),
                }));
            }
        }

        if self.direct_playlist_ids
            && input.len() > 11
            && ["PL", "UU", "OLAK5uy_", "RD"]
                .iter()
                .any(|prefix| input.starts_with(prefix))
        {
            return input.parse().map(YoutubeInput::Playlist).map(Some);
        }
        if self.direct_video_ids && input.len() == 11 && input.bytes().all(id_byte) {
            return Ok(Some(YoutubeInput::Video {
                id: input.parse()?,
                playlist: None,
                start: None,
            }));
        }

        let Ok(url) = Url::parse(input) else {
            return if input.contains("://") {
                Err(Error::InvalidInput("malformed URL"))
            } else {
                Ok(None)
            };
        };
        let short = matches!(url.host_str(), Some("youtu.be" | "www.youtu.be"));
        if !short
            && !matches!(
                url.host_str(),
                Some("youtube.com" | "www.youtube.com" | "m.youtube.com" | "music.youtube.com")
            )
        {
            return Ok(None);
        }
        if !matches!(url.scheme(), "https" | "http")
            || url.port().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
            || input.contains('\\')
            || !input.split_once("://").is_some_and(|(_, authority)| {
                !authority
                    .split(['/', '?', '#'])
                    .next()
                    .unwrap_or("")
                    .contains('@')
            })
        {
            return Err(Error::InvalidInput(
                "unexpected YouTube URL authority or scheme",
            ));
        }

        let mut video = None;
        let mut playlist = None;
        let mut start = None;
        for (name, value) in url.query_pairs() {
            match name.as_ref() {
                "v" if !short && url.path() == "/watch" => set(&mut video, value.parse()?)?,
                "list" => set(&mut playlist, value.parse()?)?,
                "t" | "start" => set(&mut start, parse_start(&value)?)?,
                _ => {}
            }
        }
        if start.is_none()
            && let Some(time) = url
                .fragment()
                .and_then(|fragment| fragment.strip_prefix("t="))
        {
            start = Some(parse_start(time)?);
        }

        let id = match (short, url.path()) {
            (true, path) => path[1..].trim_end_matches('/').parse()?,
            (false, "/watch") => video.ok_or(Error::InvalidInput("missing video identifier"))?,
            (false, "/playlist") => {
                return playlist
                    .map(YoutubeInput::Playlist)
                    .map(Some)
                    .ok_or(Error::InvalidInput("missing playlist identifier"));
            }
            (false, path) => match path
                .split_once('/')
                .and_then(|(_, rest)| rest.split_once('/'))
            {
                Some(("shorts" | "live" | "embed", id)) => id.trim_end_matches('/').parse()?,
                _ => return Err(Error::InvalidInput("unsupported YouTube URL path")),
            },
        };
        Ok(Some(YoutubeInput::Video {
            id,
            playlist,
            start,
        }))
    }

    pub(crate) fn youtube_query<'a>(&self, input: &'a str) -> Result<&'a str> {
        let input = checked_input(input)?;
        if input.starts_with("ytmsearch:") {
            return Err(Error::UnsupportedOperation);
        }
        let query = match input.strip_prefix("ytsearch:") {
            Some(query) if self.search_prefixes => query,
            Some(_) => return Err(Error::UnsupportedOperation),
            None => input,
        };
        checked_query(query)
    }

    pub(crate) fn playlist_selection(&self, input: &str) -> Result<(PlaylistId, Option<VideoId>)> {
        let input = checked_input(input)?;
        if let Ok(id) = input.parse::<PlaylistId>() {
            return Ok((id, None));
        }
        match self.parse(input)? {
            Some(YoutubeInput::Playlist(id)) => Ok((id, None)),
            Some(YoutubeInput::Video {
                id,
                playlist: Some(playlist),
                ..
            }) => Ok((playlist, Some(id))),
            _ => Err(Error::InvalidInput(
                "expected a YouTube playlist ID or link",
            )),
        }
    }
}

fn checked_input(input: &str) -> Result<&str> {
    if input.len() > MAX_INPUT_BYTES {
        return Err(Error::InvalidInput("input is too long"));
    }
    if input.chars().any(char::is_control) {
        return Err(Error::InvalidInput("control character in input"));
    }
    Ok(input.trim())
}

fn checked_query(query: &str) -> Result<&str> {
    let query = query.trim();
    if query.is_empty() || query.chars().count() > 256 {
        return Err(Error::InvalidInput("empty or oversized search query"));
    }
    Ok(query)
}

fn set<T>(slot: &mut Option<T>, value: T) -> Result<()> {
    if slot.replace(value).is_some() {
        return Err(Error::InvalidInput("duplicate YouTube URL parameter"));
    }
    Ok(())
}

fn parse_start(input: &str) -> Result<Duration> {
    let invalid = Error::InvalidInput("invalid start time");
    if !input.is_empty() && input.bytes().all(|byte| byte.is_ascii_digit()) {
        return input.parse().map(Duration::from_secs).map_err(|_| invalid);
    }
    let mut total = 0u64;
    let mut digits = 0;
    let mut previous = u64::MAX;
    for (i, byte) in input.bytes().enumerate() {
        if byte.is_ascii_digit() {
            continue;
        }
        let unit = match byte {
            b'h' => 3600,
            b'm' => 60,
            b's' => 1,
            _ => return Err(invalid),
        };
        if previous <= unit {
            return Err(invalid);
        }
        let number: u64 = input[digits..i]
            .parse()
            .map_err(|_| Error::InvalidInput("invalid start time"))?;
        total = number
            .checked_mul(unit)
            .and_then(|seconds| total.checked_add(seconds))
            .ok_or(Error::InvalidInput("invalid start time"))?;
        previous = unit;
        digits = i + 1;
    }
    if digits == 0 || digits != input.len() {
        return Err(invalid);
    }
    Ok(Duration::from_secs(total))
}
