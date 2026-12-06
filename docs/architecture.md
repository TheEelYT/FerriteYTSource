# Architecture

`InputOptions` recognizes YouTube references. `YoutubeSource` selects an ordered provider for the requested operation. `InnerTube` fetches a visitor identifier and uses the selected player profile to resolve metadata and adaptive audio. `DataApi` offers public metadata and `AuthorizedMedia` maps a stable ID to an explicit list of media renditions. External providers implement `YoutubeClient` and can use `ClientRequest` for bounded JSON requests over the configured transport.

The search API uses the same resolution capacity, provider dispatch, visitor lookup, and proxy transport. It extracts distinct video tracks in service order from the first page. Applications decide which result to queue. Adaptive formats are loaded at playback time.

Playlist loading uses the same resolution operation and reuses a single visitor context across continuation requests. It returns metadata and a bounded batch of stable tracks in playlist order, including repeated entries. Applications own queue admission, shuffle and advancement. FerritePlayer handles playback and track lifecycle events.

A track descriptor can be queued without any temporary locator. When the player opens it, the source resolves candidate URLs again, applies its audio-only and bitrate preferences, and checks the active engine features for codec and container compatibility. Metadata and media requests share the same HTTPS transport. Download slots are held while streams are active, and the adapter reserves channel capacity before requesting another chunk. Each player read consumes a bounded chunk on FerritePlayer's decode worker.

The source owns request cancellation, transfer limits, format negotiation and source metadata. FerritePlayer owns demuxing, decoding, sample conversion, filters and output frames. The application owns the device, Discord or other output. Custom media is forward-only, so its start offsets and random seeks are unavailable through the current player API.

The transport starts a new HTTP/1 connection for each request. General requests stay on the same origin. The native provider can follow media redirects between validated `googlevideo.com` playback endpoints. When the rendition length is known, it can read consecutive byte ranges without changing the signed query parameters. An explicit access denial terminates the request. Connection pooling, automatic retries, and stream renewal are deferred. See [configuration](configuration.md).
