use std::io::{self, Read};

use bytes::{Buf, Bytes};
use ferrite_player::{
    AudioSource, Input, MediaStream, SourceCancellation, SourceFuture, SourceRequest,
};
use tokio::sync::mpsc;

use crate::{AudioFormat, CancellationToken, Error, Track, YoutubeInput, YoutubeSource};

impl YoutubeSource {
    /// Create a namespaced custom input for a resolved video. URL start offsets
    /// cannot be honored by the current FerritePlayer external-source API.
    pub fn player_input(&self, track: &Track) -> ferrite_player::Result<Input> {
        if track.start.is_some_and(|start| !start.is_zero()) {
            return Err(ferrite_player::Error::SeekUnsupported);
        }
        Ok(Input::Custom(format!("ferrite-youtube:{}", track.id)))
    }
}

impl AudioSource for YoutubeSource {
    fn open<'a>(&'a self, request: SourceRequest<'a>) -> SourceFuture<'a> {
        Box::pin(async move {
            let Input::Custom(raw) = request.input() else {
                return Ok(None);
            };
            let id = if let Some(id) = raw.strip_prefix("ferrite-youtube:") {
                id.parse().map_err(player_error)?
            } else {
                match self.parse(raw).map_err(player_error)? {
                    Some(YoutubeInput::Video { id, start, .. }) => {
                        if start.is_some_and(|start| !start.is_zero()) {
                            return Err(ferrite_player::Error::SeekUnsupported);
                        }
                        id
                    }
                    Some(_) => return Err(player_error(Error::UnsupportedOperation)),
                    None => return Ok(None),
                }
            };
            let cancellation = request.cancellation();
            let cancel = CancellationToken::new();
            let stream = tokio::select! {
                biased;
                _ = cancellation.cancelled() => return Err(ferrite_player::Error::Cancelled),
                result = self.open_matching(id, &cancel, AudioFormat::player_supported) => result.map_err(player_error)?,
            };
            Ok(Some(bridge(stream, cancellation)))
        })
    }
}

fn player_error(error: Error) -> ferrite_player::Error {
    match error {
        Error::Cancelled => ferrite_player::Error::Cancelled,
        Error::UnsupportedFormat => ferrite_player::Error::UnsupportedFormat,
        other => ferrite_player::Error::Source(other.to_string()),
    }
}

pub(crate) fn bridge(
    mut stream: crate::MediaStream,
    cancellation: SourceCancellation,
) -> MediaStream {
    let (sender, receiver) = mpsc::channel(2);
    let task_cancel = cancellation.clone();
    tokio::spawn(async move {
        loop {
            let permit = tokio::select! {
                biased;
                _ = task_cancel.cancelled() => break,
                permit = sender.reserve() => match permit {
                    Ok(permit) => permit,
                    Err(_) => break,
                },
            };
            let next = tokio::select! {
                biased;
                _ = task_cancel.cancelled() => break,
                _ = sender.closed() => break,
                next = stream.next_chunk() => next,
            };
            match next {
                Ok(Some(chunk)) if !chunk.is_empty() => {
                    permit.send(Ok(chunk));
                }
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(error) => {
                    permit.send(Err(io::Error::other(error)));
                    break;
                }
            }
        }
    });
    MediaStream::new(Reader {
        receiver,
        pending: Bytes::new(),
        cancellation,
    })
}

struct Reader {
    receiver: mpsc::Receiver<io::Result<Bytes>>,
    pending: Bytes,
    cancellation: SourceCancellation,
}

impl Read for Reader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        if self.cancellation.is_cancelled() {
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        if self.pending.is_empty() {
            self.pending = match self.receiver.blocking_recv() {
                Some(chunk) => chunk?,
                None if self.cancellation.is_cancelled() => {
                    return Err(io::ErrorKind::ConnectionAborted.into());
                }
                None => return Ok(0),
            };
        }
        let count = self.pending.len().min(out.len());
        self.pending.copy_to_slice(&mut out[..count]);
        Ok(count)
    }
}
