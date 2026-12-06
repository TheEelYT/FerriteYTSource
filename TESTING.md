# Verification

The automated tests use generated media and an isolated loopback proxy. The live checks below are opt-in and require a YouTube test video. The separate catalog check uses an operator-supplied HTTPS rendition. Windows listening, Tinyproxy, and Discord checks require the owner.

## Prepare the Windows build

Run from the FerriteYTSource checkout in a fresh PowerShell session. Check out FerritePlayer `v0.3.0` in the sibling directory before running the all-feature checks.

```powershell
rustc --version
cargo build --workspace --locked
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$cmake = & $vswhere -latest -products '*' -find '**\cmake.exe' | Select-Object -First 1
if ($cmake) { $env:Path = (Split-Path $cmake) + ';' + $env:Path }
cargo build --workspace --all-features --locked
$video = Read-Host 'Authorized YouTube watch URL'
```

## Manual checklist

| ID | Feature and prerequisites | Steps and expected result | Result | Observations |
| --- | --- | --- | --- | --- |
| SRC-01 | Native source resolution | Run the metadata command below with watch, short and Music URLs for the same public ID. Expect the canonical watch URL and matching title, channel and duration where supplied. Add a Data API key to exercise the optional metadata provider separately. | Pending | |
| SRC-02 | Invalid and unavailable inputs | Run metadata with a shortened URL containing an invalid ID, an unrelated HTTPS URL and an unavailable video. Expect invalid input, unrecognized input and a no-match/denial outcome respectively. | Pending | |
| SEARCH-01 | Ordinary video search | Run `search` with plain text and the same text prefixed by `ytsearch:`. Expect up to five video links with display metadata. Expect unsupported operation for `ytmsearch:` and an input error for an empty ordinary query. | Live plain query and mock prefixed search passed. | Pagination is pending. |
| LIST-01 | Bounded playlist loading | Run `playlist` with a public playlist ID or URL and a track limit. Verify the title, original order, unavailable count, and remaining-entries flag. Explicitly load a watch link containing `list=` and verify its selected video ID. | Live and fixture checks passed. | The live requests returned bounded batches of 3 and 105 tracks. |
| PLAY-01 | Native YouTube playback | Run `formats` and `playback` for a test video. Expect WebM/Opus or MP4/AAC-LC availability and a positive decoded PCM sample count. Listen through the application output adapter and check duration, pitch, stereo positioning, and audible distortion. | WebM and AAC decode passed. The owner passed Discord listening checks for both codecs on MX Linux. | AAC passed after FerritePlayer switched decoders. |
| PLAY-03 | Catalog fixture | Run `catalog` with an HTTPS WAV, WebM/Opus or MP4/AAC-LC rendition and the matching feature flags. Expect a positive decoded PCM sample count and completion. | Pending | |
| PLAY-02 | Timestamps and terminal state | Try a watch URL with `&t=30s` in playback mode. Expect a seeking-unsupported error. Play an unoffset rendition to completion and check that the output ends at the expected point. | Pending | |
| PROXY-01 | Explicit Tinyproxy | Set `FERRITE_YT_PROXY` to the proxy URL and run both metadata and playback. Confirm a CONNECT to the validated public address in the proxy log for each. | Metadata and WebM decode passed. | Proxy log review pending. |
| PROXY-02 | Environment and direct routing | Set both proxy environment variables and choose environment mode. Expect the same CONNECT behavior. Repeat with a matching `NO_PROXY` rule and expect a routing error. On a host with direct egress, choose direct mode and expect no CONNECT through Tinyproxy. | Pending | |
| ERR-01 | Proxy refusal and media errors | Point the example at a known closed proxy port. Expect a proxy error without direct retry. For an authorized fixture whose server can return a deliberate 403, 429 or truncated response, expect an access-denied, rate-limited or playback read error. | Pending | |
| RES-01 | Cancellation and repeated playback | Interrupt a slow authorized transfer with Ctrl+C. Expect cancellation and a closed tunnel. Reopen the test track repeatedly and confirm old connections disappear. Automated tests also cancel during CONNECT and during a stalled response. | Pending | |
| BOT-01 | SteveBot playlist playback | Follow the [SteveBot handoff](docs/STEVEBOT-INTEGRATION.md) and play a YouTube playlist in a test guild. | Discord playlist playback passed, as confirmed by the project owner. | |
| BOT-02 | SteveBot playback controls | Check now-playing metadata, stereo output, pause/resume, stop, replacement, and playback after a failed request in a test guild. | Pending | |

### Resolve and play directly from YouTube

```powershell
cargo run --locked --example play -- metadata $video
cargo run --locked --example play -- formats $video
cargo run --locked --features 'webm,aac' --example play -- playback $video
```

The `metadata` command uses the Data API when `YOUTUBE_API_KEY` is set. The `formats` and `playback` commands use InnerTube. Run in a fresh terminal for native metadata verification.

### Search

```powershell
cargo run --locked --example play -- search 'Sonic 3 ending theme'
cargo run --locked --example play -- search 'ytsearch:Sonic 3 ending theme'
```

Each invocation prints up to five video links with title and channel. Pass a selected link to `playback` or call `player_input` with the returned track in an application. A live plain query returned five video links through the explicit Tinyproxy route. The isolated fixture also verifies the prefix, Unicode query, and playback of the same returned ID.

### Load a playlist

```powershell
$playlist = Read-Host 'Public YouTube playlist URL or ID'
cargo run --locked --example play -- playlist $playlist 25
$watchWithPlaylist = Read-Host 'YouTube watch URL with a list parameter'
cargo run --locked --example play -- playlist $watchWithPlaylist 1
```

The first command prints a bounded batch. The second keeps the watch link's selected video ID even when only the first playlist entry is returned. Live checks through Tinyproxy confirmed both behaviors. The isolated continuation fixture verifies order, repeated IDs, one shared visitor context, and the unavailable count.

### Decode a catalog fixture

```powershell
$env:FERRITE_YT_MEDIA_URL = Read-Host 'Authorized HTTPS media URL for the same video'
$env:FERRITE_YT_AUDIO_FORMAT = 'wav'
cargo run --locked --example play -- catalog $video
$env:FERRITE_YT_MEDIA_URL = Read-Host 'Authorized HTTPS WebM/Opus URL'
$env:FERRITE_YT_AUDIO_FORMAT = 'webm-opus'
cargo run --locked --features webm --example play -- catalog $video
$env:FERRITE_YT_MEDIA_URL = Read-Host 'Authorized HTTPS MP4/M4A AAC-LC URL'
$env:FERRITE_YT_AUDIO_FORMAT = 'mp4-aac-lc'
cargo run --locked --features aac --example play -- catalog $video
```

Use a distinct local fixture to compare device playback with the same FerritePlayer decoder. For WAV, the sibling CLI can play the corresponding direct URL through the default audio output:

```powershell
$wav = Read-Host 'Authorized HTTPS WAV URL'
cargo run --manifest-path ../FerritePlayer/Cargo.toml -p ferrite-cli --locked -- play $wav
```

This direct CLI check covers listening. The FerriteYTSource example covers source registration, format selection, transport and headless decoding.

### Verify Tinyproxy

Use the proxy URL only in your terminal or application configuration. The example keeps proxy configuration scoped to the source.

```powershell
$proxy = Read-Host 'Tinyproxy HTTP URL'
$env:FERRITE_YT_PROXY = $proxy
cargo run --locked --example play -- metadata $video
cargo run --locked --features 'webm,aac' --example play -- playback $video

$env:HTTP_PROXY = $proxy
$env:HTTPS_PROXY = $proxy
$env:FERRITE_YT_PROXY = 'environment'
cargo run --locked --example play -- metadata $video
cargo run --locked --features 'webm,aac' --example play -- playback $video
$env:NO_PROXY = 'youtubei.googleapis.com'
cargo run --locked --example play -- metadata $video
Remove-Item Env:NO_PROXY

$env:FERRITE_YT_PROXY = 'http://127.0.0.1:1'
cargo run --locked --example play -- metadata $video

# Restore direct source routing for a host with direct egress.
$env:FERRITE_YT_PROXY = 'direct'
```

Record example errors and Tinyproxy CONNECT statuses without copying keys, proxy credentials or media URLs. If port 1 is in use, replace it with a known closed local port. Use the example in a fresh shell or restore your previous environment values when finished.

### Integration limitations

The InnerTube visitor, player, and CDN request sequence is verified against an isolated proxy and generated audio. Cipher-only responses report `PlayerScriptRequired`. Music search, mixes, external seeks, livestreams, stream renewal, and Opus passthrough remain open. See the [integration report](docs/FERRITEPLAYER-INTEGRATION.md).

On December 3, 2026, the Windows playback command with `webm,aac` decoded 28,765,624 interleaved PCM samples through explicit Tinyproxy using the default visionOS profile. The earlier Android VR attempt had resolved metadata and formats but returned HTTP 403 when opening audio. The same visionOS run with only `aac` reached FerritePlayer and returned `Decode("invalid AAC bitstream: raw access unit has non-zero trailing bits")`. The generated AAC fixture still passes. The live run was headless.

After refreshing the lockfile against the FerritePlayer checkout with `rusty_aac` 2.3.0, the same AAC-only live run completed and decoded 28,771,194 interleaved PCM samples.

## Automated checks

Verified on Windows x64 with Rust 1.100 MSVC and clean sibling checkouts using [FerritePlayer commit `b5c96c0`](https://github.com/TheEelYT/FerritePlayer/commit/b5c96c0ff055c12f657ceca243959a13f6313bc1). The bundled Opus build used a short `CARGO_TARGET_DIR` to stay within MSBuild's path-length limits.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | Passed |
| All-target, all-feature Clippy with `-D warnings` | Passed |
| Default tests | 18 passed |
| All-feature tests | 20 passed, including mock playlist continuation, InnerTube search and WebM playback, consecutive CDN ranges, and the WAV and AAC-LC catalog fixtures |
| No-default-feature tests | 17 passed |
| Default debug and release builds | Passed |
| All-feature API documentation build | Passed |
| All-feature cargo-deny license check | Passed for the configured Windows, Linux and macOS target graphs |

The loopback proxy tests verified IP-address CONNECT, origin TLS, proxy credential isolation, proxy refusal, same-origin redirects and Google video CDN redirects, response limits, truncation, and cancellation before headers and while a media connection was idle. The InnerTube test also verified visitor header placement and the request and response video IDs.
