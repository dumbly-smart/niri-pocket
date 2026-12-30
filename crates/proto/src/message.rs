//! Messages exchanged on the control stream once a connection is up.

use serde::{Deserialize, Serialize};

/// First message on the control stream, sent by the app.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Hello {
    /// Resume as an already paired device.
    Session,
    /// Start pairing. `spake` is the app's SPAKE2 message.
    Pair { device_name: String, spake: Vec<u8> },
}

/// Host's answer to [`Hello::Session`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum HelloReply {
    Welcome {
        host_name: String,
    },
    /// The host does not know this device (never paired, or removed).
    NotPaired,
}

/// Pairing exchange that follows [`Hello::Pair`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum PairReply {
    /// The host's SPAKE2 message and its key confirmation.
    Challenge {
        spake: Vec<u8>,
        confirm: [u8; 32],
    },
    /// `niri-pocket pair` is not running on the host.
    NotPairing,
    Accepted {
        host_name: String,
    },
    WrongCode,
}

/// The app's key confirmation, sent after checking the host's.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PairConfirm {
    pub confirm: [u8; 32],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoRequest {
    /// Output name, or `None` for whichever output has focus.
    pub output: Option<String>,
    /// The stream is scaled down to fit in this box, keeping its shape.
    pub max_width: u32,
    pub max_height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ClientMsg {
    StartVideo(VideoRequest),
    StopVideo,
    /// Frame `seq` reached the app; lets the host bound frames in flight.
    VideoAck(u32),

    /// Relative motion in logical pixels.
    PointerMotion {
        dx: f32,
        dy: f32,
    },
    /// Absolute position on the streamed output, 0..=1 on both axes.
    PointerPosition {
        x: f32,
        y: f32,
    },
    PointerButton {
        button: MouseButton,
        pressed: bool,
    },
    /// Finger scrolling, in logical pixels.
    Scroll {
        dx: f32,
        dy: f32,
    },
    /// Linux evdev key code (`KEY_*`).
    Key {
        code: u16,
        pressed: bool,
    },
    /// Text to type, independent of the host's keyboard layout.
    Text(String),

    Niri(NiriAction),
    System(SystemAction),
    ListApps,
    /// Launch a desktop entry by the id reported in [`HostMsg::Apps`].
    LaunchApp(String),
    GetClipboard,
    SetClipboard(String),
    /// Ask for the key bindings in the desktop's niri configuration.
    ListShortcuts,
    /// Do what the binding with these keys does.
    RunShortcut(String),
}

/// The compositor actions the app can ask for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum NiriAction {
    FocusWindow(u64),
    CloseWindow(u64),
    FullscreenWindow(u64),
    ToggleFloating(u64),
    MoveWindowToWorkspace { window: u64, workspace: u64 },
    FocusWorkspace(u64),
    FocusColumnLeft,
    FocusColumnRight,
    FocusWindowUp,
    FocusWindowDown,
    FocusWorkspaceUp,
    FocusWorkspaceDown,
    MoveColumnLeft,
    MoveColumnRight,
    MoveColumnToWorkspaceUp,
    MoveColumnToWorkspaceDown,
    MaximizeColumn,
    SwitchPresetColumnWidth,
    CenterColumn,
    ConsumeOrExpelLeft,
    ConsumeOrExpelRight,
    ToggleOverview,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SystemAction {
    VolumeUp,
    VolumeDown,
    ToggleMute,
    PlayPause,
    NextTrack,
    PreviousTrack,
    BrightnessUp,
    BrightnessDown,
    Lock,
    Suspend,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Desktop {
    pub outputs: Vec<Output>,
    /// Sorted by output, then by position on that output.
    pub workspaces: Vec<Workspace>,
    pub windows: Vec<Window>,
    pub overview_open: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Output {
    pub name: String,
    pub description: String,
    /// Logical size.
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Workspace {
    pub id: u64,
    pub index: u32,
    pub name: Option<String>,
    pub output: Option<String>,
    pub active: bool,
    pub focused: bool,
    pub urgent: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Window {
    pub id: u64,
    pub title: String,
    pub app_id: String,
    pub workspace: Option<u64>,
    pub focused: bool,
    pub floating: bool,
    pub urgent: bool,
    /// (column, row) in the scrolling layout, both from 1.
    pub position: Option<(u32, u32)>,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct App {
    pub id: String,
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ShortcutGroup {
    Programs,
    Windows,
    Workspaces,
    Monitors,
    Other,
}

/// One key binding from the desktop's niri configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shortcut {
    /// For example `Super+Shift+F`; unique.
    pub keys: String,
    pub title: String,
    pub group: ShortcutGroup,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum HostMsg {
    /// Full compositor state; sent on connect and after every change.
    Desktop(Desktop),
    VideoStarted {
        output: String,
        width: u32,
        height: u32,
    },
    VideoStopped {
        reason: String,
    },
    Apps(Vec<App>),
    Clipboard(String),
    /// Something the user asked for did not work.
    Error(String),
    Shortcuts(Vec<Shortcut>),
}
