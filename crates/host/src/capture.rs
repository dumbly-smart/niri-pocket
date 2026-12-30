//! Screen capture over `wlr-screencopy`, into shared memory.
//!
//! The compositor's PipeWire cast would avoid a copy, but it only offers GPU
//! buffers, and importing those fails on many hybrid-GPU laptops. Shared memory
//! works everywhere, and `copy_with_damage` means an idle screen costs nothing.

use std::{
    os::fd::AsFd,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail};
use memmap2::MmapMut;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, WEnum, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_buffer, wl_output, wl_registry, wl_shm, wl_shm_pool},
};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1::{self as frame, ZwlrScreencopyFrameV1},
    zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
};

/// GStreamer's name for the pixel layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pixels {
    Bgrx,
    Rgbx,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    pub pixels: Pixels,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
}

#[derive(Default)]
struct State {
    outputs: Vec<(wl_output::WlOutput, String)>,
    offered: Option<Layout>,
    offer_done: bool,
    flipped: bool,
    outcome: Option<bool>,
}

struct Shm {
    buffer: wl_buffer::WlBuffer,
    map: MmapMut,
    layout: Layout,
}

impl Drop for Shm {
    fn drop(&mut self) {
        self.buffer.destroy();
    }
}

pub struct Capture {
    connection: Connection,
    queue: EventQueue<State>,
    state: State,
    shm: wl_shm::WlShm,
    manager: ZwlrScreencopyManagerV1,
    output: wl_output::WlOutput,
    buffer: Option<Shm>,
    pending: Option<ZwlrScreencopyFrameV1>,
    captured_once: bool,
}

impl Capture {
    pub fn open(output: &str) -> Result<Self> {
        let connection = Connection::connect_to_env().context("connecting to Wayland")?;
        let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
        let qh = queue.handle();
        let shm = globals.bind(&qh, 1..=1, ())?;
        let manager = globals
            .bind(&qh, 3..=3, ())
            .context("this compositor does not support wlr-screencopy")?;
        let mut state = State::default();
        globals.contents().with_list(|list| {
            for g in list.iter().filter(|g| g.interface == "wl_output" && g.version >= 4) {
                let bound = globals.registry().bind(g.name, 4, &qh, ());
                state.outputs.push((bound, String::new()));
            }
        });
        queue.roundtrip(&mut state)?;
        let output = state
            .outputs
            .iter()
            .find(|(_, name)| name == output)
            .map(|(o, _)| o.clone())
            .ok_or_else(|| anyhow!("there is no output called {output}"))?;
        Ok(Self {
            connection,
            queue,
            state,
            shm,
            manager,
            output,
            buffer: None,
            pending: None,
            captured_once: false,
        })
    }

    /// The next changed picture, or `None` if nothing changed within `wait`.
    pub fn next(&mut self, wait: Duration) -> Result<Option<(Layout, &[u8])>> {
        let deadline = Instant::now() + wait;
        let qh = self.queue.handle();
        if self.pending.is_none() {
            self.state.offered = None;
            self.state.offer_done = false;
            self.state.outcome = None;
            let frame = self.manager.capture_output(1, &self.output, &qh, ());
            self.pending = Some(frame.clone());
            // The offer is answered at once, whatever `wait` says.
            let limit = Instant::now() + Duration::from_secs(2);
            while !self.state.offer_done && self.state.outcome.is_none() {
                if !self.dispatch(limit)? {
                    bail!("the compositor did not answer a capture request");
                }
            }
            if self.state.outcome.is_none() {
                let layout = self.state.offered.context("no usable capture format offered")?;
                if self.buffer.as_ref().is_none_or(|b| b.layout != layout) {
                    self.buffer = Some(allocate(&self.shm, layout, &qh)?);
                }
                let buffer = &self.buffer.as_ref().expect("allocated above").buffer;
                // The first copy must not wait for the screen to change.
                if self.captured_once { frame.copy_with_damage(buffer) } else { frame.copy(buffer) }
            }
        }
        while self.state.outcome.is_none() {
            if !self.dispatch(deadline)? {
                return Ok(None);
            }
        }
        if let Some(frame) = self.pending.take() {
            frame.destroy();
        }
        if self.state.outcome != Some(true) {
            bail!("the compositor could not capture this output");
        }
        self.captured_once = true;
        let flipped = std::mem::take(&mut self.state.flipped);
        let shm = self.buffer.as_mut().expect("a finished copy has a buffer");
        if flipped {
            flip_rows(&mut shm.map, shm.layout.stride as usize);
        }
        Ok(Some((shm.layout, &shm.map)))
    }

    /// Make the next capture return at once, changed or not.
    pub fn force_next(&mut self) {
        self.captured_once = false;
    }

    /// The most recent picture again.
    pub fn last(&self) -> Option<(Layout, &[u8])> {
        // While a copy is outstanding the compositor may be writing; it only does so in
        // response to damage, after which `next` returns the finished picture anyway.
        self.buffer.as_ref().filter(|_| self.captured_once).map(|b| (b.layout, &b.map[..]))
    }

    /// Handle events until `deadline`; false once it has passed.
    fn dispatch(&mut self, deadline: Instant) -> Result<bool> {
        if self.queue.dispatch_pending(&mut self.state)? > 0 {
            return Ok(true);
        }
        self.queue.flush()?;
        let Some(guard) = self.queue.prepare_read() else { return Ok(true) };
        let left = deadline.saturating_duration_since(Instant::now());
        let timeout = Timespec { tv_sec: left.as_secs() as _, tv_nsec: left.subsec_nanos() as _ };
        let backend = self.connection.backend();
        let fd = backend.poll_fd();
        let ready = poll(&mut [PollFd::new(&fd, PollFlags::IN)], Some(&timeout));
        match ready {
            Ok(0) => return Ok(false),
            Ok(_) => {
                guard.read()?;
            }
            Err(rustix::io::Errno::INTR) => return Ok(true),
            Err(e) => return Err(e.into()),
        }
        self.queue.dispatch_pending(&mut self.state)?;
        Ok(true)
    }
}

fn flip_rows(pixels: &mut [u8], stride: usize) {
    let rows = pixels.len() / stride;
    for y in 0..rows / 2 {
        let (top, bottom) = pixels.split_at_mut((rows - 1 - y) * stride);
        top[y * stride..(y + 1) * stride].swap_with_slice(&mut bottom[..stride]);
    }
}

fn allocate(shm: &wl_shm::WlShm, layout: Layout, qh: &QueueHandle<State>) -> Result<Shm> {
    let size = layout.stride as u64 * layout.height as u64;
    let bytes = i32::try_from(size).context("output too large")?;
    let fd = rustix::fs::memfd_create("niri-pocket", rustix::fs::MemfdFlags::CLOEXEC)?;
    rustix::fs::ftruncate(&fd, size)?;
    // SAFETY: the file is a private memfd shared only with the compositor, which
    // writes it only between our copy request and its `ready` event.
    let map = unsafe { MmapMut::map_mut(&std::fs::File::from(fd.try_clone()?))? };
    let pool = shm.create_pool(fd.as_fd(), bytes, qh, ());
    let format = match layout.pixels {
        Pixels::Bgrx => wl_shm::Format::Xrgb8888,
        Pixels::Rgbx => wl_shm::Format::Xbgr8888,
    };
    let (w, h, s) = (layout.width as i32, layout.height as i32, layout.stride as i32);
    let buffer = pool.create_buffer(0, w, h, s, format, qh, ());
    pool.destroy();
    Ok(Shm { buffer, map, layout })
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_output::WlOutput, ()> for State {
    fn event(
        state: &mut Self,
        output: &wl_output::WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event
            && let Some(known) = state.outputs.iter_mut().find(|(o, _)| o == output)
        {
            known.1 = name;
        }
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrScreencopyFrameV1,
        event: frame::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            frame::Event::Buffer { format: WEnum::Value(format), width, height, stride } => {
                use wl_shm::Format::{Abgr8888, Argb8888, Xbgr8888, Xrgb8888};
                let pixels = match format {
                    Xrgb8888 | Argb8888 => Pixels::Bgrx,
                    Xbgr8888 | Abgr8888 => Pixels::Rgbx,
                    other => return log::debug!("skipping capture format {other:?}"),
                };
                state.offered = Some(Layout { pixels, width, height, stride });
            }
            frame::Event::BufferDone => state.offer_done = true,
            frame::Event::Flags { flags: WEnum::Value(flags) } => {
                state.flipped = flags.contains(frame::Flags::YInvert);
            }
            frame::Event::Ready { .. } => state.outcome = Some(true),
            frame::Event::Failed => state.outcome = Some(false),
            _ => {}
        }
    }
}

delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: ignore ZwlrScreencopyManagerV1);

#[cfg(test)]
mod tests {
    #[test]
    fn flipping_reverses_rows() {
        let mut p = [1, 1, 2, 2, 3, 3];
        super::flip_rows(&mut p, 2);
        assert_eq!(p, [3, 3, 2, 2, 1, 1]);
    }
}
