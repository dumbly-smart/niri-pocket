//! Hosts, connections and events, independent of Android.

use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr, ToSocketAddrs},
    path::Path,
    sync::{Arc, Mutex, MutexGuard, mpsc},
    time::{Duration, Instant},
};

use niri_pocket_client::{self as client, ClientError, Host, HostBook, Session};
use niri_pocket_proto::{
    DEFAULT_PORT,
    frame::VideoFrame,
    identity::{Fingerprint, Identity, IdentityError},
    message::{ClientMsg, HostMsg},
};
use serde::{Deserialize, Serialize};
use tokio::{runtime::Runtime, task::JoinHandle};

use crate::gestures::{Phase, Touchpad};

const SEARCH_TIME: Duration = Duration::from_millis(900);
const RETRY_DELAYS: [u64; 4] = [300, 1000, 2000, 4000];

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
    /// Look for desktops on the local network.
    Discover,
    Pair {
        addresses: Vec<String>,
        code: String,
    },
    Connect {
        fingerprint: String,
    },
    Disconnect,
    Forget {
        fingerprint: String,
    },
    /// Pass a message on to the connected desktop.
    Send {
        message: ClientMsg,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct HostInfo {
    pub fingerprint: String,
    pub name: String,
    pub address: String,
    pub paired: bool,
    /// Answered the last search.
    pub online: bool,
    /// Waiting for a pairing code right now.
    pub pairing: bool,
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    /// Paired desktops first, then others nearby.
    Hosts {
        hosts: Vec<HostInfo>,
    },
    Paired {
        fingerprint: String,
        name: String,
    },
    PairFailed {
        reason: String,
    },
    Connecting,
    Connected {
        name: String,
        address: String,
    },
    /// The connection broke; `retrying` tells whether it is being restored.
    Lost {
        reason: String,
        retrying: bool,
    },
    Host {
        message: HostMsg,
    },
}

/// Receives the video stream. Called on the network runtime, so it must not block.
pub trait VideoSink: Send + Sync + 'static {
    fn reset(&self);
    fn frame(&self, frame: VideoFrame);
}

struct Shared {
    identity: Identity,
    device_name: String,
    book: Mutex<HostBook>,
    nearby: Mutex<HashMap<Fingerprint, client::Found>>,
    session: Mutex<Option<Session>>,
    video: Arc<dyn VideoSink>,
    events: mpsc::Sender<Event>,
}

pub struct Core {
    runtime: Runtime,
    shared: Arc<Shared>,
    events: Mutex<mpsc::Receiver<Event>>,
    connection: Mutex<Option<JoinHandle<()>>>,
    touchpad: Mutex<Touchpad>,
}

fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl Core {
    pub fn new(
        data_dir: &Path,
        device_name: &str,
        video: Arc<dyn VideoSink>,
    ) -> Result<Self, IdentityError> {
        let identity = Identity::load_or_create(&data_dir.join("identity"))?;
        let book = HostBook::load(&data_dir.join("hosts.json"));
        let runtime =
            tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
        let (events, receiver) = mpsc::channel();
        let shared = Arc::new(Shared {
            identity,
            device_name: device_name.into(),
            book: Mutex::new(book),
            nearby: Mutex::new(HashMap::new()),
            session: Mutex::new(None),
            video,
            events,
        });
        shared.announce_hosts();
        Ok(Self {
            runtime,
            shared,
            events: Mutex::new(receiver),
            connection: Mutex::new(None),
            touchpad: Mutex::new(Touchpad::default()),
        })
    }

    /// Wait up to `wait` for the next event.
    pub fn next_event(&self, wait: Duration) -> Option<Event> {
        lock(&self.events).recv_timeout(wait).ok()
    }

    pub fn command(&self, command: Command) {
        let shared = self.shared.clone();
        match command {
            Command::Discover => {
                self.runtime.spawn(async move { shared.search().await });
            }
            Command::Pair { addresses, code } => {
                self.runtime.spawn(async move { shared.pair(addresses, code).await });
            }
            Command::Connect { fingerprint } => {
                let Some(fingerprint) = Fingerprint::from_hex(&fingerprint) else { return };
                self.hang_up();
                let task = self.runtime.spawn(shared.stay_connected(fingerprint));
                *lock(&self.connection) = Some(task);
            }
            Command::Disconnect => self.hang_up(),
            Command::Forget { fingerprint } => {
                if let Some(fingerprint) = Fingerprint::from_hex(&fingerprint) {
                    lock(&shared.book).forget(fingerprint);
                    shared.announce_hosts();
                }
            }
            Command::Send { message } => shared.send(message),
        }
    }

    fn hang_up(&self) {
        if let Some(task) = lock(&self.connection).take() {
            task.abort();
            // Wait, so that an aborted attempt cannot install its session afterwards.
            let _ = self.runtime.block_on(task);
        }
        let _guard = self.runtime.enter();
        *lock(&self.shared.session) = None;
    }

    /// A touch on the touchpad area, in density-independent pixels.
    pub fn touch(&self, id: u64, phase: Phase, at: (f32, f32)) {
        for message in lock(&self.touchpad).touch(id, phase, at, Instant::now()) {
            self.shared.send(message);
        }
    }
}

impl Shared {
    fn emit(&self, event: Event) {
        let _ = self.events.send(event);
    }

    fn send(&self, message: ClientMsg) {
        if let Some(session) = &*lock(&self.session) {
            session.send(message);
        }
    }

    async fn search(&self) {
        let known: Vec<SocketAddr> =
            lock(&self.book).hosts().iter().flat_map(|h| h.addresses.clone()).collect();
        match client::discover(SEARCH_TIME, &known).await {
            Ok(found) => {
                *lock(&self.nearby) =
                    found.into_iter().map(|f| (f.announcement.fingerprint, f)).collect();
            }
            Err(e) => log::warn!("search failed: {e}"),
        }
        self.announce_hosts();
    }

    fn announce_hosts(&self) {
        let nearby = lock(&self.nearby);
        let book = lock(&self.book);
        let mut hosts: Vec<HostInfo> = book
            .hosts()
            .iter()
            .map(|h| {
                let found = nearby.get(&h.fingerprint);
                let address = found.map_or(&h.addresses, |f| &f.addresses).first();
                HostInfo {
                    fingerprint: h.fingerprint.to_hex(),
                    name: h.name.clone(),
                    address: address.map(ToString::to_string).unwrap_or_default(),
                    paired: true,
                    online: found.is_some(),
                    pairing: false,
                }
            })
            .collect();
        let mut others: Vec<HostInfo> = nearby
            .iter()
            .filter(|(fingerprint, _)| book.get(**fingerprint).is_none())
            .map(|(fingerprint, f)| HostInfo {
                fingerprint: fingerprint.to_hex(),
                name: f.announcement.host_name.clone(),
                address: f.addresses.first().map(ToString::to_string).unwrap_or_default(),
                paired: false,
                online: true,
                pairing: f.announcement.pairing,
            })
            .collect();
        others.sort_by(|a, b| a.name.cmp(&b.name));
        hosts.extend(others);
        self.emit(Event::Hosts { hosts });
    }

    async fn pair(&self, addresses: Vec<String>, code: String) {
        let lookup = tokio::task::spawn_blocking(move || {
            addresses.iter().flat_map(|a| parse_address(a)).collect::<Vec<_>>()
        });
        let addresses = lookup.await.unwrap_or_default();
        if addresses.is_empty() {
            let reason = "That address does not look right.".into();
            return self.emit(Event::PairFailed { reason });
        }
        match client::pair(&self.identity, &addresses, &code, &self.device_name).await {
            Ok(host) => {
                let (fingerprint, name) = (host.fingerprint.to_hex(), host.name.clone());
                lock(&self.book).remember(host);
                self.announce_hosts();
                self.emit(Event::Paired { fingerprint, name });
            }
            Err(e) => self.emit(Event::PairFailed { reason: sentence(&e) }),
        }
    }

    /// Connect, and reconnect whenever the connection breaks, until aborted.
    async fn stay_connected(self: Arc<Self>, fingerprint: Fingerprint) {
        let mut failures = 0;
        loop {
            let Some(mut host) = lock(&self.book).get(fingerprint).cloned() else { return };
            if let Some(found) = lock(&self.nearby).get(&fingerprint) {
                let known = std::mem::take(&mut host.addresses);
                host.addresses = found.addresses.clone();
                host.addresses.extend(known.into_iter().filter(|a| !found.addresses.contains(a)));
            }
            self.emit(Event::Connecting);
            let (closed, wait_closed) = tokio::sync::oneshot::channel();
            let closed = Mutex::new(Some(closed));
            let shared = self.clone();
            let connected = Session::connect(&self.identity, &host, move |event| match event {
                client::Event::Message(message) => shared.emit(Event::Host { message }),
                client::Event::VideoReset => shared.video.reset(),
                client::Event::Video(frame) => shared.video.frame(frame),
                client::Event::Closed(reason) => {
                    if let Some(closed) = lock(&closed).take() {
                        let _ = closed.send(reason);
                    }
                }
            });
            let reason = match connected.await {
                Ok(session) => {
                    failures = 0;
                    // Only an address that proved itself is worth remembering.
                    lock(&self.book).remember(Host {
                        fingerprint,
                        name: session.host_name.clone(),
                        addresses: vec![session.address],
                    });
                    let (name, address) = (session.host_name.clone(), session.address.to_string());
                    *lock(&self.session) = Some(session);
                    self.emit(Event::Connected { name, address });
                    let reason = wait_closed.await.unwrap_or_default();
                    *lock(&self.session) = None;
                    log::info!("connection lost: {reason}");
                    "The connection was lost.".to_string()
                }
                Err(e @ ClientError::NotPaired) => {
                    let reason = sentence(&e);
                    return self.emit(Event::Lost { reason, retrying: false });
                }
                Err(e) => sentence(&e),
            };
            self.emit(Event::Lost { reason, retrying: true });
            let delay = RETRY_DELAYS[failures.min(RETRY_DELAYS.len() - 1)];
            failures += 1;
            // The desktop may have a new address, so look around while waiting.
            tokio::join!(tokio::time::sleep(Duration::from_millis(delay)), self.search());
        }
    }
}

fn sentence(error: &ClientError) -> String {
    let text = error.to_string();
    let mut chars = text.chars();
    let first = chars.next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
    format!("{first}{}.", chars.as_str())
}

/// `host`, `host:port`, or an IP address with or without a port.
fn parse_address(text: &str) -> Vec<SocketAddr> {
    let text = text.trim();
    if let Ok(address) = text.parse::<SocketAddr>() {
        return vec![address];
    }
    if let Ok(ip) = text.parse::<IpAddr>() {
        return vec![(ip, DEFAULT_PORT).into()];
    }
    if text.is_empty() {
        return Vec::new();
    }
    let named = if text.contains(':') { text.into() } else { format!("{text}:{DEFAULT_PORT}") };
    named.to_socket_addrs().map(Iterator::collect).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use niri_pocket_proto::message::NiriAction;

    #[test]
    fn addresses_may_omit_the_port() {
        let one = |s| parse_address(s).first().map(ToString::to_string);
        assert_eq!(one(" 10.0.0.2 ").as_deref(), Some("10.0.0.2:47820"));
        assert_eq!(one("10.0.0.2:99").as_deref(), Some("10.0.0.2:99"));
        assert_eq!(one("::1").as_deref(), Some("[::1]:47820"));
        assert_eq!(one(""), None);
        assert_eq!(one("not an address"), None);
    }

    /// The exact JSON the Kotlin side writes.
    #[test]
    fn commands_from_kotlin_parse() {
        let parse = |s: &str| serde_json::from_str::<Command>(s).unwrap();
        let sent = |s: &str| match parse(&format!(r#"{{"type":"send","message":{s}}}"#)) {
            Command::Send { message } => message,
            other => panic!("{other:?}"),
        };
        assert!(matches!(parse(r#"{"type":"discover"}"#), Command::Discover));
        assert_eq!(sent(r#""ListApps""#), ClientMsg::ListApps);
        assert_eq!(
            sent(r#"{"Niri":{"FocusWindow":7}}"#),
            ClientMsg::Niri(NiriAction::FocusWindow(7))
        );
        assert_eq!(
            sent(r#"{"Niri":"ToggleOverview"}"#),
            ClientMsg::Niri(NiriAction::ToggleOverview)
        );
        assert_eq!(
            sent(r#"{"Key":{"code":1,"pressed":true}}"#),
            ClientMsg::Key { code: 1, pressed: true }
        );
        assert!(matches!(
            sent(
                r#"{"StartVideo":{"output":null,"max_width":1920,"max_height":1200,"fps":60,"bitrate_kbps":12000}}"#
            ),
            ClientMsg::StartVideo(_)
        ));
    }
}
