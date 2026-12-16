# RDPilot

[Install](#install) · [Connect](#connect) · [Let an agent control it](#let-an-agent-control-it) · [Tools](#tools) ·
[Development](#development)

A fast, sharp remote desktop (RDP) client for Windows, macOS and Linux. It shows the remote screen pixel for pixel, with
lossless codecs and at the full resolution of HiDPI displays. Its MCP server lets an AI agent on the same computer see and
control the remote desktop, without installing anything on the remote computer.

## Install

The installers include both `rdpilot` and `rdpilot-mcp`. They are not signed with a paid certificate, so Windows and
macOS warn about files downloaded with a browser. Downloading them with the commands below avoids that warning.

**Windows** (PowerShell):

```powershell
curl.exe -fLO https://github.com/kaufmann-dev/rdpilot/releases/latest/download/rdpilot-windows-x64-setup.exe
.\rdpilot-windows-x64-setup.exe
```

**macOS** 11 or newer, Apple Silicon and Intel (then drag RDPilot into Applications):

```sh
curl -fLO https://github.com/kaufmann-dev/rdpilot/releases/latest/download/rdpilot-macos-universal.dmg
open rdpilot-macos-universal.dmg
```

**Fedora:**

```sh
sudo dnf install https://github.com/kaufmann-dev/rdpilot/releases/latest/download/rdpilot-linux-x86_64.rpm
```

**Debian and Ubuntu:**

```sh
curl -fLO https://github.com/kaufmann-dev/rdpilot/releases/latest/download/rdpilot-linux-amd64.deb
sudo apt install ./rdpilot-linux-amd64.deb
```

**Other Linux:** download [`rdpilot-linux-x86_64.AppImage`][appimage], run `chmod +x` on it and start it. The AppImage
has no fixed path to `rdpilot-mcp`, so use the `.deb` or `.rpm` if an agent should control the remote computer.

If you used a browser and see the warning:

- **Windows:** choose **More info**, then **Run anyway**.
- **macOS:** open **System Settings**, **Privacy & Security**, and choose **Open Anyway**.

## Connect

Choose **New connection** and enter the server (`pc.example.com` or `pc:3389`), domain, user name and password.

| Setting        | Meaning                                                                                                        |
| -------------- | -------------------------------------------------------------------------------------------------------------- |
| Security       | **NLA** (default) or **TLS** for servers without Network Level Authentication, like Remmina's "TLS" setting    |
| Keyboard       | The remote computer's keyboard layout; the agent needs it for shortcuts such as `ctrl+z`                       |
| Password       | Kept in the system keychain when **Remember password** is on, otherwise asked for on every connect             |
| Share a folder | A local folder that the remote computer sees as `\\tsclient\rdpilot`; the toolbar's **Shared folder** opens it |
| Desktop size   | **Window** (default) follows the window; **Fixed** keeps one size at 100 %, so agent screenshots are unscaled  |

On the first connect, RDPilot shows the server certificate's fingerprint. Choose **Always trust** or **Trust once**. If a
trusted server later shows a different certificate, RDPilot warns that it changed and shows both fingerprints.

The toolbar opens when the pointer touches the small handle at the top centre: **Full screen** (Ctrl+Alt+Enter),
**Ctrl+Alt+Del**, **Win**, **Shared folder**, **Stop agent**, **Connect agent…** and **Disconnect**; hover a button for
its name. With **Window**, resizing the window changes the remote resolution, so the picture never gets scaled. With
**Fixed**, the remote desktop keeps its size and is shown as large as your display scaling: with black bars in a larger
window, shrunk in a smaller one.

## Let an agent control it

Register `rdpilot-mcp` once in your AI agent as a local (stdio) MCP server; it needs no arguments. **Connect agent…** on
the start screen or in the toolbar shows its path and an `mcpServers` JSON entry to copy.

| Installed with | Path to `rdpilot-mcp`                                  |
| -------------- | ------------------------------------------------------ |
| Windows        | `%LOCALAPPDATA%\RDPilot\rdpilot-mcp.exe`               |
| macOS          | `/Applications/RDPilot.app/Contents/MacOS/rdpilot-mcp` |
| `.deb`, `.rpm` | `/usr/bin/rdpilot-mcp`                                 |

Then open a connection in RDPilot and give the agent a task. While the agent acts, a blue frame appears and your mouse and
keyboard pause. **Stop agent** ends the current action at once and refuses further ones; **Agent paused** shows at the
bottom until you choose **Allow**. With several RDPilot windows open, the agent picks one by its connection name.

Screenshots larger than `--max-screenshot` are scaled down, and the agent's clicks are scaled back up. Set the
connection's **Desktop size** to **Fixed** at that size (1920x1080 by default), so they match pixel for pixel.

| `rdpilot-mcp` option   | Default     | Meaning                                                                  |
| ---------------------- | ----------- | ------------------------------------------------------------------------ |
| `--image-tier`         | `high`      | `high` for Claude 4.7 and later, `standard` for older or other models    |
| `--max-screenshot WxH` | `1920x1080` | Largest screenshot; `zoom` shows details at the remote's full resolution |

## Tools

The computer tools follow Anthropic's computer-use tool definitions, so agents that know them need no extra instructions.
Screenshots wait until the remote screen has stopped changing after the last action.

| Tools                                                                                          | Purpose                      |
| ---------------------------------------------------------------------------------------------- | ---------------------------- |
| `screenshot`, `zoom`                                                                           | See the screen or a detail   |
| `left_click`, `right_click`, `middle_click`, `double_click`, `triple_click`, `left_click_drag` | Click and drag               |
| `mouse_move`, `left_mouse_down`, `left_mouse_up`, `cursor_position`, `scroll`                  | Move the mouse and scroll    |
| `type`, `key`, `hold_key`, `wait`                                                              | Type, press keys and wait    |
| `clipboard_read`, `clipboard_write`                                                            | Use the remote clipboard     |
| `run_powershell`                                                                               | Run a script, get its output |
| `status`                                                                                       | Connection and settings      |

`run_powershell` opens the Run dialog (Win+R) and passes the script through the clipboard; PowerShell runs it only if the
clipboard still holds that script. It overwrites the remote clipboard, and with it your local one, and it fails if the
server blocks clipboard redirection or the Run dialog, or if security software stops it.

## Development

RDPilot is written entirely in Rust. [rustup](https://rustup.rs) installs the toolchain pinned in
`rust-toolchain.toml` automatically.

```sh
cargo run --release
cargo test --locked
```

The tests start a local RDP server and need a graphics driver; a software one such as Mesa's Lavapipe is enough. Set
`RDPILOT_LOG=debug` for detailed logs.

To release, set the version in `Cargo.toml`, commit, and push a matching tag such as `v0.1.0`. The workflow then builds
and publishes all installers.

[appimage]: https://github.com/kaufmann-dev/rdpilot/releases/latest/download/rdpilot-linux-x86_64.AppImage
