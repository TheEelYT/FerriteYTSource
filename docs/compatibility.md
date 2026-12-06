# Compatibility

| Area | Support |
| --- | --- |
| FerritePlayer | Sibling [`v0.3.0`](https://github.com/TheEelYT/FerritePlayer/releases/tag/v0.3.0) checkout with the `webm` and `aac` feature definitions. |
| Rust | Manifest minimum 1.89. Development checks use stable 1.100 MSVC. The minimum toolchain needs independent verification. |
| Platform | Windows x64/MSVC is the automated test target. The project owner verified Discord playback through SteveBot on MX Linux. Standalone Linux and macOS test suites are pending. |
| Metadata | Public video ID, canonical URL, optional title, channel, channel ID, duration, thumbnail and live status through InnerTube or the optional official Data API. |
| Input context | Watch, short, mobile, Music, Shorts, live and embed links. Plain text and `ytsearch:` use ordinary video search. Public YouTube playlist IDs and URLs support bounded playlist loading. YouTube Music search and mixes are pending. |
| Default engine formats | WAV/PCM, FLAC and MP3. The integration suite uses generated WAV. |
| Optional formats | `opus` enables Ogg/Opus. `webm` enables mono/stereo WebM/Opus. `aac` enables mono/stereo MP4/M4A AAC-LC. A live AAC rendition passed with FerritePlayer's updated decoder. |
| Streaming | Direct adaptive audio from the InnerTube visionOS player response and catalog media via HTTPS. The visionOS path passed live WebM/Opus playback through Tinyproxy. Android VR is opt-in and returned CDN HTTP 403 on the same video. Cipher-only URLs, livestreams, passthrough and seeking are pending. |
| Network | Direct, environment and explicit HTTP/HTTPS CONNECT proxy, public-only TLS origins. Loopback tests use an HTTP CONNECT proxy with TLS to the tunneled origin. A live check passed through an explicit Tinyproxy route. An HTTPS proxy endpoint check is pending. |

See [manual testing](../TESTING.md) and the [FerritePlayer integration report](FERRITEPLAYER-INTEGRATION.md).
