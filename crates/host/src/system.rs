//! Volume, media, brightness, lock and suspend, through the usual tools.

use anyhow::{Context, Result, bail};
use niri_pocket_proto::message::SystemAction;
use tokio::process::Command;

use crate::{niri::Niri, store::Config};

pub fn in_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|d| d.join(program).is_file()))
}

async fn run(command: &[&str]) -> Result<()> {
    let (program, args) = command.split_first().context("empty command")?;
    if !in_path(program) {
        bail!("{program} is not installed on this desktop");
    }
    let output = Command::new(program).args(args).output().await?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("{program}: {}", stderr.lines().next().unwrap_or("failed"));
    }
    Ok(())
}

pub async fn perform(action: SystemAction, niri: &Niri, config: &Config) -> Result<()> {
    const SINK: &str = "@DEFAULT_AUDIO_SINK@";
    match action {
        SystemAction::VolumeUp => run(&["wpctl", "set-volume", "-l", "1", SINK, "5%+"]).await,
        SystemAction::VolumeDown => run(&["wpctl", "set-volume", SINK, "5%-"]).await,
        SystemAction::ToggleMute => run(&["wpctl", "set-mute", SINK, "toggle"]).await,
        SystemAction::PlayPause => run(&["playerctl", "play-pause"]).await,
        SystemAction::NextTrack => run(&["playerctl", "next"]).await,
        SystemAction::PreviousTrack => run(&["playerctl", "previous"]).await,
        SystemAction::BrightnessUp => run(&["brightnessctl", "-e4", "-n2", "set", "5%+"]).await,
        SystemAction::BrightnessDown => run(&["brightnessctl", "-e4", "-n2", "set", "5%-"]).await,
        SystemAction::Suspend => run(&["systemctl", "suspend"]).await,
        SystemAction::Lock => {
            // The locker must outlive this daemon, or stopping it would unlock the session.
            let locker = config.lock.clone().or_else(|| {
                ["hyprlock", "swaylock", "gtklock"]
                    .into_iter()
                    .find(|l| in_path(l))
                    .map(|l| vec![l.to_string()])
            });
            match locker {
                Some(command) => niri.spawn(&command).await,
                None => run(&["loginctl", "lock-session"]).await,
            }
        }
    }
}
