//! The key bindings in the user's niri configuration, and running them.
//!
//! A binding is run by handing its action to `niri msg action`, whose names and
//! arguments mirror the configuration. No key is pressed, so this needs no
//! permissions and does not depend on the keyboard layout.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use kdl::{KdlDocument, KdlNode, KdlValue};
use niri_pocket_proto::message::{Shortcut, ShortcutGroup};
use tokio::process::Command;

use crate::niri::Niri;

const MAX_INCLUDE_DEPTH: u8 = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bind {
    pub shortcut: Shortcut,
    /// Arguments for `niri msg action`.
    action: Vec<String>,
}

/// Every binding, grouped, in the order the user wrote them.
pub fn list() -> Result<Vec<Bind>> {
    let path = config_path().context("no niri configuration found")?;
    let mut found = Found::default();
    read(&path, 0, &mut found)?;
    Ok(found.finish())
}

fn config_path() -> Option<PathBuf> {
    let user = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")));
    [
        std::env::var_os("NIRI_CONFIG").map(PathBuf::from),
        user.map(|dir| dir.join("niri/config.kdl")),
        Some("/etc/niri/config.kdl".into()),
    ]
    .into_iter()
    .flatten()
    .find(|p| p.is_file())
}

#[derive(Default)]
struct Found {
    binds: Vec<Bind>,
    mod_key: Option<String>,
}

impl Found {
    fn finish(self) -> Vec<Bind> {
        let mod_key = self.mod_key.as_deref().unwrap_or("Super");
        let mut binds: Vec<Bind> = Vec::new();
        for mut bind in self.binds {
            let keys = bind.shortcut.keys.split('+');
            bind.shortcut.keys = keys
                .map(|k| if k.eq_ignore_ascii_case("mod") { mod_key } else { k })
                .collect::<Vec<_>>()
                .join("+");
            // As in niri, the last definition of a key wins.
            match binds.iter_mut().find(|b| b.shortcut.keys == bind.shortcut.keys) {
                Some(earlier) => *earlier = bind,
                None => binds.push(bind),
            }
        }
        binds.sort_by_key(|b| b.shortcut.group);
        binds
    }
}

fn read(path: &Path, depth: u8, found: &mut Found) -> Result<()> {
    let text = std::fs::read_to_string(path).with_context(|| format!("{}", path.display()))?;
    let document =
        KdlDocument::parse_v1(&text).with_context(|| format!("{} is not valid", path.display()))?;
    for node in document.nodes() {
        match node.name().value() {
            "include" if depth < MAX_INCLUDE_DEPTH => {
                let Some(file) = arguments(node).next().and_then(KdlValue::as_string) else {
                    continue;
                };
                let file = path.parent().unwrap_or(Path::new("/")).join(file);
                if let Err(e) = read(&file, depth + 1, found) {
                    log::warn!("skipping an include: {e:#}");
                }
            }
            "input" => {
                if let Some(key) =
                    node.children().and_then(|c| c.get_arg("mod-key")).and_then(KdlValue::as_string)
                {
                    found.mod_key = Some(key.into());
                }
            }
            "binds" => {
                let binds = node.children().into_iter().flat_map(|c| c.nodes());
                found.binds.extend(binds.filter_map(parse));
            }
            _ => {}
        }
    }
    Ok(())
}

fn arguments(node: &KdlNode) -> impl Iterator<Item = &KdlValue> {
    node.entries().iter().filter(|e| e.name().is_none()).map(|e| e.value())
}

fn plain(value: &KdlValue) -> String {
    match value {
        KdlValue::String(s) => s.clone(),
        KdlValue::Integer(i) => i.to_string(),
        KdlValue::Float(f) => f.to_string(),
        KdlValue::Bool(b) => b.to_string(),
        KdlValue::Null => String::new(),
    }
}

fn parse(bind: &KdlNode) -> Option<Bind> {
    let action = bind.children()?.nodes().first()?;
    let name = action.name().value();
    let values: Vec<String> = arguments(action).map(plain).collect();
    let spawns = matches!(name, "spawn" | "spawn-sh");

    let mut command = vec![name.to_string()];
    for entry in action.entries() {
        let Some(option) = entry.name() else { continue };
        let option = option.value();
        match entry.value() {
            // The one option that is a bare flag on the command line.
            KdlValue::Bool(on) if option == "skip-confirmation" => {
                if *on {
                    command.push(format!("--{option}"));
                }
            }
            value => command.push(format!("--{option}={}", plain(value))),
        }
    }
    if !values.is_empty() {
        // Values such as "-10%" must not be taken for options.
        command.push("--".into());
        command.extend(values.iter().cloned());
    }

    let title = match bind.get("hotkey-overlay-title").and_then(KdlValue::as_string) {
        Some(title) => title.to_string(),
        None if spawns => program_title(&values),
        None => sentence(name, &values),
    };
    Some(Bind {
        shortcut: Shortcut { keys: bind.name().value().into(), title, group: group(name) },
        action: command,
    })
}

/// The command without the directory its program is in.
fn program_title(command: &[String]) -> String {
    let command = command.join(" ");
    let (program, rest) = command.split_once(' ').unwrap_or((&command, ""));
    let program = program.rsplit('/').next().unwrap_or(program);
    format!("{program} {rest}").trim().to_string()
}

fn sentence(action: &str, values: &[String]) -> String {
    let mut text = action.replace('-', " ");
    if let Some(first) = text.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    for value in values {
        text.push(' ');
        text.push_str(value);
    }
    text
}

fn group(action: &str) -> ShortcutGroup {
    if action.starts_with("spawn") {
        ShortcutGroup::Programs
    } else if action.contains("workspace") {
        ShortcutGroup::Workspaces
    } else if action.contains("monitor") {
        ShortcutGroup::Monitors
    } else if action.contains("window") || action.contains("column") {
        ShortcutGroup::Windows
    } else {
        ShortcutGroup::Other
    }
}

impl Bind {
    pub async fn run(&self) -> Result<()> {
        let output = Command::new("niri")
            .args(["msg", "action"])
            .args(&self.action)
            .env("NIRI_SOCKET", Niri::find()?.socket())
            .output()
            .await
            .context("running niri")?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let reason = stderr.lines().find(|l| !l.trim().is_empty()).unwrap_or("it failed");
            bail!("{}: {reason}", self.shortcut.title);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binds(files: &[(&str, &str)]) -> Vec<Bind> {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("niri-pocket-kdl-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, text) in files {
            std::fs::write(dir.join(name), text).unwrap();
        }
        let mut found = Found::default();
        read(&dir.join(files[0].0), 0, &mut found).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        found.finish()
    }

    #[test]
    fn binds_become_commands_and_titles() {
        let all = binds(&[(
            "config.kdl",
            r##"
            binds {
                Mod+T hotkey-overlay-title="Open a Terminal: alacritty" { spawn "alacritty"; }
                Mod+D { spawn "/usr/local/bin/fuzzel" "--show" "drun"; }
                Super+F { spawn-sh "$HOME/.local/bin/zen-browser"; }
                Mod+Minus { set-column-width "-10%"; }
                Mod+Shift+1 repeat=false { move-column-to-workspace 1 focus=false; }
                Mod+Shift+E { quit skip-confirmation=true; }
                XF86AudioMute allow-when-locked=true { spawn-sh r#"echo "x""#; }
                // Mod+Q { close-window; }
                /-Mod+W { close-window; }
            }
            "##,
        )]);
        let got: Vec<(&str, &str, Vec<&str>)> = all
            .iter()
            .map(|b| {
                let action = b.action.iter().map(String::as_str).collect();
                (b.shortcut.keys.as_str(), b.shortcut.title.as_str(), action)
            })
            .collect();
        assert_eq!(
            got,
            [
                ("Super+T", "Open a Terminal: alacritty", vec!["spawn", "--", "alacritty"]),
                (
                    "Super+D",
                    "fuzzel --show drun",
                    vec!["spawn", "--", "/usr/local/bin/fuzzel", "--show", "drun"]
                ),
                ("Super+F", "zen-browser", vec!["spawn-sh", "--", "$HOME/.local/bin/zen-browser"]),
                ("XF86AudioMute", "echo \"x\"", vec!["spawn-sh", "--", "echo \"x\""]),
                ("Super+Minus", "Set column width -10%", vec!["set-column-width", "--", "-10%"]),
                (
                    "Super+Shift+1",
                    "Move column to workspace 1",
                    vec!["move-column-to-workspace", "--focus=false", "--", "1"]
                ),
                ("Super+Shift+E", "Quit", vec!["quit", "--skip-confirmation"]),
            ]
        );
    }

    #[test]
    fn includes_override_and_the_mod_key_is_respected() {
        let all = binds(&[
            (
                "config.kdl",
                "binds { \n Mod+Q { close-window; } \n }\ninclude \"more.kdl\"\n\
                 include \"missing.kdl\"\ninclude \"config.kdl\"\n",
            ),
            (
                "more.kdl",
                "input { \n mod-key \"Alt\" \n }\nbinds { \n Alt+Q { center-column; } \n }",
            ),
        ]);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].shortcut.keys, "Alt+Q");
    }
}
