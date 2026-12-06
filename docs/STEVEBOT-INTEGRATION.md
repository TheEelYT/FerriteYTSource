# Stevebot integration

Enable the local FerriteYTSource 0.1.0 development crate behind a bot feature. Use the same FerritePlayer 0.3.0 development checkout for the bot, Songbird adapter and source dependency. Forward the source crate's `webm` or `aac` features when needed. Keep the source and its configuration optional so existing file and HTTP commands continue to work.

```toml
[features]
youtube = ["dep:ferrite-yt-source"]

[dependencies]
ferrite-yt-source = { path = "../FerriteYTSource", optional = true, features = ["webm", "aac"] }
```

At startup, configure a `YoutubeSource` with `Arc::new(InnerTube::default())` for native YouTube metadata and playback. Register a clone with the shared `AudioPlayerManager`. Configure `NetworkOptions::proxy` on that source only. In development this can point to Tinyproxy. A direct deployment can use `Proxy::Direct`. Discord traffic uses the bot's own connection settings.

Dispatch recognized video references via the source before any local file path fallback. Use `source.resolve` for display metadata, queue the stable `Track` or its video ID, and call `source.player_input(&track)` for playback. Pass the custom input to the same player feeding the Songbird adapter. Keep metadata and errors normalized for guild-facing messages. Treat unavailable media, denied access, rate limiting and proxy failures as separate outcomes. The public source methods return structured errors. FerritePlayer's current custom-source error mapping uses fixed diagnostic text for most source errors.

For ordinary search text or a `ytsearch:` query, call `source.search(query, 5, &cancel).await?`. The limit can be 1–50. Results from the first page are distinct video `Track` values in the order YouTube returns them. An empty vector means no matches. The bot can take the first candidate or offer a selection. Queue the resulting `Track`, then pass it to `source.player_input(&track)` like a resolved link. Media resolution still occurs when playback opens, so search results can include videos unavailable to the active playback client.

For a playlist URL or an explicit request to import the playlist from a watch link, call `source.load_playlist(input, limit, &cancel).await?`. Choose a limit in 1–500 based on the guild queue's available capacity. `Playlist.tracks` contains ordered `Track` values with stable video IDs. Repeated playlist entries are preserved. Load a watch link through `source.resolve` for the normal single-video action.

- `Playlist.selected` contains the video ID supplied by a watch link, even if its position falls outside the returned batch.
- `Playlist.skipped_unavailable` counts unavailable entries observed in the fetched pages. YouTube can hide additional entries. Observed unavailable entries are omitted from `tracks`.
- The native provider follows up to six pages with one visitor context and returns `Playlist.has_more` when entries or continuation pages remain. Continuation tokens stay inside the source. Each public call starts at the beginning.
- A successful empty playlist returns an empty batch. Response parsing and transport errors return an error for the whole load. Apply the batch to the queue after a successful return.

YouTube Music search and mixes are pending. In one guild, verify that `/play` accepts plain text, a YouTube video link, and an explicit playlist link. Check queue order and size, the single-video default for a watch link with `list=`, and recovery after a playback failure.
