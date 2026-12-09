<div align="center">

<img src="logo/air-eda-mark.svg" alt="AIR-eda logo" width="68" height="68" />

# AIR-eda

**AI-Native EDA — Open-Source (Source-Available) Local EDA Built in Rust**

[Website](https://bolitecenv.github.io/air-eda-source/en/) · [Documentation](https://bolitecenv.github.io/air-eda-source/en/docs/overview/) · [Releases](https://github.com/bolitecenv/air-eda-source/releases) · [日本語](README.ja.md)

[![Status: Public Beta](https://img.shields.io/badge/status-public%20beta-1b4d3e?style=flat-square)](https://github.com/bolitecenv/air-eda-source/releases)
[![Built in Rust](https://img.shields.io/badge/built%20in-Rust%20%2B%20WASM-343e39?style=flat-square)](backend/Cargo.toml)
[![License: Source-Available](https://img.shields.io/badge/license-source--available-b4622a?style=flat-square)](LICENSE)

<br />

<img src="site/public/images/hero-pcb-2d.webp" alt="AIR-eda 4-layer PCB layout editor" width="960" />

</div>

---

**AIR-eda** combines hierarchical schematic capture, multi-layer PCB layout, 3D viewing, SPICE circuit simulation, DC/thermal/3D electromagnetic solvers, DRC/JLCDFM inspection, and 3D STEP export in a single local-first application. No external solvers required. Projects and revision history stay on your machine.

> **Public Beta (`v0.1.x`)**: Under active development. Features and storage formats may evolve between releases. Preview desktop installers are not yet Windows publisher-signed or macOS Developer ID notarized.

## Highlights

- **AI-Driven Design (MCP)** — Bundles the `air-eda-local` MCP server and runtime so Codex, Claude Code, and Antigravity can edit schematics, place parts, autoroute, run DRC/JLCDFM, and export 3D STEP directly.
- **Built-in SPICE Simulator** — Run DC operating point, DC sweep, AC frequency sweep, and transient analyses inside the schematic editor (`circuit-sim-rs`).
- **DC, Thermal & 3D EM Solvers** — Compute IR drop, surface temperature, 2-port S-parameters, and far-field radiation locally (`emc-fdtd-rs`) and overlay results onto the PCB.
- **DRC & JLCPCB DFM Check** — Real-time DRC, approximate JLCPCB DFM profile inspection, Gerber-exact manufacturing preview, and Gerber / Drill / BOM / CPL export.
- **ECAD × MCAD Collaboration** — Pure-Rust parametric 3D STEP export, mechanical constraints (`.mech.json`), and MCP workflows with 3D CAD tools such as **SolidCraft**.
- **Pure Rust & Local-First** — 9 Rust crates + WebAssembly, zero external SPICE/EM/CAD binaries, offline SQLite history, and Git-friendly folder sync.

| 3D View (Pure-Rust STEP + KiCad 3D) | Built-in SPICE Simulation |
| :---: | :---: |
| <img src="site/public/images/hero-pcb-3d.webp" alt="AIR-eda 3D board view" width="460" /> | <img src="site/public/images/circuit-sim-waveform.webp" alt="Built-in SPICE AC sweep waveform" width="460" /> |
| **JLCPCB DFM Check** | **ECAD × MCAD (SolidCraft × AIR-eda)** |
| <img src="site/public/images/jlcdfm-check.webp" alt="JLCPCB DFM Check panel" width="460" /> | <img src="site/public/images/solidcraft-collab.webp" alt="SolidCraft and AIR-eda collaborative design" width="460" /> |

## Download

### Desktop App (Recommended)

Download an installer from [GitHub Releases](https://github.com/bolitecenv/air-eda-source/releases). Desktop builds bundle the local solvers and MCP runtime, work offline, and support SHA-256 verified in-app updates.

| Platform | Installer | Install & Launch |
| --- | --- | --- |
| **macOS (Apple Silicon)** | `air-eda-desktop-macos-arm64.pkg` | Run the PKG and open **AIR-eda** from Applications. |
| **macOS (Intel)** | `air-eda-desktop-macos-x64.pkg` | Run the PKG and open **AIR-eda** from Applications. |
| **Windows x64** | `air-eda-desktop-windows-x64.exe` | Run the installer and open **AIR-eda** from Start. |
| **Ubuntu 22.04 x64** | `air-eda-desktop-linux-x64.deb` | `sudo apt install ./air-eda-desktop-linux-x64.deb` |

<details>
<summary><strong>Standalone CLI / Browser Edition</strong> (no Rust or Node.js required)</summary>

Launches a local server and opens `http://127.0.0.1:18080/` in your default browser. Stop with `Ctrl+C` before opening the desktop app.

**macOS (Apple Silicon)**
```sh
( zip=$(mktemp) && trap 'rm -f "$zip"' EXIT && curl -fsSL "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-macos-arm64.zip" -o "$zip" && mkdir -p "$HOME/.local/opt/air-eda" && tar -xf "$zip" -C "$HOME/.local/opt/air-eda" --strip-components=1 )
"$HOME/.local/opt/air-eda/air-eda"
```

**macOS (Intel)**
```sh
( zip=$(mktemp) && trap 'rm -f "$zip"' EXIT && curl -fsSL "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-macos-x64.zip" -o "$zip" && mkdir -p "$HOME/.local/opt/air-eda" && tar -xf "$zip" -C "$HOME/.local/opt/air-eda" --strip-components=1 )
"$HOME/.local/opt/air-eda/air-eda"
```

**Linux x64**
```sh
bash -o pipefail -c 'mkdir -p "$HOME/.local/opt/air-eda" && curl -fsSL "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-linux-x64.tar.gz" | tar -xzf - -C "$HOME/.local/opt/air-eda" --strip-components=1'
"$HOME/.local/opt/air-eda/air-eda"
```

**Windows x64 (PowerShell)**
```powershell
$zip = [IO.Path]::GetTempFileName(); try { Invoke-WebRequest -UseBasicParsing "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-windows-x64.zip" -OutFile $zip -ErrorAction Stop; tar.exe -xf $zip -C $env:LOCALAPPDATA; if ($LASTEXITCODE) { throw "tar failed ($LASTEXITCODE)" } } finally { Remove-Item -LiteralPath $zip -ErrorAction SilentlyContinue }
& "$env:LOCALAPPDATA\air-eda-windows-x64\air-eda.exe"
```

</details>

<details>
<summary><strong>Build & Run from Source</strong> (Rust + Node.js)</summary>

```sh
# Terminal 1: Rust API server (http://127.0.0.1:18080)
cd backend
cargo run --locked -p api-rs
```

```sh
# Terminal 2: WASM + Web editor (http://127.0.0.1:5174)
rustup target add wasm32-unknown-unknown
cd frontend/web
npm ci
npm run dev
```

Integration check:
```sh
cd frontend/web && npm ci && npx playwright install chromium
cd ../.. && bash scripts/test-projects.sh
```

</details>

See [Installation Docs](https://bolitecenv.github.io/air-eda-source/en/docs/installation/) for data directories, `AIR_EDA_DATA_DIR`, and `AIR_EDA_API_PORT`.

## Connect AI Agents (MCP)

1. Open the desktop app and select **MCP → Copy Codex settings (TOML)** (or **Copy connection settings (JSON)** for other stdio MCP clients).
2. Paste into `~/.codex/config.toml` (Windows: `%USERPROFILE%\.codex\config.toml`) and restart Codex.
3. Ask your agent to call `list_projects` on `air-eda-local`.

Full guide and tool list: [MCP & Agent Workflow](https://bolitecenv.github.io/air-eda-source/en/docs/ai-mcp/).

## Rust Workspace Architecture

All core design, routing, simulation, FDTD, and 3D STEP code lives in [`backend/`](backend/Cargo.toml):

| Crate | Role |
| --- | --- |
| `core-rs` | Schematic/PCB data model, hierarchy expansion, net classes, stackup, ERC / DRC |
| `board-engine-rs` | PCB geometry, A* autorouter, copper pours, Gerber / Drill output, parametric STEP export |
| `board-compute-rs` | WebAssembly (`wasm32-unknown-unknown`) board compute module |
| `circuit-sim-rs` / `sim-netlist-rs` | Built-in SPICE simulator (DC / AC / transient) and netlist extraction |
| `emc-fdtd-rs` | 3D FDTD electromagnetic, 2-port S-parameter, far-field, DC IR drop, and thermal solvers |
| `api-rs` | Local Axum/Tokio API, SQLite revision history, Git-friendly folder sync |
| `route-preview-rs` / `stroke-text-rs` | 45° route preview and shared Gerber/3D stroke text rendering |

## Sample Projects & Parts Libraries

- **Sample projects**: Downloadable ZIPs for a [2-stage RC filter](https://bolitecenv.github.io/air-eda-source/samples/rc-low-pass.air-eda.zip), [planar metal detector](docs/samples/metal-detector/README.md), and [1 GHz microstrip RF filter](docs/samples/rf-low-pass/README.md) (with an [interactive 3D FDTD viewer](https://bolitecenv.github.io/air-eda-source/en/#analysis)).
- **KiCad libraries & 3D STEP**: Starter parts work offline; full packs are available from [air-eda-libraries](https://github.com/bolitecenv/air-eda-libraries/releases) and official STEP models are fetched on demand from [kicad-packages3D](https://gitlab.com/kicad/libraries/kicad-packages3D) with SHA-256 verification. See [Parts Libraries Docs](https://bolitecenv.github.io/air-eda-source/en/docs/libraries/).

## Documentation

Full guides are published at **[bolitecenv.github.io/air-eda-source/en/docs/overview/](https://bolitecenv.github.io/air-eda-source/en/docs/overview/)**:

- [Quickstart](https://bolitecenv.github.io/air-eda-source/en/docs/quickstart/) · [Schematic, PCB & 3D](https://bolitecenv.github.io/air-eda-source/en/docs/editors/) · [Local Storage, Git & Cloud](https://bolitecenv.github.io/air-eda-source/en/docs/workspace/)
- [Circuit Simulation (SPICE)](https://bolitecenv.github.io/air-eda-source/en/docs/circuit-simulation/) · [DC, Thermal & 3D EM (FDTD)](https://bolitecenv.github.io/air-eda-source/en/docs/board-analysis/)
- [DRC, JLCDFM & Outputs](https://bolitecenv.github.io/air-eda-source/en/docs/drc-jlcdfm/) · [CAD Collaboration (SolidCraft)](https://bolitecenv.github.io/air-eda-source/en/docs/cad-collaboration/)

## License

- **AIR-eda source code**: [AIR-eda Source-Available License 1.0](LICENSE). Individuals may use, modify, and redistribute AIR-eda on their own behalf, including commercially. Corporate commercial use requires separate permission. Derivatives must identify AIR-eda as their source.
- **KiCad-derived libraries & 3D models**: **CC BY-SA 4.0 with the KiCad design exception** ([NOTICE.txt](backend/api-rs/src/local/kicad/NOTICE.txt) · [LICENSE-KiCad.md](backend/api-rs/src/local/kicad/LICENSE-KiCad.md)).
- **Bundled fonts**: See [backend/stroke-text-rs/data/NOTICE.md](backend/stroke-text-rs/data/NOTICE.md).
