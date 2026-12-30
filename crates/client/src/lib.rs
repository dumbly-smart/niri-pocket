//! Finding, pairing with and talking to niri-pocket hosts.

mod book;
mod discover;

use std::{net::SocketAddr, sync::Arc, time::Duration};

use niri_pocket_proto::{
    frame::{FrameError, VideoFrame, read_message, read_video, write_message},
    identity::{Fingerprint, Identity},
    message::{ClientMsg, Hello, HelloReply, HostMsg, PairConfirm, PairReply},
    pairing::{AppSide, normalize_code},
};
use quinn::{Connection, Endpoint, RecvStream, SendStream, crypto::rustls::QuicClientConfig};
use tokio::{sync::mpsc, task::JoinSet, time::timeout};

pub use book::{Host, HostBook};
pub use discover::{Found, discover};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const REPLY_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("could not reach the desktop")]
    Unreachable,
    #[error("this phone is no longer paired with that desktop")]
    NotPaired,
    #[error("run `niri-pocket pair` on the desktop first")]
    NotPairing,
    #[error("that code is not right")]
    WrongCode,
    #[error("the desktop did not answer in time")]
    Timeout,
    #[error("unexpected answer from the desktop: {0}")]
    Protocol(#[from] FrameError),
    #[error("network error: {0}")]
    Network(String),
}

fn network(e: impl std::fmt::Display) -> ClientError {
    ClientError::Network(e.to_string())
}

struct Link {
    // Dropping the endpoint would tear the connection down.
    endpoint: Endpoint,
    connection: Connection,
    send: SendStream,
    recv: RecvStream,
    address: SocketAddr,
}

/// Dial every address at once and keep the first that completes the handshake.
async fn dial(
    identity: &Identity,
    pin: Option<Fingerprint>,
    addresses: &[SocketAddr],
) -> Result<Link, ClientError> {
    let tls = identity.client_tls(pin).map_err(network)?;
    let mut config =
        quinn::ClientConfig::new(Arc::new(QuicClientConfig::try_from(tls).map_err(network)?));
    let mut transport = quinn::TransportConfig::default();
    transport.keep_alive_interval(Some(Duration::from_secs(2)));
    transport.max_idle_timeout(Some(Duration::from_secs(10).try_into().expect("in range")));
    config.transport_config(Arc::new(transport));

    let mut attempts = JoinSet::new();
    for &address in addresses {
        let config = config.clone();
        attempts.spawn(async move {
            let local: SocketAddr =
                if address.is_ipv4() { ([0, 0, 0, 0], 0).into() } else { ([0u16; 8], 0).into() };
            let mut endpoint = Endpoint::client(local).map_err(network)?;
            endpoint.set_default_client_config(config);
            let connecting = endpoint.connect(address, "niri-pocket").map_err(network)?;
            let connection = timeout(CONNECT_TIMEOUT, connecting)
                .await
                .map_err(|_| ClientError::Unreachable)?
                .map_err(network)?;
            Ok::<_, ClientError>((endpoint, connection, address))
        });
    }
    while let Some(done) = attempts.join_next().await {
        match done {
            Ok(Ok((endpoint, connection, address))) => {
                let (send, recv) = connection.open_bi().await.map_err(network)?;
                return Ok(Link { endpoint, connection, send, recv, address });
            }
            Ok(Err(e)) => log::info!("dial failed: {e}"),
            Err(e) => log::warn!("dial task failed: {e}"),
        }
    }
    Err(ClientError::Unreachable)
}

async fn reply<T: serde::de::DeserializeOwned>(recv: &mut RecvStream) -> Result<T, ClientError> {
    Ok(timeout(REPLY_TIMEOUT, read_message(recv)).await.map_err(|_| ClientError::Timeout)??)
}

/// Pair using the code shown by `niri-pocket pair`.
pub async fn pair(
    identity: &Identity,
    addresses: &[SocketAddr],
    code: &str,
    device_name: &str,
) -> Result<Host, ClientError> {
    let mut link = dial(identity, None, addresses).await?;
    let fingerprint = peer(&link.connection).ok_or_else(|| network("no host certificate"))?;
    let (side, spake) = AppSide::start(&normalize_code(code), identity.fingerprint(), fingerprint);
    write_message(&mut link.send, &Hello::Pair { device_name: device_name.into(), spake }).await?;

    let (spake, confirm) = match reply(&mut link.recv).await? {
        PairReply::Challenge { spake, confirm } => (spake, confirm),
        PairReply::NotPairing => return Err(ClientError::NotPairing),
        _ => return Err(ClientError::WrongCode),
    };
    let keys = side.finish(&spake).map_err(|_| ClientError::WrongCode)?;
    // Checked before we answer: a relay must not learn our confirmation.
    keys.check_host(&confirm).map_err(|_| ClientError::WrongCode)?;
    write_message(&mut link.send, &PairConfirm { confirm: keys.for_host() }).await?;
    match reply(&mut link.recv).await? {
        PairReply::Accepted { host_name } => {
            link.connection.close(0u32.into(), b"paired");
            link.endpoint.wait_idle().await;
            Ok(Host { fingerprint, name: host_name, addresses: vec![link.address] })
        }
        _ => Err(ClientError::WrongCode),
    }
}

pub fn peer(connection: &Connection) -> Option<Fingerprint> {
    use niri_pocket_proto::identity::CertificateDer;
    let certs = connection.peer_identity()?.downcast::<Vec<CertificateDer<'static>>>().ok()?;
    certs.first().map(Fingerprint::of)
}

#[derive(Debug)]
pub enum Event {
    Message(HostMsg),
    /// A new video stream begins; any decoder state must be discarded.
    VideoReset,
    Video(VideoFrame),
    Closed(String),
}

/// A live connection. Dropping it disconnects.
pub struct Session {
    pub host_name: String,
    pub address: SocketAddr,
    outbox: mpsc::UnboundedSender<ClientMsg>,
    connection: Connection,
    _endpoint: Endpoint,
}

impl Session {
    /// Connect to a paired host. `on_event` runs on the network runtime and must not block.
    pub async fn connect(
        identity: &Identity,
        host: &Host,
        on_event: impl Fn(Event) + Send + Sync + 'static,
    ) -> Result<Self, ClientError> {
        let Link { endpoint, connection, mut send, mut recv, address } =
            dial(identity, Some(host.fingerprint), &host.addresses).await?;
        write_message(&mut send, &Hello::Session).await?;
        let host_name = match reply(&mut recv).await? {
            HelloReply::Welcome { host_name } => host_name,
            HelloReply::NotPaired => return Err(ClientError::NotPaired),
        };
        let on_event = Arc::new(on_event);

        let (outbox, mut queue) = mpsc::unbounded_channel::<ClientMsg>();
        tokio::spawn(async move {
            // Input must overtake anything else on the connection.
            let _ = send.set_priority(1);
            while let Some(message) = queue.recv().await {
                if let Err(e) = write_message(&mut send, &message).await {
                    log::info!("control stream closed: {e}");
                    break;
                }
            }
        });

        let (events, link) = (on_event.clone(), connection.clone());
        tokio::spawn(async move {
            loop {
                match read_message::<HostMsg>(&mut recv).await {
                    Ok(message) => events(Event::Message(message)),
                    Err(e) => {
                        let why = link.close_reason().map_or(e.to_string(), |r| r.to_string());
                        link.close(0u32.into(), b"");
                        return events(Event::Closed(why));
                    }
                }
            }
        });

        let (link, acks) = (connection.clone(), outbox.clone());
        tokio::spawn(async move {
            // One stream at a time: the host finishes the old one before opening the next.
            while let Ok(mut stream) = link.accept_uni().await {
                on_event(Event::VideoReset);
                while let Ok(frame) = read_video(&mut stream).await {
                    let _ = acks.send(ClientMsg::VideoAck(frame.seq));
                    on_event(Event::Video(frame));
                }
            }
        });

        Ok(Self { host_name, address, outbox, connection, _endpoint: endpoint })
    }

    pub fn send(&self, message: ClientMsg) {
        let _ = self.outbox.send(message);
    }

    pub fn round_trip(&self) -> Duration {
        self.connection.rtt()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.connection.close(0u32.into(), b"bye");
    }
}
