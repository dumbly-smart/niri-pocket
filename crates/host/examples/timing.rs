//! Time screen capture on its own: `cargo run --release --example timing -- eDP-1`

use std::time::{Duration, Instant};

fn main() -> anyhow::Result<()> {
    let output = std::env::args().nth(1).expect("OUTPUT");
    let mut capture = niri_pocket::capture::Capture::open(&output)?;
    let mut times = Vec::new();
    // Every new capture object copies at once instead of waiting for a change.
    for _ in 0..40 {
        capture.force_next();
        let start = Instant::now();
        capture.next(Duration::from_secs(1))?;
        times.push(start.elapsed().as_secs_f64() * 1e3);
        std::thread::sleep(Duration::from_millis(15));
    }
    times.sort_by(f64::total_cmp);
    println!("capture ms: median {:.1}, worst {:.1}", times[times.len() / 2], times[39]);
    Ok(())
}
