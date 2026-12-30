//! Tap one key through the kernel keyboard: `shortcut 115` is volume up.

use std::time::Duration;

use niri_pocket::input::{Input, start};

fn main() -> anyhow::Result<()> {
    env_logger::init();
    let code = std::env::args().nth(1).expect("KEY CODE").parse()?;
    let devices = start(true)?;
    // The compositor needs a moment to notice a new keyboard.
    std::thread::sleep(Duration::from_millis(700));
    devices.send(Input::Key { code, pressed: true })?;
    devices.send(Input::Key { code, pressed: false })?;
    std::thread::sleep(Duration::from_millis(300));
    Ok(())
}
