use std::{collections::HashMap, net::SocketAddr, time::Duration};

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

/// Broadcast a probe and collect the hosts that answer within `wait`.
///
/// `extra` are addresses to ask directly, for hosts a broadcast cannot reach
/// (another subnet, Tailscale).
pub async fn discover(wait: Duration, extra: &[SocketAddr]) -> std::io::Result<Vec<Found>> {
    let socket = UdpSocket::bind("0.0.0.0:0").await?;
    socket.set_broadcast(true)?;
    let mut targets: Vec<SocketAddr> = vec![([255, 255, 255, 255], DISCOVERY_PORT).into()];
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
                log::debug!("probe to {target}: {e}");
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
