//! Installed applications, from their desktop entries.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use niri_pocket_proto::message::App;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub app: App,
    pub command: Vec<String>,
}

/// Every visible application, by name. Earlier data directories win, as the
/// desktop entry specification asks.
pub fn list() -> Vec<Entry> {
    let mut entries = BTreeMap::new();
    for dir in data_dirs() {
        let root = dir.join("applications");
        scan(&root, &root, &mut entries, 0);
    }
    let mut entries: Vec<Entry> = entries.into_values().flatten().collect();
    entries.sort_by_cached_key(|e| e.app.name.to_lowercase());
    entries
}

fn data_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")));
    let system = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    home.into_iter().chain(system.split(':').map(PathBuf::from)).collect()
}

fn scan(root: &Path, dir: &Path, out: &mut BTreeMap<String, Option<Entry>>, depth: u8) {
    let Ok(files) = std::fs::read_dir(dir) else { return };
    for file in files.flatten() {
        let path = file.path();
        if path.is_dir() {
            if depth < 4 {
                scan(root, &path, out, depth + 1);
            }
        } else if path.extension().is_some_and(|e| e == "desktop") {
            let relative = path.strip_prefix(root).unwrap_or(&path).with_extension("");
            let id = relative.to_string_lossy().replace('/', "-");
            if let std::collections::btree_map::Entry::Vacant(slot) = out.entry(id.clone())
                && let Ok(text) = std::fs::read_to_string(&path)
            {
                // A hidden entry still shadows the same id further down.
                slot.insert(parse(&id, &text));
            }
        }
    }
}

fn parse(id: &str, text: &str) -> Option<Entry> {
    let mut fields = BTreeMap::new();
    for line in text
        .lines()
        .map(str::trim)
        .skip_while(|l| *l != "[Desktop Entry]")
        .skip(1)
        .take_while(|l| !l.starts_with('['))
    {
        if let Some((key, value)) = line.split_once('=') {
            fields.entry(key.trim()).or_insert(value.trim());
        }
    }
    let get = |key: &str| fields.get(key).copied().unwrap_or("");
    let is = |key: &str| get(key) == "true";
    if get("Type") != "Application" || is("NoDisplay") || is("Hidden") {
        return None;
    }
    let mut command = split_exec(get("Exec"))?;
    if is("Terminal") {
        command.splice(0..0, terminal());
    }
    Some(Entry {
        app: App {
            id: id.into(),
            name: get("Name").into(),
            description: [get("GenericName"), get("Comment")]
                .into_iter()
                .find(|s| !s.is_empty())
                .unwrap_or("")
                .into(),
        },
        command,
    })
}

fn terminal() -> Vec<String> {
    let found = ["xdg-terminal-exec", "alacritty", "kitty", "foot", "ghostty", "wezterm"]
        .into_iter()
        .find(|t| crate::system::in_path(t));
    match found {
        Some("xdg-terminal-exec") => vec!["xdg-terminal-exec".into()],
        Some("wezterm") => ["wezterm", "start", "--"].map(String::from).into(),
        Some(t) => vec![t.into(), "-e".into()],
        None => vec!["xterm".into(), "-e".into()],
    }
}

/// Split an `Exec` value into arguments, dropping the `%f`-style placeholders.
fn split_exec(exec: &str) -> Option<Vec<String>> {
    let mut args = Vec::new();
    let mut arg = String::new();
    let mut started = false;
    let mut quoted = false;
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            '\\' if quoted => arg.push(chars.next()?),
            '%' => {
                if chars.next()? == '%' {
                    arg.push('%');
                    started = true;
                }
            }
            c if c.is_whitespace() && !quoted => {
                if started {
                    args.push(std::mem::take(&mut arg));
                    started = false;
                }
            }
            c => {
                arg.push(c);
                started = true;
            }
        }
    }
    if started {
        args.push(arg);
    }
    (!quoted && !args.is_empty()).then_some(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_lines_are_split_without_a_shell() {
        let split = |s| split_exec(s).unwrap();
        assert_eq!(split("firefox %u"), ["firefox"]);
        assert_eq!(split(r#"sh -c "echo \"a b\" 100%%""#), ["sh", "-c", r#"echo "a b" 100%"#]);
        assert_eq!(split("app --x=%f; rm"), ["app", "--x=;", "rm"]);
        assert_eq!(split_exec(r#"broken "quote"#), None);
        assert_eq!(split_exec("%U"), None);
    }

    #[test]
    fn only_the_main_group_is_read() {
        let text = "[Desktop Entry]\nType=Application\nName=Files\nComment=Browse\nExec=files %U\n\
                    [Desktop Action new]\nName=New Window\nExec=files --new\n";
        let e = parse("files", text).unwrap();
        assert_eq!((e.app.name.as_str(), e.app.description.as_str()), ("Files", "Browse"));
        assert_eq!(e.command, ["files"]);
    }

    #[test]
    fn hidden_entries_are_skipped() {
        let base = "[Desktop Entry]\nType=Application\nName=X\nExec=x\n";
        assert!(parse("x", base).is_some());
        assert!(parse("x", &format!("{base}NoDisplay=true\n")).is_none());
        assert!(parse("x", "[Desktop Entry]\nType=Link\nName=X\nURL=y\n").is_none());
    }
}
