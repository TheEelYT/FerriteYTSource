# Configuration

| Option | Default |
| --- | --- |
| Provider selection | Use the supplied list in order. Metadata and format operations can each be disabled. |
| Input recognition | Exact YouTube hosts, direct IDs off, search prefix recognition on, maximum input 4,096 bytes. |
| Ordinary search | 1–50 results per call, up to one response page and 256 Unicode characters per query. Shares the resolution capacity, network timeout, and JSON byte limit. |
| Playlist loading | 1–500 tracks per call and up to six pages with the native provider. Shares the resolution capacity, network timeout, and per-response JSON byte limit. |
| Capacity | Eight concurrent resolutions and eight downloads per source, shared across clones. |
| Connect and stalled-read timeout | 10 seconds and 15 seconds. |
| Operation timeout | 30 seconds for metadata or a complete media open, including waits for capacity. Subsequent body reads use the stalled-read timeout. |
| Transfer limit | 256 KiB for JSON, 256 MiB per media stream. Media requires Content-Length or chunked framing. |
| Redirects | Up to three. HTTPS on port 443. General requests stay on the original origin. InnerTube media can move between Google video playback endpoints. |
| Format selection | Audio-only. Prefer Opus, then higher known bitrate. Catalog order breaks ties. A configured bitrate cap excludes unknown rates. |

## Proxy routing

- `Proxy::Direct` ignores proxy environment variables.
- `Proxy::Environment` snapshots `HTTPS_PROXY` or `https_proxy` first, then `ALL_PROXY` or `all_proxy`. The uppercase variable takes precedence. With only `HTTP_PROXY` or `http_proxy` set, HTTPS returns a routing error. With no proxy configured, this mode connects directly.
- Environment-mode `NO_PROXY` and `no_proxy` support wildcard, domain, IP and CIDR rules. A matching rule conflicts with a configured proxy and returns a routing error. Direct mode deliberately bypasses environment routing. Explicit mode uses its configured proxy and ignores all environment settings.
- `Proxy::Explicit` accepts an `http://` or `https://` proxy origin. URL user information supplies optional Basic authentication. Credentials go in the CONNECT request only. Use an HTTPS proxy when the proxy connection itself also needs encryption.

Origin DNS is resolved locally. The CONNECT tunnel targets a validated public IP and TLS validates the original hostname. A trusted proxy may live on a private network. It must allow CONNECT to an IP address on port 443. A refusal sends no direct retry. Diagnostics omit signed locators, visitor identifiers, and credentials. The optional official Data API key travels in the HTTPS request header.

The native provider uses visionOS client version 1.02 by default. Set `FERRITE_YT_INNERTUBE_CLIENT=android-vr` or use `InnerTube::android_vr()` to select Android VR. To override the Android VR version, set `FERRITE_YT_INNERTUBE_VERSION` or use `InnerTube::with_client_version`. The provider obtains a visitor identifier through the same transport for each player resolution. A CDN denial terminates the selected request with its HTTP status.

Known-length YouTube media uses consecutive windows of up to 11,862,014 bytes when the locator provides neither a request number nor its own range. The transfer limit applies to the whole rendition, and a partial response must describe the requested window.

Tracing users can enable debug messages for `ferrite_yt_source` to see provider selection and the selected format. The standalone example prints normalized metadata, available format descriptions, decoded sample totals and errors.
