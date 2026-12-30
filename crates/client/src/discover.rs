use std::{
    collections::HashMap,
    net::{Ipv4Addr, SocketAddr},
    time::Duration,
};

use niri_pocket_proto::{
    DISCOVERY_PORT,
    discovery::{Announcement, MAX_DATAGRAM, decode, probe},
    identity::Fingerprint,
};
use tokio::{net::UdpSocket, time::Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub announcement: Announcement,
    /// Where to dial, best first.
    pub addresses: Vec<SocketAddr>,
}

/// The broadcast address of every network this device is on.
///
/// 255.255.255.255 alone only covers the default route, which on a phone sharing its
/// connection over USB or as a hotspot is the mobile network, not the desktop's.
fn broadcast_addresses() -> Vec<SocketAddr> {
    let mut all: Vec<Ipv4Addr> = vec![Ipv4Addr::BROADCAST];
    match if_addrs::get_if_addrs() {
        Ok(interfaces) => {
            for interface in interfaces {
                if let if_addrs::IfAddr::V4(v4) = interface.addr
                    && !v4.ip.is_loopback()
                    && let Some(broadcast) = v4.broadcast
                    && !all.contains(&broadcast)
                {
                    all.push(broadcast);
                }
            }
        }
        Err(e) => log::warn!("could not list networks: {e}"),
    }
    all.into_iter().map(|ip| (ip, DISCOVERY_PORT).into()).collect()
}

/// Broadcast a probe and collect the hosts that answer within `wait`.
///
/// `extra` are addresses to ask directly, for hosts a broadcast cannot reach
/// (another subnet, Tailscale).
pub async fn discover(wait: Duration, extra: &[SocketAddr]) -> std::io::Result<Vec<Found>> {
    let socket = UdpSocket::bind("0.0.0.0:0").await?;
    socket.set_broadcast(true)?;
    let mut targets = broadcast_addresses();
    targets.extend(
        extra
            .iter()
            .filter(|a| a.is_ipv4())
            .map(|a| SocketAddr::new(a.ip(), a.port().saturating_add(1))),
    );

    let mut found: HashMap<Fingerprint, Found> = HashMap::new();
    let mut buf = [0; MAX_DATAGRAM];
    let end = Instant::now() + wait;
    // UDP gets lost, so ask twice.
    for round_end in [Instant::now() + wait / 3, end] {
        for target in &targets {
            if let Err(e) = socket.send_to(&probe(), target).await {
                log::info!("probe to {target}: {e}");
            }
        }
        while let Ok(received) =
            tokio::time::timeout_at(round_end, socket.recv_from(&mut buf)).await
        {
            let Ok((len, from)) = received else { continue };
            let Some(announcement) = decode(&buf[..len]) else { continue };
            let address = SocketAddr::new(from.ip(), announcement.port);
            let entry = found.entry(announcement.fingerprint).or_insert_with(|| Found {
                announcement: announcement.clone(),
                addresses: Vec::new(),
            });
            entry.announcement = announcement;
            if !entry.addresses.contains(&address) {
                entry.addresses.push(address);
            }
        }
    }
    let mut found: Vec<_> = found.into_values().collect();
    found.sort_by(|a, b| a.announcement.host_name.cmp(&b.announcement.host_name));
    Ok(found)
}
