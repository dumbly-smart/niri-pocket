//! One connected, already authenticated phone.

use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result};
use niri_pocket_proto::{
    frame::{read_message, write_message, write_video},
    message::{ClientMsg, Desktop, HostMsg, VideoRequest},
};
use quinn::{Connection, RecvStream, SendStream};
use tokio::{
    sync::{mpsc, watch},
    task::JoinHandle,
};

use crate::{
    apps,
    input::{self, Input},
    niri::Niri,
    shortcuts,
    store::Config,
    system,
    video::{Video, VideoEvent},
};

struct Session {
    connection: Connection,
    config: Arc<Config>,
    out: mpsc::UnboundedSender<HostMsg>,
    desktop: watch::Receiver<Desktop>,
    input: Option<std::sync::mpsc::Sender<Input>>,
    video: Option<(Video, JoinHandle<()>)>,
}

pub async fn run(
    connection: Connection,
    mut send: SendStream,
    mut recv: RecvStream,
    config: Arc<Config>,
) -> Result<()> {
    let (out, mut queue) = mpsc::unbounded_channel::<HostMsg>();
    let _ = send.set_priority(1);
    let writer = tokio::spawn(async move {
        while let Some(message) = queue.recv().await {
            if write_message(&mut send, &message).await.is_err() {
                break;
            }
        }
    });

    let (state, desktop) = watch::channel(Desktop::default());
    let watcher = tokio::spawn(follow_niri(state, out.clone()));
    let forwarder = tokio::spawn(forward_desktop(desktop.clone(), out.clone()));

    let input = input::start(config.uinput).map_err(|e| {
        let _ = out.send(HostMsg::Error(format!("Input does not work: {e:#}")));
    });
    let mut session = Session { connection, config, out, desktop, input: input.ok(), video: None };
    let ended = loop {
        match read_message::<ClientMsg>(&mut recv).await {
            Ok(message) => session.handle(message).await,
            Err(e) => break e,
        }
    };
    log::debug!("session ended: {ended}");
    session.stop_video().await;
    watcher.abort();
    forwarder.abort();
    writer.abort();
    Ok(())
}

/// Follow niri, and find it again if the user logs out and back in.
async fn follow_niri(state: watch::Sender<Desktop>, out: mpsc::UnboundedSender<HostMsg>) {
    let mut reported = false;
    loop {
        let result = match Niri::find() {
            Ok(niri) => niri.watch(state.clone()).await,
            Err(e) => Err(e),
        };
        match result {
            Ok(()) => return,
            Err(e) if !reported => {
                reported = true;
                let _ = out.send(HostMsg::Error(format!("{e:#}")));
            }
            Err(_) => {}
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

async fn forward_desktop(
    mut desktop: watch::Receiver<Desktop>,
    out: mpsc::UnboundedSender<HostMsg>,
) {
    while desktop.changed().await.is_ok() {
        let now = desktop.borrow_and_update().clone();
        if out.send(HostMsg::Desktop(now)).is_err() {
            return;
        }
    }
}

impl Session {
    async fn handle(&mut self, message: ClientMsg) {
        let result = match message {
            ClientMsg::StartVideo(request) => self.start_video(request).await,
            ClientMsg::StopVideo => {
                self.stop_video().await;
                Ok(())
            }
            ClientMsg::VideoAck(seq) => {
                if let Some((video, _)) = &self.video {
                    video.ack(seq);
                }
                Ok(())
            }
            ClientMsg::PointerMotion { dx, dy } => self.input(Input::Motion { dx, dy }),
            ClientMsg::PointerPosition { x, y } => self.input(Input::Position { x, y }),
            ClientMsg::PointerButton { button, pressed } => {
                self.input(Input::Button { button, pressed })
            }
            ClientMsg::Scroll { dx, dy } => self.input(Input::Scroll { dx, dy }),
            ClientMsg::Key { code, pressed } => self.input(Input::Key { code, pressed }),
            ClientMsg::Text(text) => self.input(Input::Text(text)),
            // These may take a while and must not hold up input.
            ClientMsg::Niri(action) => {
                self.background(async move { Niri::find()?.action(&action).await })
            }
            ClientMsg::System(action) => {
                let config = self.config.clone();
                self.background(
                    async move { system::perform(action, &Niri::find()?, &config).await },
                )
            }
            ClientMsg::ListApps => {
                let out = self.out.clone();
                self.background(async move {
                    let entries = tokio::task::spawn_blocking(apps::list).await?;
                    let _ = out.send(HostMsg::Apps(entries.into_iter().map(|e| e.app).collect()));
                    Ok(())
                })
            }
            ClientMsg::LaunchApp(id) => self.background(async move {
                let entries = tokio::task::spawn_blocking(apps::list).await?;
                let entry = entries.into_iter().find(|e| e.app.id == id);
                let entry = entry.context("that app is no longer installed")?;
                Niri::find()?.spawn(&entry.command).await
            }),
            ClientMsg::ListShortcuts => {
                let out = self.out.clone();
                self.background(async move {
                    let binds = tokio::task::spawn_blocking(shortcuts::list).await??;
                    let binds = binds.into_iter().map(|b| b.shortcut).collect();
                    let _ = out.send(HostMsg::Shortcuts(binds));
                    Ok(())
                })
            }
            ClientMsg::RunShortcut(keys) => self.background(async move {
                let binds = tokio::task::spawn_blocking(shortcuts::list).await??;
                let bind = binds.into_iter().find(|b| b.shortcut.keys == keys);
                bind.context("that shortcut is no longer configured")?.run().await
            }),
            ClientMsg::GetClipboard => {
                let out = self.out.clone();
                self.background(async move {
                    let text = tokio::task::spawn_blocking(read_clipboard).await??;
                    let _ = out.send(HostMsg::Clipboard(text));
                    Ok(())
                })
            }
            ClientMsg::SetClipboard(text) => self.background(async move {
                use wl_clipboard_rs::copy::{MimeType, Options, Source};
                let source = Source::Bytes(text.into_bytes().into());
                tokio::task::spawn_blocking(|| Options::new().copy(source, MimeType::Text))
                    .await??;
                Ok(())
            }),
        };
        if let Err(e) = result {
            let _ = self.out.send(HostMsg::Error(format!("{e:#}")));
        }
    }

    fn background(&self, work: impl Future<Output = Result<()>> + Send + 'static) -> Result<()> {
        let out = self.out.clone();
        tokio::spawn(async move {
            if let Err(e) = work.await {
                let _ = out.send(HostMsg::Error(format!("{e:#}")));
            }
        });
        Ok(())
    }

    fn input(&self, input: Input) -> Result<()> {
        // The missing-input case was already reported when the session began.
        if let Some(devices) = &self.input {
            devices.send(input).context("input stopped working")?;
        }
        Ok(())
    }

    fn focused_output(&self) -> Option<String> {
        let desktop = self.desktop.borrow();
        let focused = desktop.workspaces.iter().find(|w| w.focused);
        focused
            .and_then(|w| w.output.clone())
            .or_else(|| desktop.outputs.first().map(|o| o.name.clone()))
    }

    async fn start_video(&mut self, request: VideoRequest) -> Result<()> {
        self.stop_video().await;
        // Right after connecting, niri's first answer may still be on its way.
        let known = self.desktop.wait_for(|d| !d.outputs.is_empty());
        let _ = tokio::time::timeout(Duration::from_secs(3), known).await.map(|r| r.map(drop));
        let output = request
            .output
            .clone()
            .or_else(|| self.focused_output())
            .context("no output to show")?;
        self.input(Input::Output(output.clone()))?;

        let (events, mut frames) = mpsc::unbounded_channel();
        let video = Video::start(output.clone(), request, events)?;
        let (connection, out) = (self.connection.clone(), self.out.clone());
        let writer = tokio::spawn(async move {
            let Ok(mut stream) = connection.open_uni().await else { return };
            while let Some(event) = frames.recv().await {
                match event {
                    VideoEvent::Started { width, height } => {
                        let output = output.clone();
                        let _ = out.send(HostMsg::VideoStarted { output, width, height });
                    }
                    VideoEvent::Frame(frame) => {
                        if write_video(&mut stream, &frame).await.is_err() {
                            break;
                        }
                    }
                    VideoEvent::Failed(reason) => {
                        let _ = out.send(HostMsg::VideoStopped { reason });
                        break;
                    }
                }
            }
            let _ = stream.finish();
        });
        self.video = Some((video, writer));
        Ok(())
    }

    async fn stop_video(&mut self) {
        if let Some((video, writer)) = self.video.take() {
            // Dropping joins the capture thread, which can take one frame.
            let _ = tokio::task::spawn_blocking(move || drop(video)).await;
            // Unsent frames of the old stream are worthless.
            writer.abort();
            let _ = writer.await;
        }
    }
}

fn read_clipboard() -> Result<String> {
    use std::io::Read;
    use wl_clipboard_rs::paste::{ClipboardType, Error, MimeType, Seat, get_contents};
    const LIMIT: u64 = 512 * 1024;
    match get_contents(ClipboardType::Regular, Seat::Unspecified, MimeType::Text) {
        Ok((pipe, _)) => {
            let mut bytes = Vec::new();
            pipe.take(LIMIT).read_to_end(&mut bytes)?;
            Ok(String::from_utf8_lossy(&bytes).into_owned())
        }
        Err(Error::ClipboardEmpty | Error::NoMimeType | Error::NoSeats) => Ok(String::new()),
        Err(e) => Err(e.into()),
    }
}
