//! Hardware H.264 decoding straight onto the app's video surface.

use std::{
    sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    time::{Duration, Instant},
};

use ndk::{
    media::{
        media_codec::{
            DequeuedInputBufferResult, DequeuedOutputBufferInfoResult, MediaCodec,
            MediaCodecDirection,
        },
        media_format::MediaFormat,
    },
    native_window::NativeWindow,
};
use niri_pocket_proto::frame::VideoFrame;

use crate::core::VideoSink;

enum Job {
    /// Answered once the old surface is no longer used.
    Surface(Option<NativeWindow>, Sender<()>),
    Reset,
    Frame(VideoFrame),
}

pub struct Decoder {
    jobs: std::sync::Mutex<Sender<Job>>,
}

impl Decoder {
    pub fn start() -> std::io::Result<Self> {
        let (jobs, queue) = channel();
        std::thread::Builder::new().name("decoder".into()).spawn(move || run(&queue))?;
        Ok(Self { jobs: jobs.into() })
    }

    fn send(&self, job: Job) {
        let _ = self.jobs.lock().unwrap_or_else(|e| e.into_inner()).send(job);
    }

    /// Returns only when the previous surface may be destroyed.
    pub fn set_surface(&self, surface: Option<NativeWindow>) {
        let (done, wait) = channel();
        self.send(Job::Surface(surface, done));
        let _ = wait.recv_timeout(Duration::from_secs(2));
    }
}

impl VideoSink for Decoder {
    fn reset(&self) {
        self.send(Job::Reset);
    }

    fn frame(&self, frame: VideoFrame) {
        self.send(Job::Frame(frame));
    }
}

struct Running {
    codec: MediaCodec,
    began: Instant,
    /// Frames handed in but not yet shown.
    waiting: u32,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.codec.stop();
    }
}

fn run(queue: &Receiver<Job>) {
    let mut surface: Option<NativeWindow> = None;
    let mut running: Option<Running> = None;
    loop {
        let busy = running.as_ref().is_some_and(|r| r.waiting > 0);
        let wait = if busy { Duration::from_millis(2) } else { Duration::from_secs(60) };
        match queue.recv_timeout(wait) {
            Ok(Job::Surface(new, done)) => {
                running = None;
                surface = new;
                let _ = done.send(());
            }
            Ok(Job::Reset) => running = None,
            Ok(Job::Frame(frame)) => {
                if running.is_none()
                    && frame.keyframe
                    && let Some(surface) = &surface
                {
                    match open(&frame, surface) {
                        Ok(new) => running = Some(new),
                        Err(e) => log::error!("no video decoder: {e}"),
                    }
                }
                if let Some(r) = &mut running
                    && let Err(e) = r.decode(&frame)
                {
                    log::error!("decoding failed: {e}");
                    running = None;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if let Some(r) = &mut running
            && let Err(e) = r.show_finished()
        {
            log::error!("decoder failed: {e}");
            running = None;
        }
    }
}

fn open(frame: &VideoFrame, surface: &NativeWindow) -> Result<Running, String> {
    let codec = MediaCodec::from_decoder_type("video/avc").ok_or("no H.264 decoder")?;
    let mut format = MediaFormat::new();
    format.set_str("mime", "video/avc");
    format.set_i32("width", frame.width.into());
    format.set_i32("height", frame.height.into());
    // Realtime priority, and no buffering for reordering: the stream has no B-frames.
    format.set_i32("priority", 0);
    format.set_i32("low-latency", 1);
    codec
        .configure(&format, Some(surface), MediaCodecDirection::Decoder)
        .and_then(|()| codec.start())
        .map_err(|e| e.to_string())?;
    log::info!("decoding {}x{} with {:?}", frame.width, frame.height, codec.name());
    Ok(Running { codec, began: Instant::now(), waiting: 0 })
}

impl Running {
    fn decode(&mut self, frame: &VideoFrame) -> Result<(), String> {
        let give_up = Instant::now() + Duration::from_secs(1);
        let mut buffer = loop {
            match self
                .codec
                .dequeue_input_buffer(Duration::from_millis(5))
                .map_err(|e| e.to_string())?
            {
                DequeuedInputBufferResult::Buffer(buffer) => break buffer,
                DequeuedInputBufferResult::TryAgainLater if Instant::now() > give_up => {
                    return Err("the decoder is stuck".into());
                }
                // Finished pictures may be holding the buffers it needs.
                DequeuedInputBufferResult::TryAgainLater => {}
            }
            self.waiting -= show(&self.codec)?.min(self.waiting);
        };
        let room = buffer.buffer_mut();
        if frame.data.len() > room.len() {
            return Err(format!("a {} byte frame does not fit", frame.data.len()));
        }
        for (to, from) in room.iter_mut().zip(&frame.data) {
            to.write(*from);
        }
        let time = self.began.elapsed().as_micros() as u64;
        self.codec
            .queue_input_buffer(buffer, 0, frame.data.len(), time, 0)
            .map_err(|e| e.to_string())?;
        self.waiting += 1;
        Ok(())
    }

    fn show_finished(&mut self) -> Result<(), String> {
        self.waiting -= show(&self.codec)?.min(self.waiting);
        Ok(())
    }
}

/// Put every finished picture on screen; returns how many there were.
fn show(codec: &MediaCodec) -> Result<u32, String> {
    let mut shown = 0;
    loop {
        match codec.dequeue_output_buffer(Duration::ZERO).map_err(|e| e.to_string())? {
            DequeuedOutputBufferInfoResult::Buffer(buffer) => {
                codec.release_output_buffer(buffer, true).map_err(|e| e.to_string())?;
                shown += 1;
            }
            DequeuedOutputBufferInfoResult::TryAgainLater => return Ok(shown),
            _ => {}
        }
    }
}
