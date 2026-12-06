# Compatibility

| Area | Support |
| --- | --- |
| FerritePlayer | Sibling 0.3.0 development checkout with the `webm` and `aac` feature definitions. The initial integration baseline was `c9a9e39f9dd5278183d926bc3d9a744e4a51306a`, before the codec work. The 0.2.0 release is outside this crate's supported build. |
| Rust | Manifest minimum 1.89. Development checks use stable 1.100 MSVC. The minimum toolchain needs independent verification. |
| Platform | Windows x64/MSVC is the development and test target. Linux and macOS are intended targets with verification pending. |
| Metadata | Public video ID, canonical URL, optional title, channel, channel ID, duration, thumbnail and live status through InnerTube or the optional official Data API. |
| Input context | Watch, short, mobile, Music, Shorts, live and embed links. Plain text and `ytsearch:` use ordinary video search. Public YouTube playlist IDs and URLs support bounded playlist loading. YouTube Music search and mixes are pending. |
| Default engine formats | WAV/PCM, FLAC and MP3. The integration suite uses generated WAV. |
| Optional formats | `opus` enables Ogg/Opus. `webm` enables mono/stereo WebM/Opus. `aac` enables mono/stereo MP4/M4A AAC-LC. A live AAC rendition passed with FerritePlayer's updated decoder. |
| Streaming | Direct adaptive audio from the InnerTube visionOS player response and catalog media via HTTPS. The visionOS path passed live WebM/Opus playback through Tinyproxy. Android VR is opt-in and returned CDN HTTP 403 on the same video. Cipher-only URLs, livestreams, passthrough, listening and seeking are pending. |
| Network | Direct, environment and explicit HTTP/HTTPS CONNECT proxy, public-only TLS origins. Loopback tests use an HTTP CONNECT proxy with TLS to the tunneled origin. A live check passed through an explicit Tinyproxy route. An HTTPS proxy endpoint check is pending. |

See [manual testing](../TESTING.md) and the [FerritePlayer integration report](FERRITEPLAYER-INTEGRATION.md).
