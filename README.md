# FerriteYTSource

FerriteYTSource is a native Rust YouTube source manager for [FerritePlayer](https://github.com/TheEelYT/FerritePlayer). Its ordered client architecture is based on [Lavalink Developers' youtube-source](https://github.com/lavalink-devs/youtube-source). FerritePlayer owns decoding and frame production. Applications provide the output device or transport.

This is development work for 0.1.0. The native `InnerTube` client resolves video metadata and direct adaptive audio URLs using the visionOS profile by default. FerriteYTSource selects WebM/Opus or MP4/M4A AAC-LC and streams the selected rendition into FerritePlayer. The visionOS path decoded a live YouTube video through Tinyproxy on Windows. Listening checks are pending. The official Data API and a catalog of externally supplied media remain optional providers.

## Build

Keep FerriteYTSource and FerritePlayer as sibling checkouts. This crate uses the local FerritePlayer 0.3.0 development checkout. On Windows, use MSVC Rust and Visual Studio with Desktop development with C++. On Linux, install the OpenSSL development libraries, pkg-config and a C toolchain. On macOS, install Xcode Command Line Tools. CMake is additionally needed for the optional bundled Opus decoder. See the [compatibility matrix](docs/compatibility.md) for verified configurations.

```powershell
cargo build --workspace --locked
```

An application with both checkouts available can add the source as a path dependency:

```toml
[dependencies]
ferrite-yt-source = { path = "../FerriteYTSource" }
ferrite-player = { path = "../FerritePlayer/crates/ferrite-player" }
```

Disable the source crate's default features to use its metadata and async media APIs independently of FerritePlayer.
Enable `webm` for WebM/Opus, `aac` for MP4/M4A AAC-LC, or `opus` for Ogg/Opus. The sibling checkout must expose the corresponding FerritePlayer features.

## Resolve and play

The parser recognizes watch, short, mobile, Music, Shorts, live and embed video links on exact YouTube hosts. `YoutubeSource::search` accepts plain text or `ytsearch:` and returns up to the requested number of video tracks. `YoutubeSource::load_playlist` accepts a playlist ID or URL and returns a bounded batch in playlist order. Resolving a watch URL with `list=` selects the video and retains the playlist context. YouTube Music search and YouTube mixes are pending. Direct IDs are opt-in in the generic parser. Parsed start offsets are available as metadata. The current adapter rejects nonzero offsets.

```powershell
cargo run --locked --example play -- search 'Sonic 3 ending theme'
$playlist = Read-Host 'Public YouTube playlist URL or ID'
cargo run --locked --example play -- playlist $playlist 25
$video = Read-Host 'YouTube watch URL for your test video'
cargo run --locked --example play -- metadata $video
cargo run --locked --example play -- formats $video
cargo run --locked --features 'webm,aac' --example play -- playback $video
```

The example registers the source, opens a custom input, and counts decoded PCM samples. Press Ctrl+C to cancel. In an application, construct a `YoutubeSource` with `Arc::new(InnerTube::default())`, call `manager.register_source(source.clone()).await`, and pass `source.player_input(&track)?` to `player.play`. If a response contains only encrypted locators, it returns `PlayerScriptRequired`. Use [TESTING.md](TESTING.md) for an opt-in live check, proxy commands and the separate `catalog` example mode.

## Proxy

`NetworkOptions::proxy` supports direct, environment and explicit HTTP(S) CONNECT routing. The example uses `FERRITE_YT_PROXY=environment`, a proxy URL or `direct`. One transport handles the visitor, player, and media requests with TLS verification, pinned public destination addresses, and bounded reads. YouTube media redirects are restricted to the Google video CDN. See [configuration](docs/configuration.md) for environment precedence and timeout defaults.

## License

Apache-2.0. The upstream MIT notice, reference revision, and implementation differences are recorded in [third-party notices](THIRD-PARTY-NOTICES.md) and the [upstream review](docs/upstream.md).
