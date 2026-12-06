# Dependencies and license review

| Dependency | Rationale | License selection |
| --- | --- | --- |
| FerritePlayer 0.3.0 development | Optional engine registration and decoding | Apache-2.0 |
| Tokio, Tokio Util | Operations, timeouts, channels and cancellation | MIT |
| Tokio Native TLS, Native TLS | System roots and verified TLS for origins and HTTPS proxies | MIT, and MIT or Apache-2.0 respectively |
| Hyper, Hyper Util, HTTP Body Util, Bytes | Async HTTP/1 framing, CONNECT and bounded byte reads | MIT |
| URL and Percent Encoding | URL parsing and proxy credential decoding | MIT or Apache-2.0 |
| IPNet and Base64 | CIDR rules and proxy authentication | MIT or Apache-2.0 |
| Serde, Serde JSON | InnerTube requests and typed InnerTube and Data API response fields | MIT or Apache-2.0 |
| Thiserror and Tracing | Structured errors and diagnostics | MIT or Apache-2.0 |

The optional codec graph pulls FerritePlayer's Ogg and bundled Opus bindings for `opus` and `webm`. The WebM and MP4 demuxers come from MIT-licensed SoundKit crates. The sibling FerritePlayer checkout uses Apache-2.0 licensed `rusty_aac` 2.3.0 for AAC-LC decoding. Libopus and the Rust Ogg container crate use BSD-3-Clause. Review the matching packaged notices before distribution. Linux uses the system OpenSSL library and its distribution's notices.

Review the resolved transitive license declarations with `cargo metadata --offline --locked --all-features --format-version 1`. The only copyleft alternative in the resolved metadata is `r-efi`, which also offers MIT and Apache-2.0. Use a permissive option where the package offers one. ICU data and Unicode support can require Unicode-3.0 in addition to a permissive code license. The license allowlist is recorded in [deny.toml](../deny.toml).

The initial review inspected 150 resolved package license declarations, including the local workspace crates. Cargo-deny 0.22.2 passed its all-feature license check for the configured Windows, Linux and macOS target graphs.

[RustyPipe](https://docs.rs/crate/rustypipe/0.11.4) was reviewed as a native InnerTube client reference. Its GPL-3.0 license and its distinct service mechanisms keep it outside this dependency graph. No Java, external extractor, Discord, FFmpeg or Node runtime is required. FFmpeg can regenerate the synthetic codec fixtures if desired.
