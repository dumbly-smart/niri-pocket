//! Length-prefixed postcard messages.

use serde::{Serialize, de::DeserializeOwned};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Upper bound for one control message, checked before anything is allocated.
pub const MAX_MESSAGE: usize = 1 << 20;
/// Upper bound for one encoded video frame, checked before anything is allocated.
pub const MAX_VIDEO_FRAME: usize = 16 << 20;

#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("message of {0} bytes exceeds the limit")]
    TooLarge(usize),
    #[error("malformed message: {0}")]
    Malformed(#[from] postcard::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub async fn write_message<T: Serialize>(
    out: &mut (impl AsyncWrite + Unpin),
    message: &T,
) -> Result<(), FrameError> {
    let body = postcard::to_stdvec(message)?;
    if body.len() > MAX_MESSAGE {
        return Err(FrameError::TooLarge(body.len()));
    }
    let mut buf = Vec::with_capacity(4 + body.len());
    buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
    buf.extend_from_slice(&body);
    out.write_all(&buf).await?;
    Ok(())
}

pub async fn read_message<T: DeserializeOwned>(
    input: &mut (impl AsyncRead + Unpin),
) -> Result<T, FrameError> {
    let len = input.read_u32_le().await? as usize;
    if len > MAX_MESSAGE {
        return Err(FrameError::TooLarge(len));
    }
    let mut body = vec![0; len];
    input.read_exact(&mut body).await?;
    Ok(postcard::from_bytes(&body)?)
}

/// One encoded access unit on the video stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoFrame {
    pub seq: u32,
    pub keyframe: bool,
    pub width: u16,
    pub height: u16,
    pub data: Vec<u8>,
}

pub async fn write_video(
    out: &mut (impl AsyncWrite + Unpin),
    frame: &VideoFrame,
) -> Result<(), FrameError> {
    if frame.data.len() > MAX_VIDEO_FRAME {
        return Err(FrameError::TooLarge(frame.data.len()));
    }
    let mut head = [0u8; 13];
    head[..4].copy_from_slice(&frame.seq.to_le_bytes());
    head[4] = frame.keyframe as u8;
    head[5..7].copy_from_slice(&frame.width.to_le_bytes());
    head[7..9].copy_from_slice(&frame.height.to_le_bytes());
    head[9..].copy_from_slice(&(frame.data.len() as u32).to_le_bytes());
    out.write_all(&head).await?;
    out.write_all(&frame.data).await?;
    Ok(())
}

pub async fn read_video(input: &mut (impl AsyncRead + Unpin)) -> Result<VideoFrame, FrameError> {
    let seq = input.read_u32_le().await?;
    let keyframe = input.read_u8().await? != 0;
    let width = input.read_u16_le().await?;
    let height = input.read_u16_le().await?;
    let len = input.read_u32_le().await? as usize;
    if len > MAX_VIDEO_FRAME {
        return Err(FrameError::TooLarge(len));
    }
    let mut data = vec![0; len];
    input.read_exact(&mut data).await?;
    Ok(VideoFrame { seq, keyframe, width, height, data })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::{ClientMsg, NiriAction};

    #[tokio::test]
    async fn messages_round_trip() {
        let sent = vec![
            ClientMsg::PointerMotion { dx: 1.5, dy: -2.0 },
            ClientMsg::Text("héllo ✓".into()),
            ClientMsg::Niri(NiriAction::FocusWindow(42)),
        ];
        let mut wire = Vec::new();
        for m in &sent {
            write_message(&mut wire, m).await.unwrap();
        }
        let mut input = wire.as_slice();
        for m in &sent {
            assert_eq!(&read_message::<ClientMsg>(&mut input).await.unwrap(), m);
        }
        assert!(input.is_empty());
    }

    #[tokio::test]
    async fn video_round_trips() {
        let frame = VideoFrame {
            seq: 7,
            keyframe: true,
            width: 1920,
            height: 1200,
            data: vec![0, 0, 0, 1, 0x65],
        };
        let mut wire = Vec::new();
        write_video(&mut wire, &frame).await.unwrap();
        assert_eq!(read_video(&mut wire.as_slice()).await.unwrap(), frame);
    }

    #[tokio::test]
    async fn oversized_lengths_are_rejected_before_reading() {
        let wire = u32::MAX.to_le_bytes();
        let err = read_message::<ClientMsg>(&mut wire.as_slice()).await.unwrap_err();
        assert!(matches!(err, FrameError::TooLarge(_)));

        let mut video = vec![0; 9];
        video.extend_from_slice(&u32::MAX.to_le_bytes());
        let err = read_video(&mut video.as_slice()).await.unwrap_err();
        assert!(matches!(err, FrameError::TooLarge(_)));
    }

    #[tokio::test]
    async fn garbage_is_an_error_not_a_panic() {
        let mut wire = 4u32.to_le_bytes().to_vec();
        wire.extend_from_slice(&[0xff; 4]);
        assert!(read_message::<ClientMsg>(&mut wire.as_slice()).await.is_err());
    }
}
