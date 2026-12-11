---
title: Installation
description: Install the desktop app, run the standalone CLI/browser edition, or build from source.
---

You can run AIR-eda as a desktop app, a standalone local server in your browser, or directly from source. All three share the same local project database and revision history.

## Desktop App (Recommended)

The desktop installers bundle the local physics solvers and MCP runtime and work offline. Download the installer for your OS from [GitHub Releases](https://github.com/bolitecenv/air-eda-source/releases).

| Platform | Installer | Install and launch |
| --- | --- | --- |
| macOS (Apple Silicon) | `air-eda-desktop-macos-arm64.pkg` | Run the PKG and open **AIR-eda** from Applications. |
| macOS (Intel) | `air-eda-desktop-macos-x64.pkg` | Run the PKG and open **AIR-eda** from Applications. |
| Windows x64 | `air-eda-desktop-windows-x64.exe` | Run the installer and open **AIR-eda** from Start. |
| Ubuntu 22.04 x64 | `air-eda-desktop-linux-x64.deb` | Run `sudo apt install ./air-eda-desktop-linux-x64.deb`. |

:::caution[Unsigned Windows preview builds]
macOS packages are Developer ID signed and notarized. Windows preview installers do not yet carry publisher signing; allow execution through your OS security prompt on first launch.
:::

### In-app updates

Open **About AIR-eda** from the home screen (or the update menu) to switch between stable and preview channels. When updating, AIR-eda verifies the SHA-256 digest before launching the OS installer and preserves your projects and MCP configuration.

---

## Standalone CLI / Browser Edition

Requires no Rust, Node.js, or admin privileges. Launching opens `http://127.0.0.1:18080/` in your default browser. Stop the server with `Ctrl+C` before opening the desktop app.

### macOS (Apple Silicon)

```sh
( zip=$(mktemp) && trap 'rm -f "$zip"' EXIT && curl -fsSL "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-macos-arm64.zip" -o "$zip" && mkdir -p "$HOME/.local/opt/air-eda" && tar -xf "$zip" -C "$HOME/.local/opt/air-eda" --strip-components=1 )
"$HOME/.local/opt/air-eda/air-eda"
```

### macOS (Intel)

```sh
( zip=$(mktemp) && trap 'rm -f "$zip"' EXIT && curl -fsSL "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-macos-x64.zip" -o "$zip" && mkdir -p "$HOME/.local/opt/air-eda" && tar -xf "$zip" -C "$HOME/.local/opt/air-eda" --strip-components=1 )
"$HOME/.local/opt/air-eda/air-eda"
```

### Linux x64

```sh
bash -o pipefail -c 'mkdir -p "$HOME/.local/opt/air-eda" && curl -fsSL "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-linux-x64.tar.gz" | tar -xzf - -C "$HOME/.local/opt/air-eda" --strip-components=1'
"$HOME/.local/opt/air-eda/air-eda"
```

### Windows x64 (PowerShell)

```powershell
$zip = [IO.Path]::GetTempFileName(); try { Invoke-WebRequest -UseBasicParsing "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-windows-x64.zip" -OutFile $zip -ErrorAction Stop; tar.exe -xf $zip -C $env:LOCALAPPDATA; if ($LASTEXITCODE) { throw "tar failed ($LASTEXITCODE)" } } finally { Remove-Item -LiteralPath $zip -ErrorAction SilentlyContinue }
& "$env:LOCALAPPDATA\air-eda-windows-x64\air-eda.exe"
```

---

## Run from Source

Requires Rust (Cargo / rustup) and Node.js (npm). Start the API server and web editor in separate terminals:

```sh
git clone https://github.com/bolitecenv/air-eda-source.git
cd air-eda-source
```

```sh
# Terminal 1: API (127.0.0.1:18080)
cd backend
cargo run --locked -p api-rs
```

```sh
# Terminal 2: Web UI (127.0.0.1:5174)
rustup target add wasm32-unknown-unknown
cd frontend/web
npm ci
npm run dev
```

---

## Data Directory & Options

| OS | Default data directory |
| --- | --- |
| macOS | `~/Library/Application Support/AIR-eda` |
| Windows | `%LOCALAPPDATA%\AIR-eda` |
| Linux | `$XDG_DATA_HOME/AIR-eda` (usually `~/.local/share/AIR-eda`) |

- `AIR_EDA_DATA_DIR` — Override the local data directory.
- `AIR_EDA_API_PORT` — Override the local API port (default `18080`).
- `--no-browser` — Prevent opening a browser tab automatically in CLI mode.
