//! Drive every kind of input and niri action. Meant for a nested, throwaway niri:
//! it types, clicks, moves windows between workspaces and closes them.

use std::time::Duration;

use niri_pocket::{
    input::{self, Input},
    niri::Niri,
};
use niri_pocket_proto::message::{MouseButton, NiriAction};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    env_logger::init();
    let niri = Niri::find()?;
    let desktop = niri.desktop().await?;
    println!("{desktop:#?}");
    let pause = || std::thread::sleep(Duration::from_millis(250));

    let devices = input::start(false)?;
    let key = |code, pressed| devices.send(Input::Key { code, pressed });
    let click = |button| {
        devices.send(Input::Button { button, pressed: true })?;
        devices.send(Input::Button { button, pressed: false })
    };
    devices.send(Input::Output(desktop.outputs[0].name.clone()))?;
    devices.send(Input::Position { x: 0.5, y: 0.5 })?;
    click(MouseButton::Left)?;
    pause();
    devices.send(Input::Text("Hello, Niri! ~{x}\nhéllo ✓ 語 🦀 done".into()))?;
    pause();
    // Ctrl+A as key presses.
    key(29, true)?;
    key(30, true)?;
    key(30, false)?;
    key(29, false)?;
    devices.send(Input::Scroll { dx: 0.0, dy: 30.0 })?;
    devices.send(Input::Scroll { dx: 0.0, dy: 0.0 })?;
    devices.send(Input::Motion { dx: 20.0, dy: 10.0 })?;
    pause();
    click(MouseButton::Right)?;
    pause();
    // Super+T, which the test configuration binds.
    key(125, true)?;
    key(20, true)?;
    key(20, false)?;
    key(125, false)?;
    // Left held on purpose: dropping the sender must release it.
    key(42, true)?;
    drop(devices);
    pause();

    let window = desktop.windows[0].id;
    let workspace = desktop.workspaces.last().expect("a workspace").id;
    use NiriAction::*;
    for action in [
        FocusWindow(window),
        FullscreenWindow(window),
        FullscreenWindow(window),
        ToggleFloating(window),
        ToggleFloating(window),
        FocusColumnLeft,
        FocusColumnRight,
        FocusWindowUp,
        FocusWindowDown,
        FocusWorkspaceDown,
        FocusWorkspaceUp,
        FocusWorkspace(workspace),
        MoveColumnLeft,
        MoveColumnRight,
        MoveColumnToWorkspaceDown,
        MoveColumnToWorkspaceUp,
        MoveWindowToWorkspace { window, workspace },
        MaximizeColumn,
        SwitchPresetColumnWidth,
        CenterColumn,
        ConsumeOrExpelLeft,
        ConsumeOrExpelRight,
        ToggleOverview,
    ] {
        match niri.action(&action).await {
            Ok(()) => println!("ok     {action:?}"),
            Err(e) => println!("FAILED {action:?}: {e:#}"),
        }
    }
    println!("overview open: {}", niri.desktop().await?.overview_open);
    niri.action(&CloseWindow(window)).await?;
    pause();
    pause();
    println!("windows left: {}", niri.desktop().await?.windows.len());
    Ok(())
}
