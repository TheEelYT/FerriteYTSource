# Changelog

## 0.2.0

First GitHub release. Use the sibling FerritePlayer `v0.3.0` checkout for WebM/Opus and MP4/AAC-LC playback.

- Added validated YouTube identifiers, separate track metadata and ordered client capabilities.
- Added official Data API metadata and a catalog for authorized HTTPS media.
- Added an upstream-style native InnerTube client for anonymous metadata and direct adaptive audio, with pinned Google video CDN redirects.
- Switched the default InnerTube profile to visionOS after reproducing Android VR media HTTP 403 and verifying live playback through Tinyproxy. Added bounded CDN byte ranges and a specific error for CDN denials.
- Added ordinary YouTube search for plain text and `ytsearch:`. Search returns ordered, bounded video tracks that applications can queue through the existing playback adapter.
- Added bounded playlist resolution with InnerTube continuation, ordered stable tracks, selected-video context and unavailable-entry counts.
- Added public-only HTTPS streaming with direct and fail-closed CONNECT routing, cancellation and resource limits.
- Added FerritePlayer registration, a headless playback example and deterministic parser, TLS proxy and PCM decoding tests.
- Verified WebM/Opus and MP4/AAC-LC source playback through FerritePlayer's corresponding optional codec features.
