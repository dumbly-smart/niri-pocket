//! niri's IPC socket.
//!
//! Replies are read as loose JSON instead of through the `niri-ipc` crate, whose
//! types must match the running compositor. niri adds fields and events in every
//! release, and one daemon should work with all of them.

use std::{path::PathBuf, time::Duration};

use anyhow::{Context, Result, bail};
use niri_pocket_proto::message::{Desktop, NiriAction, Output, Window, Workspace};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
    sync::watch,
    time::{sleep, timeout},
};

/// Changes closer together than this are sent as one update.
const SETTLE: Duration = Duration::from_millis(60);
const REPLY_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone)]
pub struct Niri {
    socket: PathBuf,
}

impl Niri {
    pub fn new(socket: PathBuf) -> Self {
        Self { socket }
    }

    /// The socket from `NIRI_SOCKET`, or the newest one in the runtime directory
    /// when started from somewhere that lacks niri's environment.
    pub fn find() -> Result<Self> {
        if let Some(socket) = std::env::var_os("NIRI_SOCKET").map(PathBuf::from)
            && socket.exists()
        {
            return Ok(Self { socket });
        }
        let dir = std::env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR is not set")?;
        std::fs::read_dir(dir)?
            .flatten()
            .filter(|e| {
                let name = e.file_name();
                let name = name.to_string_lossy();
                name.starts_with("niri.") && name.ends_with(".sock")
            })
            .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
            .map(|e| Self { socket: e.path() })
            .context("niri is not running (no IPC socket found)")
    }

    pub fn socket(&self) -> &std::path::Path {
        &self.socket
    }

    async fn open(&self, request: &Value) -> Result<(BufReader<UnixStream>, Value)> {
        let mut stream = UnixStream::connect(&self.socket).await.context("niri is not running")?;
        stream.write_all(format!("{request}\n").as_bytes()).await?;
        let mut stream = BufReader::new(stream);
        let mut line = String::new();
        timeout(REPLY_TIMEOUT, stream.read_line(&mut line)).await.context("niri is stuck")??;
        let mut reply: Value = serde_json::from_str(&line).context("odd reply from niri")?;
        if let Some(e) = reply.get("Err") {
            bail!("{}", e.as_str().unwrap_or("niri refused the request"));
        }
        Ok((stream, reply["Ok"].take()))
    }

    async fn get(&self, what: &str) -> Result<Value> {
        let (_, mut reply) = self.open(&json!(what)).await?;
        Ok(reply[what].take())
    }

    pub async fn action(&self, action: &NiriAction) -> Result<()> {
        self.open(&json!({ "Action": action_json(action) })).await.map(drop)
    }

    /// Start a program the way niri itself would, so it outlives this daemon.
    pub async fn spawn(&self, command: &[String]) -> Result<()> {
        self.open(&json!({ "Action": { "Spawn": { "command": command } } })).await.map(drop)
    }

    pub async fn desktop(&self) -> Result<Desktop> {
        let (outputs, workspaces, windows) =
            tokio::try_join!(self.get("Outputs"), self.get("Workspaces"), self.get("Windows"))?;
        // Absent in older niri versions, which then just never show as open.
        let overview = self.get("OverviewState").await.unwrap_or(Value::Null);
        Ok(parse_desktop(&outputs, &workspaces, &windows, &overview))
    }

    /// Keep `state` current until niri exits or nobody is listening.
    pub async fn watch(&self, state: watch::Sender<Desktop>) -> Result<()> {
        let (mut events, _) = self.open(&json!("EventStream")).await?;
        let mut line = String::new();
        loop {
            // Drain whatever arrives while things settle; each event only means "look again".
            let settle = sleep(SETTLE);
            tokio::pin!(settle);
            loop {
                line.clear();
                tokio::select! {
                    read = events.read_line(&mut line) => if read? == 0 { bail!("niri exited") },
                    () = &mut settle => break,
                }
            }
            let desktop = self.desktop().await?;
            state.send_if_modified(|old| {
                let changed = *old != desktop;
                *old = desktop;
                changed
            });
            line.clear();
            tokio::select! {
                read = events.read_line(&mut line) => if read? == 0 { bail!("niri exited") },
                () = state.closed() => return Ok(()),
            }
        }
    }
}

fn action_json(action: &NiriAction) -> Value {
    use NiriAction::*;
    match action {
        FocusWindow(id) => json!({ "FocusWindow": { "id": id } }),
        CloseWindow(id) => json!({ "CloseWindow": { "id": id } }),
        FullscreenWindow(id) => json!({ "FullscreenWindow": { "id": id } }),
        ToggleFloating(id) => json!({ "ToggleWindowFloating": { "id": id } }),
        MoveWindowToWorkspace { window, workspace } => json!({ "MoveWindowToWorkspace": {
            "window_id": window, "reference": { "Id": workspace }, "focus": false,
        } }),
        FocusWorkspace(id) => json!({ "FocusWorkspace": { "reference": { "Id": id } } }),
        FocusColumnLeft => json!({ "FocusColumnLeft": {} }),
        FocusColumnRight => json!({ "FocusColumnRight": {} }),
        FocusWindowUp => json!({ "FocusWindowUp": {} }),
        FocusWindowDown => json!({ "FocusWindowDown": {} }),
        FocusWorkspaceUp => json!({ "FocusWorkspaceUp": {} }),
        FocusWorkspaceDown => json!({ "FocusWorkspaceDown": {} }),
        MoveColumnLeft => json!({ "MoveColumnLeft": {} }),
        MoveColumnRight => json!({ "MoveColumnRight": {} }),
        MoveColumnToWorkspaceUp => json!({ "MoveColumnToWorkspaceUp": { "focus": true } }),
        MoveColumnToWorkspaceDown => json!({ "MoveColumnToWorkspaceDown": { "focus": true } }),
        MaximizeColumn => json!({ "MaximizeColumn": {} }),
        SwitchPresetColumnWidth => json!({ "SwitchPresetColumnWidth": {} }),
        CenterColumn => json!({ "CenterColumn": {} }),
        ConsumeOrExpelLeft => json!({ "ConsumeOrExpelWindowLeft": { "id": null } }),
        ConsumeOrExpelRight => json!({ "ConsumeOrExpelWindowRight": { "id": null } }),
        ToggleOverview => json!({ "ToggleOverview": {} }),
    }
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn flag(v: &Value) -> bool {
    v.as_bool().unwrap_or(false)
}

fn parse_desktop(
    outputs: &Value,
    workspaces: &Value,
    windows: &Value,
    overview: &Value,
) -> Desktop {
    let mut outputs: Vec<Output> = outputs
        .as_object()
        .into_iter()
        .flat_map(|all| all.iter())
        // A disabled output has no logical size.
        .filter(|(_, o)| o["logical"].is_object())
        .map(|(name, o)| Output {
            name: name.clone(),
            description: format!("{} {}", text(&o["make"]), text(&o["model"])).trim().to_string(),
            width: o["logical"]["width"].as_u64().unwrap_or(0) as u32,
            height: o["logical"]["height"].as_u64().unwrap_or(0) as u32,
        })
        .collect();
    outputs.sort_by(|a, b| a.name.cmp(&b.name));

    let mut workspaces: Vec<Workspace> = workspaces
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|w| {
            Some(Workspace {
                id: w["id"].as_u64()?,
                index: w["idx"].as_u64()? as u32,
                name: w["name"].as_str().map(str::to_string),
                output: w["output"].as_str().map(str::to_string),
                active: flag(&w["is_active"]),
                focused: flag(&w["is_focused"]),
                urgent: flag(&w["is_urgent"]),
            })
        })
        .collect();
    workspaces.sort_by(|a, b| (&a.output, a.index).cmp(&(&b.output, b.index)));

    let mut windows: Vec<Window> = windows
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|w| {
            let layout = &w["layout"];
            let at = |v: &Value, i: usize| v[i].as_u64().map(|n| n as u32);
            let position = &layout["pos_in_scrolling_layout"];
            Some(Window {
                id: w["id"].as_u64()?,
                title: text(&w["title"]),
                app_id: text(&w["app_id"]),
                workspace: w["workspace_id"].as_u64(),
                focused: flag(&w["is_focused"]),
                floating: flag(&w["is_floating"]),
                urgent: flag(&w["is_urgent"]),
                position: at(position, 0).zip(at(position, 1)),
                width: at(&layout["window_size"], 0).unwrap_or(0),
                height: at(&layout["window_size"], 1).unwrap_or(0),
            })
        })
        .collect();
    windows.sort_by_key(|w| (w.workspace, w.floating, w.position, w.id));

    Desktop { outputs, workspaces, windows, overview_open: flag(&overview["is_open"]) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_state_and_tolerates_unknown_or_missing_fields() {
        let outputs = json!({
            "eDP-1": { "make": "BOE", "model": "X", "logical": { "width": 1706, "height": 1066 },
                       "brand_new_field": [1, 2] },
            "HDMI-A-1": { "make": "Dell", "model": "Y", "logical": null },
        });
        let workspaces = json!([
            { "id": 9, "idx": 2, "name": null, "output": "eDP-1", "is_active": false },
            { "id": 4, "idx": 1, "name": "web", "output": "eDP-1", "is_active": true,
              "is_focused": true },
        ]);
        let windows = json!([
            { "id": 2, "title": "b", "app_id": "x", "workspace_id": 4,
              "layout": { "pos_in_scrolling_layout": [2, 1], "window_size": [800, 600] } },
            { "id": 3, "title": "old niri has no layout", "app_id": null, "workspace_id": 4 },
            { "id": 1, "title": "a", "app_id": "x", "workspace_id": 4, "is_focused": true,
              "layout": { "pos_in_scrolling_layout": [1, 1], "window_size": [640, 480] } },
        ]);
        let d = parse_desktop(&outputs, &workspaces, &windows, &Value::Null);
        assert_eq!(d.outputs.len(), 1);
        assert_eq!(d.outputs[0].width, 1706);
        assert_eq!(d.workspaces.iter().map(|w| w.id).collect::<Vec<_>>(), [4, 9]);
        assert_eq!(d.windows.iter().map(|w| w.id).collect::<Vec<_>>(), [3, 1, 2]);
        assert_eq!(d.windows[2].position, Some((2, 1)));
        assert!(!d.overview_open);
    }
}
