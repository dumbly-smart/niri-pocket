//! Connect like a phone would, without sending input, and report what arrives.
//!
//!     cargo run --example probe -- ADDRESS CODE [OUT.h264]
//!
//! The first run needs a code from `niri-pocket pair`; later ones ignore it.

use std::{
    io::Write,
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};

use niri_pocket_client::{Event, HostBook, Session, pair};
use niri_pocket_proto::{
    identity::Identity,
    message::{ClientMsg, HostMsg, VideoRequest},
};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    env_logger::init();
    let mut args = std::env::args().skip(1);
    let address = args.next().expect("ADDRESS").parse()?;
    let code = args.next().expect("CODE");
    let dir = std::env::temp_dir().join("niri-pocket-probe");
    let identity = Identity::load_or_create(&dir.join("identity"))?;
    let mut book = HostBook::load(Path::new(&dir.join("hosts.json")));
    if book.hosts().is_empty() {
        book.remember(pair(&identity, &[address], &code, "probe").await?);
    }

    let (tx, rx) = mpsc::channel();
    let started = Instant::now();
    let session = Session::connect(&identity, &book.hosts()[0], move |event| {
        let _ = tx.send((started.elapsed(), event));
    })
    .await?;
    println!("connected to {} in {:?}", session.host_name, started.elapsed());
    session.send(ClientMsg::ListApps);
    session.send(ClientMsg::StartVideo(VideoRequest {
        output: None,
        max_width: 1920,
        max_height: 1200,
        fps: 60,
        bitrate_kbps: 12_000,
    }));

    let (mut frames, mut bytes, mut last) = (0u32, 0usize, None::<Duration>);
    let mut gaps = Vec::new();
    let mut file = args.next().map(std::fs::File::create).transpose()?;
    let end = Instant::now() + Duration::from_secs(8);
    while let Ok((at, event)) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
        match event {
            Event::Video(frame) => {
                if let Some(last) = last {
                    gaps.push((at - last).as_secs_f64() * 1e3);
                }
                last = Some(at);
                (frames, bytes) = (frames + 1, bytes + frame.data.len());
                if let Some(file) = &mut file {
                    file.write_all(&frame.data)?;
                }
            }
            Event::Message(HostMsg::Desktop(d)) => {
                println!("{at:?}: {} workspaces, {} windows", d.workspaces.len(), d.windows.len());
            }
            Event::Message(HostMsg::Apps(apps)) => println!("{at:?}: {} apps", apps.len()),
            other => println!("{at:?}: {other:?}"),
        }
    }
    gaps.sort_by(f64::total_cmp);
    let median = gaps.get(gaps.len() / 2).copied().unwrap_or(0.0);
    println!(
        "{frames} frames, {} KiB, median gap {median:.1} ms, round trip {:?}",
        bytes / 1024,
        session.round_trip()
    );
    Ok(())
}
