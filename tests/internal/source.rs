use std::{sync::Arc, time::Duration};

use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    task::JoinHandle,
    time::timeout,
};
use url::Url;

use crate::{
    AudioCodec, AudioContainer, AudioFormat, AuthorizedMedia, CancellationToken, Capabilities,
    ClientFuture, ClientRequest, Error, InnerTube, InputOptions, MediaCandidate, Proxy, Track,
    VideoId, YoutubeClient, YoutubeInput, YoutubeSource, YoutubeSourceConfig, data_api,
};

const WATCH: &str = "https://www.youtube.com/watch?v=abcDEF01_-z";
const ID: &str = "abcDEF01_-z";
const ORIGIN: &str = "https://1.1.1.1";
const META: &[u8] = br#"{"items":[{"id":"abcDEF01_-z","snippet":{"title":"\u97f3\u697d\u202e","channelTitle":"Example","thumbnails":{"high":{"url":"https://i.ytimg.com/vi/abcDEF01_-z/hqdefault.jpg?discard=secret"}}},"contentDetails":{"duration":"PT1M3S"}}]}"#;

#[test]
fn recognizes_domains_context_and_identifier_limits() {
    let options = InputOptions::default();
    for url in [
        WATCH.to_owned(),
        format!("https://youtu.be/{ID}?si=ignored"),
        format!("https://music.youtube.com/watch?v={ID}"),
        format!("https://m.youtube.com/shorts/{ID}"),
        format!("https://www.youtube.com/live/{ID}"),
    ] {
        let Some(YoutubeInput::Video { id, .. }) = options.parse(&url).unwrap() else {
            panic!("valid video was not recognized");
        };
        assert_eq!(id.as_str(), ID);
        assert_eq!(id.canonical_url(), WATCH);
    }
    let Some(YoutubeInput::Video {
        playlist, start, ..
    }) = options
        .parse(&format!("{WATCH}&list=PL_example&t=2m30s#tracking"))
        .unwrap()
    else {
        panic!("watch URL lost its video");
    };
    assert_eq!(playlist.unwrap().as_str(), "PL_example");
    assert_eq!(start, Some(Duration::from_secs(150)));
    assert!(matches!(
        options.parse("https://youtube.com/playlist?list=PL_example"),
        Ok(Some(YoutubeInput::Playlist(_)))
    ));
    assert!(matches!(
        options.parse("ytmsearch:東京"),
        Ok(Some(YoutubeInput::Search {
            kind: crate::SearchKind::Music,
            ..
        }))
    ));
    assert!(matches!(
        options.parse("ytsearch:   "),
        Err(Error::InvalidInput(_))
    ));
    assert_eq!(
        options.parse("https://youtube.com.example/watch?v=abcDEF01_-z"),
        Ok(None)
    );
    assert_eq!(options.parse(ID), Ok(None));
    let enabled = InputOptions {
        direct_video_ids: true,
        direct_playlist_ids: true,
        ..options.clone()
    };
    assert!(matches!(
        enabled.parse(ID),
        Ok(Some(YoutubeInput::Video { .. }))
    ));
    assert!(matches!(
        enabled.parse("PL_0123456789"),
        Ok(Some(YoutubeInput::Playlist(_)))
    ));
    for bad in [
        "https://user@youtube.com/watch?v=abcDEF01_-z",
        "https://@youtube.com/watch?v=abcDEF01_-z",
        "ftp://www.youtube.com/watch?v=abcDEF01_-z",
        "https://youtube.com:444/watch?v=abcDEF01_-z",
        "https://youtu.be/../",
        "https://youtu.be/invalid",
        "https://youtube.com/watch?v=abcDEF01_-z&v=abcDEF01_-z",
        "https://youtube.com/watch?v=abcDEF01_-z&t=1h2m3é",
        "https://youtube.com/watch?v=abcDEF01_-z&list=bad%2Fid",
    ] {
        assert!(
            matches!(options.parse(bad), Err(Error::InvalidInput(_))),
            "{bad}"
        );
    }
    assert!(options.parse(&"x".repeat(4097)).is_err());
}

#[test]
fn validates_destinations_and_hides_media_locators() {
    let format = AudioFormat::new(AudioContainer::Wav, AudioCodec::Pcm);
    for blocked in [
        "https://127.0.0.1/f",
        "https://192.168.0.1/f",
        "https://100.64.1.1/f",
        "https://[::ffff:169.254.169.254]/f",
        "https://[2001:db8::1]/f",
        "https://sub.localhost/f",
        "http://example.org/f",
        "https://@example.org/f",
        "https://example.org:444/f",
    ] {
        assert!(
            matches!(
                MediaCandidate::new(blocked, format),
                Err(Error::DestinationDenied)
            ),
            "{blocked}"
        );
    }
    let entry = MediaCandidate::new("https://example.org/f?token=do-not-log", format).unwrap();
    assert!(!format!("{entry:?}").contains("do-not-log"));
    assert!(data_api::metadata(ID.parse().unwrap(), serde_json::json!({"items": []})).is_err());
    let track = data_api::metadata(
        ID.parse().unwrap(),
        serde_json::json!({"items": [{"id": ID}]}),
    )
    .unwrap();
    assert_eq!(track, Track::new(ID.parse().unwrap()));
}

struct MetadataClient;

impl YoutubeClient for MetadataClient {
    fn name(&self) -> &'static str {
        "test-metadata"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            metadata: true,
            media_formats: false,
        }
    }

    fn metadata<'a>(&'a self, id: VideoId, request: ClientRequest<'a>) -> ClientFuture<'a, Track> {
        Box::pin(async move {
            let url = Url::parse(&format!("{ORIGIN}/metadata")).unwrap();
            data_api::metadata(id, request.get_json(&url).await?)
        })
    }
}

fn config(proxy: Proxy) -> YoutubeSourceConfig {
    let mut config = YoutubeSourceConfig::default();
    config.network.proxy = proxy;
    config.network.connect_timeout = Duration::from_secs(3);
    config.network.operation_timeout = Duration::from_secs(5);
    config.network.read_timeout = Duration::from_secs(2);
    config
}

fn source(config: YoutubeSourceConfig) -> YoutubeSource {
    source_with_formats(
        config,
        &[(
            "/wav",
            AudioFormat::new(AudioContainer::Wav, AudioCodec::Pcm),
        )],
    )
}

fn source_with_formats(
    config: YoutubeSourceConfig,
    formats: &[(&str, AudioFormat)],
) -> YoutubeSource {
    let mut catalog = AuthorizedMedia::default();
    catalog
        .insert(
            ID.parse().unwrap(),
            formats
                .iter()
                .map(|(path, format)| {
                    MediaCandidate::new(&format!("{ORIGIN}{path}"), *format).unwrap()
                })
                .collect(),
        )
        .unwrap();
    let mut source =
        YoutubeSource::new(config, vec![Arc::new(catalog), Arc::new(MetadataClient)]).unwrap();
    source.trust_test_root(include_bytes!("../fixtures/test-root.der"));
    source
}

fn response(content_type: &str, payload: &[u8]) -> Vec<u8> {
    let mut response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        payload.len()
    ).into_bytes();
    response.extend_from_slice(payload);
    response
}

async fn request_head(socket: &mut (impl AsyncRead + Unpin)) -> String {
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        request.push(socket.read_u8().await.unwrap());
        assert!(request.len() < 8192);
    }
    String::from_utf8(request).unwrap()
}

fn mock_tls() -> tokio_native_tls::TlsAcceptor {
    let identity = native_tls::Identity::from_pkcs12(
        include_bytes!("../fixtures/test-origin.p12"),
        "test-only",
    )
    .unwrap();
    native_tls::TlsAcceptor::new(identity).unwrap().into()
}

/// Local proxy terminates the test tunnel and never opens an upstream connection.
async fn mock_proxy(replies: Vec<(&'static str, Vec<u8>)>) -> (Proxy, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let route = Proxy::Explicit(format!(
        "http://demo:pass@{}",
        listener.local_addr().unwrap()
    ));
    let acceptor = mock_tls();
    let task = tokio::spawn(async move {
        for (path, reply) in replies {
            let (mut tcp, _) = listener.accept().await.unwrap();
            let connect = request_head(&mut tcp).await.to_ascii_lowercase();
            assert!(
                connect.starts_with("connect 1.1.1.1:443 http/1.1\r\n"),
                "{connect:?}"
            );
            assert!(connect.contains("proxy-authorization: basic zgvtbzpwyxnz\r\n"));
            tcp.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await
                .unwrap();
            let mut stream = acceptor.accept(tcp).await.unwrap();
            let head = request_head(&mut stream).await;
            assert!(
                head.starts_with(&format!("GET {path} HTTP/1.1\r\n")),
                "{head:?}"
            );
            assert!(!head.to_ascii_lowercase().contains("proxy-authorization"));
            stream.write_all(&reply).await.unwrap();
            stream.shutdown().await.unwrap();
        }
    });
    (route, task)
}

async fn joined(task: JoinHandle<()>) {
    timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn innertube_searches_resolves_and_opens_direct_audio_via_proxy() {
    const API: &str = "youtubei.googleapis.com";
    const CDN_1: &str = "r1.fixture.googlevideo.com";
    const CDN_2: &str = "r2.fixture.googlevideo.com";
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = Proxy::Explicit(format!("http://{}", listener.local_addr().unwrap()));
    let acceptor = mock_tls();
    let task = tokio::spawn(async move {
        let tone = include_bytes!("../fixtures/tone.webm");
        let last = tone.len() - 1;
        let player = serde_json::json!({
            "playabilityStatus": {"status": "OK"},
            "videoDetails": {"videoId": ID, "title": "Fixture tone", "author": "Ferrite",
                             "lengthSeconds": "1", "isLive": false},
            "streamingData": {"expiresInSeconds": "3600", "adaptiveFormats": [{
                "mimeType": "audio/webm; codecs=\"opus\"", "audioChannels": 1,
                "contentLength": tone.len().to_string(),
                "url": format!("https://{CDN_1}/videoplayback?opaque=fixture"),
            }]},
        });
        let visitor = response(
            "application/json",
            br#"{"responseContext":{"visitorData":"fixture-session"}}"#,
        );
        let search = serde_json::json!({"contents":{"sectionListRenderer":{"contents":[
            {"itemSectionRenderer":{"contents":[
                {"compactVideoRenderer":{"videoId":ID,"title":{"simpleText":"Fixture Search Result"}}}
            ]}}
        ]}}});
        let search = response("application/json", &serde_json::to_vec(&search).unwrap());
        let player = response("application/json", &serde_json::to_vec(&player).unwrap());
        let redirect = format!(
            "HTTP/1.1 302 Found\r\nLocation: https://{CDN_2}/videoplayback?range=0-{last}\r\nContent-Length: 0\r\n\r\n"
        );
        let length = tone.len();
        let mut media = format!("HTTP/1.1 206 Partial Content\r\nContent-Type: audio/webm\r\nContent-Range: bytes 0-{last}/{length}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n").into_bytes();
        media.extend_from_slice(tone);
        let first_get = format!("GET /videoplayback?opaque=fixture&range=0-{last} ");
        let second_get = format!("GET /videoplayback?range=0-{last} ");
        let mut calls = vec![
            (API, "POST /youtubei/v1/visitor_id ", visitor.as_slice()),
            (
                API,
                "POST /youtubei/v1/search?prettyPrint=false ",
                search.as_slice(),
            ),
        ];
        for _ in 0..3 {
            calls.extend([
                (API, "POST /youtubei/v1/visitor_id ", visitor.as_slice()),
                (
                    API,
                    "POST /youtubei/v1/player?prettyPrint=false ",
                    player.as_slice(),
                ),
            ]);
        }
        calls.extend([
            (CDN_1, first_get.as_str(), redirect.as_bytes()),
            (CDN_2, second_get.as_str(), media.as_slice()),
        ]);
        for (host, path, reply) in calls {
            let (mut socket, _) = listener.accept().await.unwrap();
            assert!(
                request_head(&mut socket)
                    .await
                    .starts_with("CONNECT 1.1.1.1:443 ")
            );
            socket
                .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await
                .unwrap();
            let mut socket = acceptor.accept(socket).await.unwrap();
            let head = request_head(&mut socket).await;
            assert!(head.starts_with(path), "{head:?}");
            assert!(head.contains(&format!("host: {host}\r\n")));
            if path.starts_with("POST") {
                let length = head
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length: "))
                    .unwrap()
                    .parse()
                    .unwrap();
                let mut body = vec![0; length];
                socket.read_exact(&mut body).await.unwrap();
                let payload: serde_json::Value = serde_json::from_slice(&body).unwrap();
                assert!(head.contains("content-type: application/json\r\n"));
                if path.contains("/player?") {
                    assert!(head.contains("x-goog-visitor-id: fixture-session\r\n"));
                    assert_eq!(payload["videoId"], ID);
                    assert_eq!(payload["context"]["client"]["clientName"], "VISIONOS");
                } else if path.contains("/search?") {
                    assert!(head.contains("x-goog-visitor-id: fixture-session\r\n"));
                    assert_eq!(payload["query"], "東京");
                    assert_eq!(payload["context"]["client"]["clientName"], "VISIONOS");
                    assert!(payload.get("videoId").is_none());
                } else {
                    assert_eq!(payload["context"]["client"]["clientName"], "ANDROID");
                }
            } else {
                assert!(!head.contains("x-goog-visitor-id"));
            }
            socket.write_all(reply).await.unwrap();
            socket.shutdown().await.unwrap();
        }
    });
    let mut source =
        YoutubeSource::new(config(proxy), vec![Arc::new(InnerTube::default())]).unwrap();
    source.pin_test_origins(vec![API, CDN_1, CDN_2]);
    source.trust_test_root(include_bytes!("../fixtures/test-root.der"));
    let token = CancellationToken::new();
    assert!(matches!(
        source.search("", 1, &token).await,
        Err(Error::InvalidInput(_))
    ));
    assert!(matches!(
        source.search("東京", 51, &token).await,
        Err(Error::InvalidInput(_))
    ));
    assert_eq!(
        source.search("ytmsearch:東京", 1, &token).await,
        Err(Error::UnsupportedOperation)
    );
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    assert_eq!(
        source.search("東京", 1, &cancelled).await,
        Err(Error::Cancelled)
    );
    let results = source.search("ytsearch: 東京", 1, &token).await.unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].title.as_deref(), Some("Fixture Search Result"));
    let track = source.resolve(WATCH, &token).await.unwrap();
    assert_eq!(results[0].id, track.id);
    assert_eq!(track.title.as_deref(), Some("Fixture tone"));
    assert_eq!(track.channel.as_deref(), Some("Ferrite"));
    let formats = source.formats(track.id, &token).await.unwrap();
    assert_eq!(formats[0].codec, AudioCodec::Opus);
    assert_eq!(formats[0].channels, Some(1));

    #[cfg(feature = "webm")]
    assert_eq!(
        decoded_samples(source, ferrite_player::Container::WebmOpus).await,
        24_000
    );
    #[cfg(not(feature = "webm"))]
    {
        let mut stream = source.open_media(track.id, &token).await.unwrap();
        let mut body = Vec::new();
        while let Some(bytes) = stream.next_chunk().await.unwrap() {
            body.extend_from_slice(&bytes);
        }
        assert_eq!(body.as_slice(), include_bytes!("../fixtures/tone.webm"));
    }
    joined(task).await;
}

#[tokio::test]
async fn innertube_loads_playlist_pages_with_one_visitor_context() {
    const API: &str = "youtubei.googleapis.com";
    const PLAYLIST: &str = "PL_fixture";
    const FIRST: &str = "abcDEF01_-x";
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = Proxy::Explicit(format!("http://{}", listener.local_addr().unwrap()));
    let acceptor = mock_tls();
    let task = tokio::spawn(async move {
        let initial = serde_json::json!({
            "header":{"playlistHeaderRenderer":{"playlistId":PLAYLIST,"title":{"simpleText":"Fixture playlist"}}},
            "contents":{"singleColumnBrowseResultsRenderer":{"tabs":[{"tabRenderer":{
                "content":{"sectionListRenderer":{"contents":[{"playlistVideoListRenderer":{"contents":[
                    {"playlistVideoRenderer":{"videoId":FIRST,"title":{"simpleText":"First"}}},
                    {"playlistVideoRenderer":{"videoId":"abcdefghijk","isPlayable":false}},
                    {"continuationItemRenderer":{"continuationEndpoint":{"continuationCommand":{"token":"second-page"}}}}
                ]}}]}}
            }}]}}
        });
        let next = serde_json::json!({"onResponseReceivedActions":[{"appendContinuationItemsAction":{
            "continuationItems":[
                {"playlistVideoRenderer":{"videoId":FIRST,"title":{"simpleText":"Repeated first"}}},
                {"playlistVideoRenderer":{"videoId":ID,"title":{"simpleText":"Selected third"}}}
            ]
        }}]});
        let visitor = br#"{"responseContext":{"visitorData":"fixture-session"}}"#.to_vec();
        for (index, payload) in [
            visitor,
            serde_json::to_vec(&initial).unwrap(),
            serde_json::to_vec(&next).unwrap(),
        ]
        .into_iter()
        .enumerate()
        {
            let (mut tcp, _) = listener.accept().await.unwrap();
            assert!(
                request_head(&mut tcp)
                    .await
                    .starts_with("CONNECT 1.1.1.1:443 ")
            );
            tcp.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await
                .unwrap();
            let mut tls = acceptor.accept(tcp).await.unwrap();
            let head = request_head(&mut tls).await;
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length: "))
                .unwrap()
                .parse()
                .unwrap();
            let mut body = vec![0; length];
            tls.read_exact(&mut body).await.unwrap();
            let request: serde_json::Value = serde_json::from_slice(&body).unwrap();
            if index == 0 {
                assert!(head.starts_with("POST /youtubei/v1/visitor_id "));
            } else {
                assert!(head.starts_with("POST /youtubei/v1/browse?prettyPrint=false "));
                assert!(head.contains("x-goog-visitor-id: fixture-session\r\n"));
                assert_eq!(request["context"]["client"]["clientName"], "VISIONOS");
                if index == 1 {
                    assert_eq!(request["browseId"], format!("VL{PLAYLIST}"));
                    assert!(request.get("continuation").is_none());
                } else {
                    assert_eq!(request["continuation"], "second-page");
                    assert!(request.get("browseId").is_none());
                }
            }
            tls.write_all(&response("application/json", &payload))
                .await
                .unwrap();
            tls.shutdown().await.unwrap();
        }
    });
    let mut source =
        YoutubeSource::new(config(proxy), vec![Arc::new(InnerTube::default())]).unwrap();
    source.pin_test_origins(vec![API]);
    source.trust_test_root(include_bytes!("../fixtures/test-root.der"));
    let cancel = CancellationToken::new();
    assert!(matches!(
        source.load_playlist(PLAYLIST, 501, &cancel).await,
        Err(Error::InvalidInput(_))
    ));
    assert_eq!(
        source.load_playlist("RD_fixture", 1, &cancel).await,
        Err(Error::UnsupportedOperation)
    );
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    assert_eq!(
        source.load_playlist(PLAYLIST, 1, &cancelled).await,
        Err(Error::Cancelled)
    );
    let playlist = source
        .load_playlist(&format!("{WATCH}&list={PLAYLIST}&t=5"), 2, &cancel)
        .await
        .unwrap();
    assert_eq!(playlist.id.as_str(), PLAYLIST);
    assert_eq!(playlist.title.as_deref(), Some("Fixture playlist"));
    assert_eq!(playlist.selected.unwrap().as_str(), ID);
    assert_eq!(playlist.skipped_unavailable, 1);
    assert!(playlist.has_more);
    assert_eq!(playlist.tracks.len(), 2);
    assert_eq!(playlist.tracks[0].title.as_deref(), Some("First"));
    assert_eq!(playlist.tracks[1].title.as_deref(), Some("Repeated first"));
    for track in &playlist.tracks {
        assert_eq!(track.id.as_str(), FIRST);
        assert_eq!(track.playlist.as_ref(), Some(&playlist.id));
        assert!(track.start.is_none());
    }
    joined(task).await;
}

#[tokio::test]
async fn media_ranges_stitch_consecutive_windows_without_rewriting_the_locator() {
    use crate::net::{Redirects, Transport};

    const CDN: &str = "r1.fixture.googlevideo.com";
    const WINDOW: usize = 11_862_014;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = Proxy::Explicit(format!("http://{}", listener.local_addr().unwrap()));
    let acceptor = mock_tls();
    let task = tokio::spawn(async move {
        for (start, len, value) in [(0, WINDOW, 1u8), (WINDOW, 3, 2)] {
            let (mut tcp, _) = listener.accept().await.unwrap();
            assert!(request_head(&mut tcp).await.starts_with("CONNECT "));
            tcp.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await
                .unwrap();
            let mut tls = acceptor.accept(tcp).await.unwrap();
            let head = request_head(&mut tls).await;
            let end = start + len - 1;
            assert!(head.starts_with(&format!(
                "GET /videoplayback?opaque=a%2Fb%2B%3D&range={start}-{end} "
            )));
            tls.write_all(
                format!("HTTP/1.1 200 OK\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n")
                    .as_bytes(),
            )
            .await
            .unwrap();
            let chunk = [value; 16 * 1024];
            let mut remaining = len;
            while remaining > 0 {
                let count = remaining.min(chunk.len());
                tls.write_all(&chunk[..count]).await.unwrap();
                remaining -= count;
            }
            tls.shutdown().await.unwrap();
        }
    });
    let mut net = Transport::new(config(proxy).network).unwrap();
    net.pin_test_origins(vec![CDN]);
    net.trust_test_root(include_bytes!("../fixtures/test-root.der"));
    let mut candidate = MediaCandidate::new(
        &format!("https://{CDN}/videoplayback?opaque=a%2Fb%2B%3D"),
        AudioFormat::new(AudioContainer::WebM, AudioCodec::Opus),
    )
    .unwrap();
    candidate.redirects = Redirects::YoutubeCdn;
    candidate.content_length = Some((WINDOW + 3) as u64);
    let cancel = CancellationToken::new();
    let mut media = net.open_media(&candidate, &cancel).await.unwrap();
    let mut received = 0;
    while let Some(chunk) = media.next(&net, &cancel).await.unwrap() {
        let value = if received < WINDOW { 1 } else { 2 };
        assert!(chunk.iter().all(|byte| *byte == value));
        received += chunk.len();
    }
    assert_eq!(received, WINDOW + 3);
    joined(task).await;
}

#[tokio::test]
async fn metadata_and_media_share_validated_connect_with_redirects() {
    let (proxy, task) = mock_proxy(vec![
        (
            "/metadata",
            response("application/json; charset=utf-8", META),
        ),
        (
            "/wav",
            b"HTTP/1.1 302 Found\r\nLocation: /asset\r\nContent-Length: 0\r\n\r\n".to_vec(),
        ),
        ("/asset", response("audio/wav", b"fixture bytes")),
    ])
    .await;
    let source = source(config(proxy));
    let cancel = CancellationToken::new();
    let track = source.resolve(WATCH, &cancel).await.unwrap();
    assert_eq!(track.title.as_deref(), Some("音楽"));
    assert_eq!(track.duration, Some(Duration::from_secs(63)));
    assert!(track.thumbnail.unwrap().query().is_none());
    assert_eq!(source.formats(track.id, &cancel).await.unwrap().len(), 1);
    let mut stream = source.open_media(track.id, &cancel).await.unwrap();
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.next_chunk().await.unwrap() {
        bytes.extend_from_slice(&chunk);
    }
    assert_eq!(bytes, b"fixture bytes");
    joined(task).await;
}

#[tokio::test]
async fn proxy_refusal_never_retries_direct() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = Proxy::Explicit(format!("http://{}", listener.local_addr().unwrap()));
    let seen = tokio::spawn(async move {
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().await.unwrap();
            assert!(
                request_head(&mut stream)
                    .await
                    .starts_with("CONNECT 1.1.1.1:443 ")
            );
            stream
                .write_all(
                    b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n",
                )
                .await
                .unwrap();
        }
    });
    let source = source(config(proxy));
    let token = CancellationToken::new();
    assert_eq!(
        source.resolve(WATCH, &token).await.unwrap_err(),
        Error::ProxyFailure
    );
    assert!(matches!(
        source.open_media(ID.parse().unwrap(), &token).await,
        Err(Error::ProxyFailure)
    ));
    joined(seen).await;
}

#[tokio::test]
async fn rejects_cross_origin_redirects_oversized_responses_and_truncated_media() {
    let (proxy, task) = mock_proxy(vec![
        (
            "/metadata",
            b"HTTP/1.1 302 Found\r\nLocation: https://127.0.0.1/leak\r\nContent-Length: 0\r\n\r\n"
                .to_vec(),
        ),
        ("/metadata", response("application/json", &[b'x'; 2048])),
        (
            "/wav",
            b"HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: 32\r\n\r\nshort"
                .to_vec(),
        ),
    ])
    .await;
    let mut config = config(proxy);
    config.network.max_json_bytes = 1024;
    let source = source(config);
    let token = CancellationToken::new();
    assert_eq!(
        source.resolve(WATCH, &token).await.unwrap_err(),
        Error::DestinationDenied
    );
    assert_eq!(
        source.resolve(WATCH, &token).await.unwrap_err(),
        Error::LimitExceeded
    );
    let mut stream = source
        .open_media(ID.parse().unwrap(), &token)
        .await
        .unwrap();
    loop {
        match stream.next_chunk().await {
            Ok(Some(_)) => continue,
            Err(Error::Truncated) => break,
            _ => panic!("truncated body did not return its own error"),
        }
    }
    joined(task).await;
}

#[tokio::test]
async fn cancellation_while_waiting_for_proxy_releases_the_socket() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = Proxy::Explicit(format!("http://{}", listener.local_addr().unwrap()));
    let cancel = CancellationToken::new();
    let task_cancel = cancel.clone();
    let seen = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        assert!(request_head(&mut stream).await.starts_with("CONNECT "));
        task_cancel.cancel();
        assert_eq!(stream.read(&mut [0]).await.unwrap(), 0);
    });
    let source = source(config(proxy));
    assert_eq!(
        source.resolve(WATCH, &cancel).await.unwrap_err(),
        Error::Cancelled
    );
    joined(seen).await;
}

#[tokio::test]
async fn cancellation_closes_a_stalled_media_connection_while_consumer_is_idle() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = Proxy::Explicit(format!("http://{}", listener.local_addr().unwrap()));
    let acceptor = mock_tls();
    let seen = tokio::spawn(async move {
        let (mut tcp, _) = listener.accept().await.unwrap();
        assert!(request_head(&mut tcp).await.starts_with("CONNECT "));
        tcp.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .await
            .unwrap();
        let mut stream = acceptor.accept(tcp).await.unwrap();
        assert!(request_head(&mut stream).await.starts_with("GET /wav "));
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\n\r\n")
            .await
            .unwrap();
        assert!(!matches!(stream.read(&mut [0]).await, Ok(received) if received != 0));
    });
    let source = source(config(proxy));
    let cancel = CancellationToken::new();
    let mut stream = source
        .open_media(ID.parse().unwrap(), &cancel)
        .await
        .unwrap();
    cancel.cancel();
    joined(seen).await;
    assert_eq!(stream.next_chunk().await.unwrap_err(), Error::Cancelled);
}

#[cfg(feature = "player")]
#[tokio::test]
async fn ferrite_player_decodes_registered_wav_source() {
    let sample_count = 4_800usize;
    let data_len = (sample_count * 2) as u32;
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + data_len).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes()); // PCM
    wav.extend(1u16.to_le_bytes()); // mono
    wav.extend(48_000u32.to_le_bytes());
    wav.extend(96_000u32.to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(data_len.to_le_bytes());
    for sample in 0..sample_count {
        wav.extend((if sample % 4 < 2 { 1200i16 } else { -1200 }).to_le_bytes());
    }

    let (proxy, task) = mock_proxy(vec![("/wav", response("audio/wav", &wav))]).await;
    let source = source(config(proxy));
    let samples = decoded_samples(source, ferrite_player::Container::Wav).await;
    assert_eq!(samples, sample_count * 2);
    joined(task).await;
}

#[cfg(feature = "webm")]
#[tokio::test]
async fn ferrite_player_prefers_and_decodes_webm_opus() {
    let wav = AudioFormat::new(AudioContainer::Wav, AudioCodec::Pcm);
    let webm = AudioFormat::new(AudioContainer::WebM, AudioCodec::Opus);
    let (proxy, task) = mock_proxy(vec![(
        "/webm",
        response("audio/webm", include_bytes!("../fixtures/tone.webm")),
    )])
    .await;
    let source = source_with_formats(config(proxy), &[("/wav", wav), ("/webm", webm)]);
    let samples = decoded_samples(source, ferrite_player::Container::WebmOpus).await;
    assert_eq!(samples, 24_000);
    joined(task).await;
}

#[cfg(feature = "aac")]
#[tokio::test]
async fn ferrite_player_decodes_mp4_aac_when_opus_layout_is_incompatible() {
    let mut webm = AudioFormat::new(AudioContainer::WebM, AudioCodec::Opus);
    webm.channels = Some(6);
    let aac = AudioFormat::new(AudioContainer::Mp4, AudioCodec::AacLc);
    let (proxy, task) = mock_proxy(vec![(
        "/mp4",
        response("audio/mp4", include_bytes!("../fixtures/tone.m4a")),
    )])
    .await;
    let source = source_with_formats(config(proxy), &[("/webm", webm), ("/mp4", aac)]);
    let samples = decoded_samples(source, ferrite_player::Container::Mp4Aac).await;
    assert!(samples >= 24_000);
    joined(task).await;
}

#[cfg(feature = "player")]
async fn decoded_samples(source: YoutubeSource, expected: ferrite_player::Container) -> usize {
    use ferrite_player::{AudioPlayerManager, FrameData, ManagerConfig, PlayerConfig};

    let input = source
        .player_input(&Track::new(ID.parse().unwrap()))
        .unwrap();
    let manager = AudioPlayerManager::new(ManagerConfig::default()).unwrap();
    manager.register_source(source).await;
    let mut player = manager.create_player(PlayerConfig::default()).unwrap();
    let metadata = player.play(&input).await.unwrap();
    assert_eq!(metadata.container, expected);
    let mut samples = 0;
    let mut non_silent = false;
    while let Some(frame) = player.next_frame().await.unwrap() {
        let FrameData::Pcm(pcm) = frame.data else {
            panic!("expected PCM")
        };
        samples += pcm.len();
        non_silent |= pcm.iter().any(|sample| sample.abs() > 0.01);
    }
    assert!(non_silent);
    samples
}
