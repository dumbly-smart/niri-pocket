# niri pocket

Control [niri](https://github.com/YaLTeR/niri) desktops from an Android phone.

- **Live screen.** Tap to click, hold to right-click, drag to scroll, pinch to zoom.
  Turn the phone sideways for full screen.
- **Windows.** Your workspaces and columns laid out as niri has them. Tap to focus,
  hold for more.
- **Touchpad.** With niri's three-finger swipes.
- **Keyboard.** On every tab, with autocorrect and swipe typing, plus Ctrl, Alt, Super
  and the rest.
- **Shortcuts.** Every key binding in that desktop's niri config, searchable, one tap away.
- **Apps and controls.** Launch anything; volume, media, brightness, clipboard, lock.

The desktop side and the app's core are Rust. The app's UI is Kotlin.

## Desktop

You need niri, GStreamer with an H.264 encoder (`gst-plugin-va`, or `gst-plugins-bad`
for NVENC and OpenH264), and libxkbcommon.

```sh
cargo install --path crates/host
niri-pocket serve
```

To start it with niri:

```sh
cp contrib/niri-pocket.service ~/.config/systemd/user/
systemctl --user enable --now niri-pocket
```

If you use a firewall, allow UDP ports 47820 and 47821 from your local network.

## Phone

Android 11 or newer, arm64. Building needs JDK 21 or newer, the Android SDK (platform 36), an NDK
(r28 or newer) and the Rust target:

```sh
rustup target add aarch64-linux-android
export ANDROID_HOME=... ANDROID_NDK_HOME=...
cd android && ./gradlew assembleRelease
adb install app/build/outputs/apk/release/app-release.apk
```

That APK is signed with your local debug key, which is fine for your own phone.

## Pairing

Run `niri-pocket pair` and scan the QR code, from the app or with the phone's camera.
Or pick the desktop in the app and type the six digits.

`niri-pocket devices` lists paired phones. `niri-pocket forget NAME` removes one and
disconnects it.

Desktops on the same network are found automatically. Over Tailscale or another VPN, use
**Add by address**.

## Configuration

Optional, in `~/.config/niri-pocket/config.toml`:

```toml
name = "Desk"            # shown in the app; default: host name
port = 47820             # UDP; discovery uses the next port
lock = ["swaylock"]      # default: the first of hyprlock, swaylock, gtklock
uinput = true            # see below
```

niri does not apply its key bindings to virtual keyboards. The Shortcuts tab does not
need them to, but for Super on the *keyboard* to trigger bindings, your user needs write
access to `/dev/uinput`. Without it, everything else still works.

## Security

A paired phone has full control of your session, as if it had your keyboard. So:

- Both sides hold a key pair, and connections are QUIC with TLS 1.3 where each side
  checks that the other's certificate is the one it paired with.
- Pairing uses SPAKE2, a password-authenticated key exchange, over the six digits, with
  both certificates bound in. Someone in the middle gets one guess per attempt, and a
  code dies after three wrong ones, three minutes, or one success.
- Unpaired devices on your local network can see the desktop's name and that it runs
  niri pocket.

This has not been independently audited. Do not forward its port to the internet; use a
VPN.

## Limits

- One output is shown: the one that had focus when the stream started.
- No sound.
- Shortcuts are read from `$NIRI_CONFIG`, `~/.config/niri/config.kdl` or
  `/etc/niri/config.kdl`. A path given to `niri -c` is not noticed.
- So far only tested with niri 26.04, NVENC and a Pixel 10a. Reports from other setups
  are welcome.
- The app disconnects when it is not on screen.

## Development

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
```

`crates/proto` is the wire protocol and pairing, `crates/host` the daemon, `crates/client`
the connection code, `crates/app` the Rust core inside the app, and `android` the UI.
`crates/host/examples` has tools for poking at each part.

MIT licensed.
