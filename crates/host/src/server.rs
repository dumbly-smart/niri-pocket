//! Accepting phones: pairing new ones and admitting known ones.

use std::{
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use niri_pocket_proto::{
    discovery::{self, Announcement},
    frame::{read_message, write_message},
    identity::{CertificateDer, Fingerprint, Identity},
    message::{Hello, HelloReply, PairConfirm, PairReply},
    pairing::{HostSide, MAX_ATTEMPTS, new_code},
};
use quinn::{
    Connection, Endpoint, Incoming, RecvStream, SendStream, crypto::rustls::QuicServerConfig,
};
use tokio::{net::UdpSocket, sync::mpsc, time::Instant};

use crate::{
    session,
    store::{Config, Device, Devices},
};

const PAIRING_WINDOW: Duration = Duration::from_secs(180);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_DEVICE_NAME: usize = 64;

/// What `niri-pocket pair` is told while it waits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairingNews {
    Paired(String),
    WrongCode { attempts_left: u32 },
}

struct Offer {
    code: String,
    expires: Instant,
    attempts: u32,
    news: mpsc::UnboundedSender<PairingNews>,
}

pub struct Server {
    endpoint: Endpoint,
    fingerprint: Fingerprint,
    config: Arc<Config>,
    devices: Mutex<Devices>,
    offer: Mutex<Option<Offer>>,
    live: Mutex<Vec<(Fingerprint, Connection)>>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl Server {
    pub fn bind(identity: &Identity, devices: Devices, config: Config) -> Result<Arc<Self>> {
        let tls = QuicServerConfig::try_from(identity.server_tls()?)?;
        let mut quic = quinn::ServerConfig::with_crypto(Arc::new(tls));
        let mut transport = quinn::TransportConfig::default();
        transport.max_idle_timeout(Some(Duration::from_secs(10).try_into()?));
        // An app only ever opens the control stream.
        transport.max_concurrent_bidi_streams(1u8.into());
        transport.max_concurrent_uni_streams(0u8.into());
        quic.transport_config(Arc::new(transport));

        // Dual-stack where IPv6 exists, plain IPv4 otherwise.
        let any6 = SocketAddr::from(([0u16; 8], config.port));
        let any4 = SocketAddr::from(([0u8; 4], config.port));
        let endpoint = Endpoint::server(quic.clone(), any6)
            .or_else(|_| Endpoint::server(quic, any4))
            .with_context(|| format!("UDP port {} is not available", config.port))?;
        Ok(Arc::new(Self {
            endpoint,
            fingerprint: identity.fingerprint(),
            config: Arc::new(config),
            devices: Mutex::new(devices),
            offer: Mutex::new(None),
            live: Mutex::new(Vec::new()),
        }))
    }

    pub fn port(&self) -> u16 {
        self.endpoint.local_addr().map_or(self.config.port, |a| a.port())
    }

    pub async fn run(self: Arc<Self>) {
        while let Some(incoming) = self.endpoint.accept().await {
            let server = self.clone();
            tokio::spawn(async move {
                let from = incoming.remote_address();
                if let Err(e) = server.greet(incoming).await {
                    log::info!("{from}: {e:#}");
                }
            });
        }
    }

    async fn greet(&self, incoming: Incoming) -> Result<()> {
        let hello = async {
            let connection = incoming.await?;
            let (send, mut recv) = connection.accept_bi().await?;
            let hello = read_message::<Hello>(&mut recv).await?;
            anyhow::Ok((connection, send, recv, hello))
        };
        let (connection, mut send, recv, hello) = tokio::time::timeout(HANDSHAKE_TIMEOUT, hello)
            .await
            .context("handshake timed out")??;
        let device = connection
            .peer_identity()
            .and_then(|id| id.downcast::<Vec<CertificateDer<'static>>>().ok())
            .and_then(|certs| certs.first().map(Fingerprint::of))
            .context("the app sent no certificate")?;

        match hello {
            Hello::Pair { device_name, spake } => {
                let pairing = self.pair(device, &device_name, &spake, &mut send, recv);
                let result =
                    tokio::time::timeout(HANDSHAKE_TIMEOUT, pairing).await.context("timed out")?;
                // Let the last reply arrive before the connection goes away.
                let _ = send.finish();
                let _ = tokio::time::timeout(Duration::from_secs(2), connection.closed()).await;
                result
            }
            Hello::Session => {
                let Some(name) = lock(&self.devices).name_of(device).map(str::to_string) else {
                    write_message(&mut send, &HelloReply::NotPaired).await?;
                    let _ = send.finish();
                    let _ = tokio::time::timeout(Duration::from_secs(2), connection.closed()).await;
                    bail!("unknown device {}", device.short());
                };
                log::info!("{name} connected from {}", connection.remote_address());
                let host_name = self.config.host_name();
                write_message(&mut send, &HelloReply::Welcome { host_name }).await?;
                lock(&self.live).push((device, connection.clone()));
                // Closes the gap where the device is removed between the check and the push.
                if lock(&self.devices).name_of(device).is_none() {
                    connection.close(1u32.into(), b"this phone was removed");
                }
                let id = connection.stable_id();
                let result = session::run(connection, send, recv, self.config.clone()).await;
                lock(&self.live).retain(|(_, c)| c.stable_id() != id);
                log::info!("{name} disconnected");
                result
            }
        }
    }

    async fn pair(
        &self,
        device: Fingerprint,
        name: &str,
        spake: &[u8],
        send: &mut SendStream,
        mut recv: RecvStream,
    ) -> Result<()> {
        // Our answer already lets the other side check its guess, so the attempt is
        // spent before anything is sent.
        let Some((code, attempts, news)) = self.spend_attempt() else {
            write_message(send, &PairReply::NotPairing).await?;
            bail!("pairing attempt while not pairing");
        };
        let wrong = || {
            let _ = news.send(PairingNews::WrongCode { attempts_left: MAX_ATTEMPTS - attempts });
        };
        let (side, answer) = HostSide::start(&code, device, self.fingerprint);
        let Ok(keys) = side.finish(spake) else {
            wrong();
            write_message(send, &PairReply::WrongCode).await?;
            bail!("malformed pairing message");
        };
        write_message(send, &PairReply::Challenge { spake: answer, confirm: keys.for_app() })
            .await?;
        // With a wrong code the app hangs up here instead of confirming.
        let confirmed = match read_message::<PairConfirm>(&mut recv).await {
            Ok(reply) => keys.check_app(&reply.confirm).is_ok(),
            Err(_) => false,
        };
        if !confirmed {
            wrong();
            let _ = write_message(send, &PairReply::WrongCode).await;
            bail!("wrong pairing code");
        }
        // One code pairs one phone, even if two confirm at the same moment.
        let mine = lock(&self.offer).take_if(|o| o.code == code).is_some();
        if !mine {
            write_message(send, &PairReply::NotPairing).await?;
            bail!("the code was already used");
        }
        let name = clean_name(name);
        lock(&self.devices).add(device, &name)?;
        log::info!("paired with {name} ({})", device.short());
        write_message(send, &PairReply::Accepted { host_name: self.config.host_name() }).await?;
        let _ = news.send(PairingNews::Paired(name));
        Ok(())
    }

    fn spend_attempt(&self) -> Option<(String, u32, mpsc::UnboundedSender<PairingNews>)> {
        let mut slot = lock(&self.offer);
        let offer = slot.as_mut()?;
        if offer.expires <= Instant::now() || offer.attempts >= MAX_ATTEMPTS {
            *slot = None;
            return None;
        }
        offer.attempts += 1;
        Some((offer.code.clone(), offer.attempts, offer.news.clone()))
    }

    /// Accept one new phone within the next few minutes. Replaces any earlier code.
    pub fn offer_pairing(&self) -> (String, Duration, mpsc::UnboundedReceiver<PairingNews>) {
        let (news, receiver) = mpsc::unbounded_channel();
        let code = new_code();
        let expires = Instant::now() + PAIRING_WINDOW;
        *lock(&self.offer) = Some(Offer { code: code.clone(), expires, attempts: 0, news });
        (code, PAIRING_WINDOW, receiver)
    }

    pub fn cancel_pairing(&self, code: &str) {
        lock(&self.offer).take_if(|o| o.code == code);
    }

    fn pairing_open(&self) -> bool {
        lock(&self.offer)
            .as_ref()
            .is_some_and(|o| o.expires > Instant::now() && o.attempts < MAX_ATTEMPTS)
    }

    pub fn devices(&self) -> Vec<(Device, bool)> {
        let live: Vec<String> = lock(&self.live).iter().map(|(f, _)| f.to_hex()).collect();
        let devices = lock(&self.devices);
        devices.list().iter().map(|d| (d.clone(), live.contains(&d.fingerprint))).collect()
    }

    /// Remove devices and cut their connections.
    pub fn forget(&self, which: &str) -> Result<Vec<String>> {
        let gone = lock(&self.devices).remove(which)?;
        for (fingerprint, connection) in lock(&self.live).iter() {
            if gone.iter().any(|d| d.fingerprint == fingerprint.to_hex()) {
                connection.close(1u32.into(), b"this phone was removed");
            }
        }
        Ok(gone.into_iter().map(|d| d.name).collect())
    }

    /// Answer discovery probes on the local network.
    pub async fn run_discovery(self: Arc<Self>, port: u16) -> Result<()> {
        let socket = UdpSocket::bind(("0.0.0.0", port)).await.context("discovery port")?;
        let mut buf = [0; discovery::MAX_DATAGRAM];
        loop {
            let Ok((len, from)) = socket.recv_from(&mut buf).await else { continue };
            if !discovery::is_probe(&buf[..len]) || !is_local(from.ip()) {
                continue;
            }
            let reply = discovery::encode(&Announcement {
                host_name: self.config.host_name(),
                port: self.port(),
                fingerprint: self.fingerprint,
                pairing: self.pairing_open(),
            });
            let _ = socket.send_to(&reply, from).await;
        }
    }

    pub fn close(&self) {
        self.endpoint.close(0u32.into(), b"the desktop stopped niri-pocket");
    }
}

/// Private, link-local and carrier-grade (Tailscale) ranges. Anyone else gets silence.
fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            ip.is_private()
                || ip.is_link_local()
                || ip.is_loopback()
                || (a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(_) => false,
    }
}

fn clean_name(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control()).take(MAX_DEVICE_NAME).collect();
    let name = name.trim();
    if name.is_empty() { "Phone".into() } else { name.into() }
}

/// Addresses a phone could reach this desktop at, likeliest first.
pub fn reachable_addresses(port: u16) -> Vec<SocketAddr> {
    const VIRTUAL: [&str; 7] = ["docker", "br-", "veth", "virbr", "vnet", "podman", "vboxnet"];
    let mut found: Vec<SocketAddr> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.is_loopback() && !VIRTUAL.iter().any(|v| i.name.starts_with(v)))
        .filter(|i| i.ip().is_ipv4() && is_local(i.ip()))
        .map(|i| SocketAddr::new(i.ip(), port))
        .collect();
    // The local network before Tailscale's 100.64/10.
    found.sort_by_key(|a| matches!(a.ip(), IpAddr::V4(ip) if ip.octets()[0] == 100));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_addresses_get_discovery_replies() {
        for ip in ["192.168.1.4", "10.0.0.1", "172.20.1.1", "100.100.1.1", "127.0.0.1"] {
            assert!(is_local(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "100.128.0.1", "172.32.0.1", "2001:db8::1"] {
            assert!(!is_local(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn device_names_are_made_printable() {
        assert_eq!(clean_name("Pixel\u{1b}[31m 10a\n"), "Pixel[31m 10a");
        assert_eq!(clean_name(" \n"), "Phone");
        assert_eq!(clean_name(&"x".repeat(500)).len(), MAX_DEVICE_NAME);
    }
}
