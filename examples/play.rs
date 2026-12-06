use std::{env, error::Error, sync::Arc};

use ferrite_player::{AudioPlayerManager, FrameData, ManagerConfig, PlayerConfig};
use ferrite_yt_source::{
    AudioCodec, AudioContainer, AudioFormat, AuthorizedMedia, CancellationToken, DataApi,
    InnerTube, MediaCandidate, Proxy, Track, YoutubeClient, YoutubeInput, YoutubeSource,
    YoutubeSourceConfig,
};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    const USAGE: &str = "usage: play search QUERY | play playlist ID_OR_URL [LIMIT] | play metadata|formats|playback|catalog YOUTUBE_URL";
    let mut args = env::args().skip(1);
    let mode = args.next().ok_or(USAGE)?;
    if !matches!(
        mode.as_str(),
        "search" | "playlist" | "metadata" | "formats" | "playback" | "catalog"
    ) {
        return Err(USAGE.into());
    }
    let input = args.next().ok_or(USAGE)?;
    let playlist_limit = if mode == "playlist" {
        args.next()
            .map(|value| value.parse::<usize>())
            .transpose()?
            .unwrap_or(25)
    } else {
        0
    };
    if args.next().is_some() {
        return Err("unexpected extra argument".into());
    }
    let mut config = YoutubeSourceConfig::default();
    config.network.proxy = match env::var("FERRITE_YT_PROXY") {
        Ok(value) if value == "direct" => Proxy::Direct,
        Ok(value) if value == "environment" => Proxy::Environment,
        Ok(value) => Proxy::Explicit(value),
        Err(env::VarError::NotPresent) => Proxy::Direct,
        Err(error) => return Err(error.into()),
    };
    let video = if matches!(mode.as_str(), "search" | "playlist") {
        None
    } else {
        Some(match config.input.parse(&input)? {
            Some(YoutubeInput::Video { id, start, .. }) => (id, start),
            Some(_) => return Err(ferrite_yt_source::Error::UnsupportedOperation.into()),
            None => return Err(ferrite_yt_source::Error::Unrecognized.into()),
        })
    };

    let mut clients: Vec<Arc<dyn YoutubeClient>> = Vec::new();
    if matches!(mode.as_str(), "metadata" | "catalog") {
        match env::var("YOUTUBE_API_KEY") {
            Ok(key) => clients.push(Arc::new(DataApi::new(&key)?)),
            Err(env::VarError::NotPresent) => {}
            Err(error) => return Err(error.into()),
        }
    }
    if mode == "catalog" {
        let mut catalog = AuthorizedMedia::default();
        let format = match env::var("FERRITE_YT_AUDIO_FORMAT")?.as_str() {
            "wav" => AudioFormat::new(AudioContainer::Wav, AudioCodec::Pcm),
            "flac" => AudioFormat::new(AudioContainer::Flac, AudioCodec::Flac),
            "mp3" => AudioFormat::new(AudioContainer::Mp3, AudioCodec::Mp3),
            "ogg-opus" => AudioFormat::new(AudioContainer::Ogg, AudioCodec::Opus),
            "webm-opus" => AudioFormat::new(AudioContainer::WebM, AudioCodec::Opus),
            "mp4-aac-lc" => AudioFormat::new(AudioContainer::Mp4, AudioCodec::AacLc),
            _ => {
                return Err(
                    "audio format must be wav, flac, mp3, ogg-opus, webm-opus or mp4-aac-lc".into(),
                );
            }
        };
        let id = video.ok_or(ferrite_yt_source::Error::Unrecognized)?.0;
        catalog.insert(
            id,
            vec![MediaCandidate::new(
                &env::var("FERRITE_YT_MEDIA_URL")?,
                format,
            )?],
        )?;
        clients.push(Arc::new(catalog));
    } else if clients.is_empty() {
        let profile = optional_env("FERRITE_YT_INNERTUBE_CLIENT")?;
        let version = optional_env("FERRITE_YT_INNERTUBE_VERSION")?;
        let client = match (profile.as_deref(), version.as_deref()) {
            (Some("visionos") | None, None) => InnerTube::default(),
            (Some("android-vr") | None, Some(version)) => InnerTube::with_client_version(version)?,
            (Some("android-vr"), None) => InnerTube::android_vr(),
            (Some("visionos"), Some(_)) => {
                return Err("the client version option applies to Android VR only".into());
            }
            _ => return Err("InnerTube client must be android-vr or visionos".into()),
        };
        clients.push(Arc::new(client));
    }
    let source = YoutubeSource::new(config, clients)?;
    let cancellation = CancellationToken::new();
    tokio::select! {
        biased;
        signal = tokio::signal::ctrl_c() => {
            signal?;
            cancellation.cancel();
            eprintln!("Cancelled");
        }
        result = run(&mode, &input, video, playlist_limit, &source, &cancellation) => result?,
    }
    Ok(())
}

fn optional_env(name: &str) -> Result<Option<String>, env::VarError> {
    match env::var(name) {
        Ok(value) => Ok(Some(value)),
        Err(env::VarError::NotPresent) => Ok(None),
        Err(error) => Err(error),
    }
}

async fn run(
    mode: &str,
    input: &str,
    video: Option<(ferrite_yt_source::VideoId, Option<std::time::Duration>)>,
    playlist_limit: usize,
    source: &YoutubeSource,
    cancel: &CancellationToken,
) -> Result<(), Box<dyn Error>> {
    if mode == "playlist" {
        let playlist = source.load_playlist(input, playlist_limit, cancel).await?;
        println!("{}", playlist.id.canonical_url());
        println!("Title: {:?}", playlist.title);
        println!(
            "Selected video: {:?}",
            playlist.selected.map(|id| id.as_str().to_owned())
        );
        println!(
            "{} tracks, {} unavailable entries, more entries: {}",
            playlist.tracks.len(),
            playlist.skipped_unavailable,
            playlist.has_more,
        );
        for track in playlist.tracks {
            println!(
                "{}  {:?}  {:?}",
                track.canonical_url(),
                track.title,
                track.channel
            );
        }
        return Ok(());
    }
    if mode == "search" {
        let tracks = source.search(input, 5, cancel).await?;
        if tracks.is_empty() {
            println!("No matching videos.");
        }
        for track in tracks {
            println!(
                "{}  {:?}  {:?}",
                track.canonical_url(),
                track.title,
                track.channel,
            );
        }
        return Ok(());
    }
    let (id, start) = video.ok_or(ferrite_yt_source::Error::Unrecognized)?;
    if mode == "formats" {
        println!("Available formats: {:?}", source.formats(id, cancel).await?);
        return Ok(());
    }
    let track = if source.capabilities().metadata {
        let track = source.resolve(input, cancel).await?;
        println!("{}", track.canonical_url());
        println!("Title: {:?}", track.title);
        println!("Channel: {:?}", track.channel);
        println!("Duration: {:?}", track.duration);
        track
    } else {
        Track {
            start,
            ..Track::new(id)
        }
    };
    if mode == "metadata" {
        return Ok(());
    }

    let manager = AudioPlayerManager::new(ManagerConfig::default())?;
    manager.register_source(source.clone()).await;
    let mut player = manager.create_player(PlayerConfig::default())?;
    let metadata = player.play(&source.player_input(&track)?).await?;
    let mut samples = 0;
    while let Some(frame) = player.next_frame().await? {
        if let FrameData::Pcm(pcm) = frame.data {
            samples += pcm.len();
        }
    }
    println!(
        "{:?}: decoded {samples} interleaved PCM samples",
        metadata.container
    );
    Ok(())
}
