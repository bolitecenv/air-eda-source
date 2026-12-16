<div align="center">

<img src="logo/air-eda-mark.svg" alt="AIR-eda logo" width="68" height="68" />

# AIR-eda

**AI-Native EDA — Open-Source Local EDA Built in Rust**

[Website](https://bolitecenv.github.io/air-eda-source/en/) · [Docs](https://bolitecenv.github.io/air-eda-source/en/docs/overview/) · [Releases](https://github.com/bolitecenv/air-eda-source/releases) · [日本語](README.ja.md)

[![Status: Stable](https://img.shields.io/badge/status-stable-1b4d3e?style=flat-square)](https://github.com/bolitecenv/air-eda-source/releases)
[![Built in Rust](https://img.shields.io/badge/built%20in-Rust%20%2B%20WASM-343e39?style=flat-square)](backend/Cargo.toml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-247452?style=flat-square)](LICENSE)

[![Indexed on TensorBlock MCP Index](https://mcp-index.tensorblock.co/v1/servers/github-bolitecenv-air-eda-source-af73ff87/badge.svg)](https://www.tensorblock.co/mcp/servers/github-bolitecenv-air-eda-source-af73ff87)

**[Watch the QRB2210 SMARC Board demo](https://bolitecenv.github.io/air-eda-source/en/#hero-showcase)**

<a href="https://bolitecenv.github.io/air-eda-source/en/#hero-showcase"><img src="site/public/images/qrb-board.webp" alt="Watch the eight-layer QRB2210 SMARC Board in AIR-eda" width="820" /></a>

</div>

AIR-eda brings schematic capture, PCB layout, 3D inspection and manufacturing exports into one local app. Run SPICE, DC, thermal and 3D FDTD simulations offline. Your projects and edit history stay on your machine.

> **v0.2.0** — Features and file formats may evolve. macOS packages are Developer ID signed and notarized; Windows installers are not yet publisher-signed.

## QRB2210 SMARC Board walkthrough

Follow an eight-layer board across 18 schematic sheets. All three videos include English narration and captions.

| Video | Length | What you'll see |
| --- | ---: | --- |
| [Board tour](https://bolitecenv.github.io/air-eda-source/videos/qrb-overview.mp4) | 0:40 | Navigate the sheet hierarchy, highlight copper layers and inspect the board in 3D. |
| [Schematic, ERC and history](https://bolitecenv.github.io/air-eda-source/videos/qrb-schematic.mp4) | 1:32 | Place a capacitor on the reset sheet, wire both pins, run electrical checks and restore an earlier state. |
| [PCB layout and manufacturing](https://bolitecenv.github.io/air-eda-source/videos/qrb-board.mp4) | 1:59 | Configure routing, run DRC, DFM and PCBA checks, then export Gerbers, drills, a BOM and placement data. |

### Restore a wiring change

[Jump to History at 1:01](https://bolitecenv.github.io/air-eda-source/videos/qrb-schematic.mp4#t=61.5) to see how to remove two wires while keeping the capacitor on a training copy.

1. Select the grouped icon in **History** at the bottom of the editor. Open **Details** to review both connections.
2. Select **Before this change** and review the restore scope. It includes all later edits, including manual and API changes.
3. Choose **Restore this state**. The restore creates its own history entry. Returning to the state just before that entry brings both wires back.

## Design and verification

- **[Hierarchical schematics](https://bolitecenv.github.io/air-eda-source/en/docs/editors/)** — Pin the sheet navigator, search by reference and compare layout proposals before applying them. In v0.2.0, edits preserve hierarchical bus bit selections and PCB net assignments.
- **[PCB layout and artwork](https://bolitecenv.github.io/air-eda-source/en/docs/editors/)** — Set bend radii and place silkscreen images on either side. Transfer supported two- and four-layer color designs to EasyEDA Pro. On six or more layers, color is for preview only.
- **[Fabrication and assembly](https://bolitecenv.github.io/air-eda-source/en/docs/drc-jlcdfm/)** — DRC checks project rules. DFM compares the board with an approximate JLCPCB profile. PCBA flags issues such as unverified part orientations and paste openings. Export the fabrication ZIP, BOM and placement CSV separately.
- **[AI edits and history](https://bolitecenv.github.io/air-eda-source/en/docs/workspace/)** — Turn on **Follow** to see where an agent is editing. Use [separate MCP sessions](https://bolitecenv.github.io/air-eda-source/en/docs/ai-mcp/) to divide work by board or net and review changes for conflicts before merging.

## Architecture

<img src="site/public/diagrams/architecture-en.svg" alt="AIR-eda Pure Rust Architecture" width="960" />

## In Action

| 3D View (Pure-Rust STEP + KiCad 3D) | Built-in SPICE Simulation |
| :---: | :---: |
| <img src="site/public/images/hero-pcb-3d.webp" alt="AIR-eda 3D view" width="460" /> | <img src="site/public/images/circuit-sim-waveform.webp" alt="Built-in SPICE AC sweep" width="460" /> |
| **PCB editor** | **Edit history** |
| <img src="site/public/images/hero-pcb-2d.webp" alt="PCB layout" width="460" /> | <img src="site/public/images/qrb-history.webp" alt="History of wiring changes to the reset switch" width="460" /> |
| **JLCPCB DFM Check** | **ECAD × MCAD (SolidCraft × AIR-eda)** |
| <img src="site/public/images/jlcdfm-check.webp" alt="JLCPCB DFM Check" width="460" /> | <img src="site/public/images/solidcraft-collab.webp" alt="SolidCraft and AIR-eda" width="460" /> |

## AI & CAD Workflow (MCP)

<img src="site/public/diagrams/workflow-en.svg" alt="AI-native ECAD and MCAD workflow loop" width="960" />

1. Open AIR-eda and choose **MCP → Copy Codex settings (TOML)** (or **Copy connection settings (JSON)** for Claude Code / Antigravity).
2. Paste into `~/.codex/config.toml` (`%USERPROFILE%\.codex\config.toml` on Windows) and restart.
3. Ask your agent to call `list_projects` on `air-eda-local`. ([Full MCP guide →](https://bolitecenv.github.io/air-eda-source/en/docs/ai-mcp/))

[GUI and MCP comparison with PCB text examples (Japanese)](docs/gui-mcp-parity.md) · [Tool inventory](docs/gui-mcp-inventory.md)

[Parallel PCB design with local MCP clients (Japanese)](docs/parallel-design.md) · [Agent Skill](mcp-server/skills/air-eda-parallel-design/SKILL.md)

## Download

Get the desktop installer (bundles local solvers + MCP runtime) from **[GitHub Releases](https://github.com/bolitecenv/air-eda-source/releases)**:

| OS | Installer | Launch |
| --- | --- | --- |
| **macOS** | `air-eda-desktop-macos-arm64.pkg` / `x64.pkg` | Run PKG → open **AIR-eda** in Applications |
| **Windows** | `air-eda-desktop-windows-x64.exe` | Run installer → open **AIR-eda** from Start |
| **Linux** | `air-eda-desktop-linux-x64.deb` | `sudo apt install ./air-eda-desktop-linux-x64.deb` |

<details>
<summary>Standalone CLI / Browser Edition (no Rust or Node.js required)</summary>

Opens `http://127.0.0.1:18080/` in your default browser. Stop with `Ctrl+C` before launching the desktop app.

```sh
# macOS (Apple Silicon)
( zip=$(mktemp) && trap 'rm -f "$zip"' EXIT && curl -fsSL "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-macos-arm64.zip" -o "$zip" && mkdir -p "$HOME/.local/opt/air-eda" && tar -xf "$zip" -C "$HOME/.local/opt/air-eda" --strip-components=1 )
"$HOME/.local/opt/air-eda/air-eda"
```

```sh
# Linux x64
bash -o pipefail -c 'mkdir -p "$HOME/.local/opt/air-eda" && curl -fsSL "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-linux-x64.tar.gz" | tar -xzf - -C "$HOME/.local/opt/air-eda" --strip-components=1'
"$HOME/.local/opt/air-eda/air-eda"
```

```powershell
# Windows x64 (PowerShell)
$zip = [IO.Path]::GetTempFileName(); try { Invoke-WebRequest -UseBasicParsing "https://github.com/bolitecenv/air-eda-source/releases/latest/download/air-eda-windows-x64.zip" -OutFile $zip -ErrorAction Stop; tar.exe -xf $zip -C $env:LOCALAPPDATA; if ($LASTEXITCODE) { throw "tar failed ($LASTEXITCODE)" } } finally { Remove-Item -LiteralPath $zip -ErrorAction SilentlyContinue }
& "$env:LOCALAPPDATA\air-eda-windows-x64\air-eda.exe"
```

</details>

<details>
<summary>Build & Run from Source (Rust + Node.js)</summary>

```sh
# Terminal 1: API (127.0.0.1:18080)
cd backend && cargo run --locked -p api-rs

# Terminal 2: WASM + Web UI (127.0.0.1:5174)
rustup target add wasm32-unknown-unknown
cd frontend/web && npm ci && npm run dev

# Integration test
bash scripts/test-projects.sh
```

</details>

## Documentation & Samples

| Topic | Links |
| --- | --- |
| **Getting Started** | [Overview](https://bolitecenv.github.io/air-eda-source/en/docs/overview/) · [Installation](https://bolitecenv.github.io/air-eda-source/en/docs/installation/) · [Quickstart](https://bolitecenv.github.io/air-eda-source/en/docs/quickstart/) |
| **Design & Libraries** | [Schematic / PCB / 3D](https://bolitecenv.github.io/air-eda-source/en/docs/editors/) · [KiCad Libraries](https://bolitecenv.github.io/air-eda-source/en/docs/libraries/) · [Local & Git Sync](https://bolitecenv.github.io/air-eda-source/en/docs/workspace/) |
| **Solvers & Verification** | [SPICE](https://bolitecenv.github.io/air-eda-source/en/docs/circuit-simulation/) · [DC / Thermal / 3D FDTD](https://bolitecenv.github.io/air-eda-source/en/docs/board-analysis/) · [DRC, DFM & PCBA](https://bolitecenv.github.io/air-eda-source/en/docs/drc-jlcdfm/) |
| **Fabrication** | [Manufacturing profiles and submission checks (Japanese)](docs/fabrication-profiles.md) |
| **CAD & Samples** | [SolidCraft Co-Design](https://bolitecenv.github.io/air-eda-source/en/docs/cad-collaboration/) · [Sample ZIPs](https://bolitecenv.github.io/air-eda-source/en/docs/samples/) · [Interactive RF Viewer](https://bolitecenv.github.io/air-eda-source/en/#analysis) |

## License

**Individuals and companies can use this source commercially.** Choose [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE) for AIR-eda's original code, documentation, MCP tools and Skills. Follow the chosen license when redistributing. Boards and manufacturing files need no AIR-eda credit merely because you designed them with the editor.

The [new terms](LICENSE) cover this revision and distributions made under them. Existing [v0.2.0](https://github.com/bolitecenv/air-eda-source/blob/v0.2.0/LICENSE) and [v0.1.50 LTS](https://github.com/bolitecenv/air-eda-source/blob/v0.1.50/LICENSE) downloads keep the licenses shipped with them.

- The name, logo and app icon are covered by [LICENSE-BRAND](LICENSE-BRAND). Use your own branding for a distributed fork.
- See [ATTRIBUTION.md](ATTRIBUTION.md) and [third-party licenses](THIRD-PARTY-LICENSES.txt) for material with separate terms.
- **KiCad libraries & 3D models**: **CC BY-SA 4.0 with the KiCad design exception** ([NOTICE](backend/api-rs/src/local/kicad/NOTICE.txt) · [LICENSE-KiCad](backend/api-rs/src/local/kicad/LICENSE-KiCad.md)).
- **Bundled fonts**: [backend/stroke-text-rs/data/NOTICE.md](backend/stroke-text-rs/data/NOTICE.md).
