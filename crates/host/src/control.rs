//! The local socket through which `niri-pocket pair` and friends reach the daemon.

use std::{path::Path, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
};

use crate::server::{PairingNews, Server, reachable_addresses};

#[derive(Debug, Serialize, Deserialize)]
pub enum Request {
    Pair,
    Devices,
    Forget(String),
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Reply {
    Code { code: String, seconds: u64, addresses: Vec<String> },
    WrongCode { attempts_left: u32 },
    Paired(String),
    Expired,
    Devices(Vec<DeviceLine>),
    Forgotten(Vec<String>),
    Error(String),
}

#[derive(Debug, Serialize, Deserialize)]
pub struct DeviceLine {
    pub name: String,
    pub fingerprint: String,
    pub connected: bool,
}

pub async fn serve(server: Arc<Server>, path: &Path) -> Result<()> {
    if UnixStream::connect(path).await.is_ok() {
        anyhow::bail!("niri-pocket is already running");
    }
    let _ = std::fs::remove_file(path);
    // XDG_RUNTIME_DIR is only accessible to this user.
    let listener = UnixListener::bind(path).with_context(|| format!("{}", path.display()))?;
    loop {
        let (stream, _) = listener.accept().await?;
        let server = server.clone();
        tokio::spawn(async move {
            if let Err(e) = answer(server, stream).await {
                log::debug!("control connection: {e:#}");
            }
        });
    }
}

async fn answer(server: Arc<Server>, stream: UnixStream) -> Result<()> {
    let mut stream = BufReader::new(stream);
    let mut line = String::new();
    stream.read_line(&mut line).await?;
    match serde_json::from_str(&line)? {
        Request::Devices => {
            let devices = server.devices().into_iter().map(|(d, connected)| DeviceLine {
                name: d.name,
                fingerprint: d.fingerprint,
                connected,
            });
            say(&mut stream, &Reply::Devices(devices.collect())).await
        }
        Request::Forget(which) => {
            let reply = match server.forget(&which) {
                Ok(names) => Reply::Forgotten(names),
                Err(e) => Reply::Error(format!("{e:#}")),
            };
            say(&mut stream, &reply).await
        }
        Request::Pair => {
            let (code, window, mut news) = server.offer_pairing();
            let addresses = reachable_addresses(server.port());
            let first = Reply::Code {
                code: code.clone(),
                seconds: window.as_secs(),
                addresses: addresses.iter().map(ToString::to_string).collect(),
            };
            say(&mut stream, &first).await?;
            let result = follow_pairing(&mut stream, &mut news, window).await;
            // Also reached when the person presses Ctrl+C: the code dies with the command.
            server.cancel_pairing(&code);
            result
        }
    }
}

async fn follow_pairing(
    stream: &mut BufReader<UnixStream>,
    news: &mut tokio::sync::mpsc::UnboundedReceiver<PairingNews>,
    window: Duration,
) -> Result<()> {
    let expiry = tokio::time::sleep(window);
    tokio::pin!(expiry);
    loop {
        let mut line = String::new();
        tokio::select! {
            () = &mut expiry => return say(stream, &Reply::Expired).await,
            read = stream.read_line(&mut line) => {
                read?;
                return Ok(());
            }
            event = news.recv() => match event {
                Some(PairingNews::Paired(name)) => return say(stream, &Reply::Paired(name)).await,
                Some(PairingNews::WrongCode { attempts_left }) => {
                    say(stream, &Reply::WrongCode { attempts_left }).await?;
                    if attempts_left == 0 {
                        return Ok(());
                    }
                }
                None => return say(stream, &Reply::Expired).await,
            },
        }
    }
}

async fn say(stream: &mut BufReader<UnixStream>, reply: &Reply) -> Result<()> {
    let mut line = serde_json::to_vec(reply)?;
    line.push(b'\n');
    Ok(stream.get_mut().write_all(&line).await?)
}

/// Send one request to the running daemon and hand each reply to `on_reply` until it
/// returns false or the daemon is done.
pub async fn ask(
    path: &Path,
    request: &Request,
    mut on_reply: impl FnMut(Reply) -> bool,
) -> Result<()> {
    let stream = UnixStream::connect(path)
        .await
        .context("niri-pocket is not running; start it with `niri-pocket serve`")?;
    let mut stream = BufReader::new(stream);
    let mut line = serde_json::to_string(request)?;
    line.push('\n');
    stream.get_mut().write_all(line.as_bytes()).await?;
    loop {
        line.clear();
        if stream.read_line(&mut line).await? == 0 || !on_reply(serde_json::from_str(&line)?) {
            return Ok(());
        }
    }
}
