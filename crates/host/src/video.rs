//! Turning captured pictures into a low-latency H.264 stream.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use gst::prelude::*;
use gstreamer as gst;
use gstreamer_app::{AppSink, AppSinkCallbacks, AppSrc};
use niri_pocket_proto::{frame::VideoFrame, message::VideoRequest};
use tokio::sync::mpsc::UnboundedSender;

use crate::capture::{Capture, Layout, Pixels};

/// Frames captured but not yet acknowledged by the app. Beyond this the capture
/// waits, so a slow network lowers the frame rate instead of adding delay.
const MAX_IN_FLIGHT: u32 = 5;
/// Repeats of an unchanged picture, letting the encoder sharpen what it sent in a hurry.
const REFINEMENTS: u32 = 3;
const IDLE_WAIT: Duration = Duration::from_millis(120);

/// Encoders to try, best first, with settings for no added delay. `{kbps}`, `{bps}`
/// and `{gop}` are filled in. Streams run on a reliable channel, so keyframes are only
/// needed at the start.
const ENCODERS: &[(&str, &str, &str)] = &[
    (
        "vah264enc",
        "NV12",
        "rate-control=cbr bitrate={kbps} key-int-max={gop} b-frames=0 ref-frames=1 target-usage=6",
    ),
    (
        "vah264lpenc",
        "NV12",
        "rate-control=cbr bitrate={kbps} key-int-max={gop} ref-frames=1 target-usage=6",
    ),
    (
        "nvh264enc",
        "NV12",
        "rc-mode=cbr bitrate={kbps} gop-size={gop} bframes=0 rc-lookahead=0 zerolatency=true preset=p3 tune=ultra-low-latency",
    ),
    ("x264enc", "I420", "tune=zerolatency speed-preset=ultrafast bitrate={kbps} key-int-max={gop}"),
    (
        "openh264enc",
        "I420",
        "usage-type=screen complexity=low rate-control=bitrate bitrate={bps} gop-size={gop} multi-thread=4",
    ),
];

#[derive(Debug)]
pub enum VideoEvent {
    Started { width: u32, height: u32 },
    Frame(VideoFrame),
    Failed(String),
}

/// A running stream. Dropping it stops the capture.
pub struct Video {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    pushed: AtomicU32,
    acked: AtomicU32,
}

impl Video {
    pub fn start(
        output: String,
        request: VideoRequest,
        events: UnboundedSender<VideoEvent>,
    ) -> Result<Self> {
        let shared = Arc::new(Shared::default());
        let inner = shared.clone();
        let thread = std::thread::Builder::new().name("video".into()).spawn(move || {
            if let Err(e) = run(&output, &request, &inner, &events) {
                log::warn!("video stopped: {e:#}");
                let _ = events.send(VideoEvent::Failed(format!("{e:#}")));
            }
        })?;
        Ok(Self { shared, thread: Some(thread) })
    }

    pub fn ack(&self, seq: u32) {
        self.shared.acked.fetch_max(seq, Ordering::Relaxed);
        if let Some(thread) = &self.thread {
            thread.thread().unpark();
        }
    }
}

impl Drop for Video {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            let _ = thread.join();
        }
    }
}

fn run(
    output: &str,
    request: &VideoRequest,
    shared: &Arc<Shared>,
    events: &UnboundedSender<VideoEvent>,
) -> Result<()> {
    let fps = request.fps.clamp(5, 120);
    let interval = Duration::from_secs(1) / fps;
    let mut capture = Capture::open(output)?;
    let mut encoder: Option<Encoder> = None;
    let mut refinements = 0;
    let mut last_push = Instant::now() - interval;

    while !shared.stop.load(Ordering::Relaxed) {
        let in_flight =
            shared.pushed.load(Ordering::Relaxed) - shared.acked.load(Ordering::Relaxed);
        if in_flight >= MAX_IN_FLIGHT {
            std::thread::park_timeout(Duration::from_millis(100));
            continue;
        }
        let since = last_push.elapsed();
        if since < interval {
            std::thread::sleep(interval - since);
        }

        let changed = capture.next(IDLE_WAIT)?.is_some();
        if changed {
            refinements = 0;
        } else if refinements < REFINEMENTS {
            refinements += 1;
        } else {
            continue;
        }
        let Some((layout, pixels)) = capture.last() else { continue };

        // The output changed mode or scale: the stream has to start over.
        if encoder.as_ref().is_some_and(|e| e.layout != layout) {
            bail!("the output changed size");
        }
        let encoder = match &mut encoder {
            Some(e) => e,
            None => {
                let (width, height) = fit(&layout, request);
                let made = Encoder::new(layout, (width, height), fps, request, events)?;
                let _ = events.send(VideoEvent::Started { width, height });
                encoder.insert(made)
            }
        };
        last_push = Instant::now();
        encoder.push(pixels)?;
        shared.pushed.fetch_add(1, Ordering::Relaxed);
    }
    Ok(())
}

/// Largest even size with the source's shape inside the requested box, never upscaled.
fn fit(source: &Layout, request: &VideoRequest) -> (u32, u32) {
    let (w, h) = (source.width as f64, source.height as f64);
    let scale = (request.max_width as f64 / w).min(request.max_height as f64 / h).min(1.0);
    let even = |v: f64| ((v * scale / 2.0).round() as u32 * 2).max(64);
    (even(w), even(h))
}

struct Encoder {
    pipeline: gst::Pipeline,
    source: AppSrc,
    layout: Layout,
    started: Instant,
}

impl Encoder {
    fn new(
        layout: Layout,
        size: (u32, u32),
        fps: u32,
        request: &VideoRequest,
        events: &UnboundedSender<VideoEvent>,
    ) -> Result<Self> {
        gst::init()?;
        let mut problems = Vec::new();
        for (name, format, settings) in ENCODERS {
            if gst::ElementFactory::find(name).is_none() {
                continue;
            }
            match Self::with(name, format, settings, layout, size, fps, request, events) {
                Ok(encoder) => {
                    log::info!("streaming {}x{} at up to {fps} fps with {name}", size.0, size.1);
                    return Ok(encoder);
                }
                Err(e) => problems.push(format!("{name}: {e:#}")),
            }
        }
        if problems.is_empty() {
            bail!("no H.264 encoder found; install gst-plugins-bad or gst-plugin-va");
        }
        bail!("no H.264 encoder works here ({})", problems.join("; "))
    }

    #[allow(clippy::too_many_arguments)]
    fn with(
        name: &str,
        format: &str,
        settings: &str,
        layout: Layout,
        (width, height): (u32, u32),
        fps: u32,
        request: &VideoRequest,
        events: &UnboundedSender<VideoEvent>,
    ) -> Result<Self> {
        let kbps = request.bitrate_kbps.clamp(500, 80_000);
        let settings = settings
            .replace("{kbps}", &kbps.to_string())
            .replace("{bps}", &(kbps * 1000).to_string())
            .replace("{gop}", &(fps * 600).to_string());
        let pixels = match layout.pixels {
            Pixels::Bgrx => "BGRx",
            Pixels::Rgbx => "RGBx",
        };
        let pipeline = gst::parse::launch(&format!(
            "appsrc name=source is-live=true format=time max-buffers=2 \
               caps=video/x-raw,format={pixels},width={},height={},framerate={fps}/1 \
             ! videoconvertscale n-threads=4 \
             ! video/x-raw,format={format},width={width},height={height},colorimetry=bt709 \
             ! {name} {settings} \
             ! h264parse config-interval=-1 \
             ! video/x-h264,stream-format=byte-stream,alignment=au \
             ! appsink name=sink sync=false",
            layout.width, layout.height
        ))?
        .downcast::<gst::Pipeline>()
        .expect("a multi-element launch line is a pipeline");
        let source = pipeline.by_name("source").and_downcast::<AppSrc>().expect("named above");
        let sink = pipeline.by_name("sink").and_downcast::<AppSink>().expect("named above");

        let events = events.clone();
        let mut seq = 0;
        sink.set_callbacks(
            AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let buffer = sample.buffer().ok_or(gst::FlowError::Error)?;
                    let data = buffer.map_readable().map_err(|_| gst::FlowError::Error)?.to_vec();
                    seq += 1;
                    let keyframe = !buffer.flags().contains(gst::BufferFlags::DELTA_UNIT);
                    events
                        .send(VideoEvent::Frame(VideoFrame {
                            seq,
                            keyframe,
                            width: width as u16,
                            height: height as u16,
                            data,
                        }))
                        .map_err(|_| gst::FlowError::Eos)?;
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );

        let encoder = Self { pipeline, source, layout, started: Instant::now() };
        // Opening the hardware happens here, so a missing driver moves on to the next encoder.
        encoder.pipeline.set_state(gst::State::Paused).context("does not start")?;
        encoder.pipeline.set_state(gst::State::Playing).context("does not start")?;
        Ok(encoder)
    }

    fn push(&mut self, pixels: &[u8]) -> Result<()> {
        let row = self.layout.width as usize * 4;
        let stride = self.layout.stride as usize;
        let mut buffer = if stride == row {
            gst::Buffer::from_slice(pixels.to_vec())
        } else {
            let packed: Vec<u8> = pixels.chunks(stride).flat_map(|r| &r[..row]).copied().collect();
            gst::Buffer::from_slice(packed)
        };
        let pts = gst::ClockTime::from_nseconds(self.started.elapsed().as_nanos() as u64);
        buffer.get_mut().expect("just created").set_pts(pts);
        if self.source.push_buffer(buffer).is_err() {
            bail!("the encoder failed{}", self.error());
        }
        let error = self.error();
        if !error.is_empty() {
            bail!("the encoder failed{error}");
        }
        Ok(())
    }

    fn error(&self) -> String {
        let bus = self.pipeline.bus().expect("pipelines have a bus");
        match bus.pop_filtered(&[gst::MessageType::Error]).as_ref().map(|m| m.view()) {
            Some(gst::MessageView::Error(e)) => format!(": {}", e.error()),
            _ => String::new(),
        }
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(max_width: u32, max_height: u32) -> VideoRequest {
        VideoRequest { output: None, max_width, max_height, fps: 60, bitrate_kbps: 4000 }
    }

    fn layout(width: u32, height: u32) -> Layout {
        Layout { pixels: Pixels::Bgrx, width, height, stride: width * 4 }
    }

    #[test]
    fn fitting_keeps_shape_and_never_upscales() {
        assert_eq!(fit(&layout(2560, 1600), &request(1920, 1200)), (1920, 1200));
        assert_eq!(fit(&layout(3440, 1440), &request(1920, 1200)), (1920, 804));
        assert_eq!(fit(&layout(1280, 720), &request(1920, 1200)), (1280, 720));
    }

    /// Uses whichever encoder this machine has, so it covers the real settings string.
    #[test]
    fn every_pushed_picture_comes_out_at_once() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let layout = layout(640, 400);
        let mut encoder =
            Encoder::new(layout, (320, 200), 60, &request(320, 200), &tx).expect("an encoder");
        for i in 0..10u8 {
            encoder.push(&vec![i * 20; 640 * 400 * 4]).unwrap();
            let until = Instant::now() + Duration::from_secs(5);
            let frame = loop {
                match rx.try_recv() {
                    Ok(VideoEvent::Frame(f)) => break f,
                    _ if Instant::now() > until => panic!("frame {i} is stuck in the encoder"),
                    _ => std::thread::sleep(Duration::from_millis(1)),
                }
            };
            assert_eq!(frame.seq, i as u32 + 1);
            assert_eq!(frame.keyframe, i == 0);
            assert!(frame.data.starts_with(&[0, 0, 0, 1]) || frame.data.starts_with(&[0, 0, 1]));
        }
    }
}
