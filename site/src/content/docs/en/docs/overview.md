---
title: Overview
description: What AIR-eda is and what it includes.
---

AIR-eda is a local-first EDA that bundles schematic capture, multi-layer PCB layout, 3D viewing, SPICE simulation, board physics solvers, and manufacturing verification in a single application. Projects and revision history stay on your computer.

:::note[Stable · Source-Available]
The current stable release is `v0.2.0`. The long-term support release is `v0.1.50 LTS`. The source code is public on GitHub and free for individuals, including commercial work (corporate commercial use requires separate permission). See [LTS & License](/air-eda-source/en/docs/license/).
:::

![AIR-eda PCB layout editor](/air-eda-source/images/hero-pcb-2d.webp)

## Explore v0.2.0

Watch the [QRB2210 SMARC Board videos](/air-eda-source/en/#hero-showcase). Jump to [wiring and routing](../editors/), [history and restore](../workspace/), [parallel MCP design](../ai-mcp/) or [assembly and manufacturing files](../drc-jlcdfm/). The editor supports English, Japanese, Simplified Chinese and Traditional Chinese.

## Capabilities

| Area | Summary |
| --- | --- |
| **MCP / AI** | Ships with a bundled MCP server (`air-eda-local`) so Codex, Claude Code, and Antigravity can edit schematics, route traces, run DRC, and export 3D STEP. |
| **Circuit simulation** | Built-in `circuit-sim-rs` runs DC operating point, DC sweep, AC, and transient analyses inside the schematic editor. |
| **DC, thermal & 3D EM** | `emc-fdtd-rs` computes IR drop, steady-state temperature, 2-port S-parameters, and far-field patterns locally and overlays them on the PCB. |
| **DRC & JLCDFM** | Real-time DRC, approximate JLCPCB DFM profile inspection, and single-step Gerber / Drill / BOM / CPL export. |
| **CAD collaboration** | Pure-Rust STEP export, `.mech.json` constraints, and MCP enable board + enclosure iteration with 3D CAD tools such as SolidCraft. |
| **Pure Rust** | Built across 9 Rust crates and WebAssembly. No external SPICE, EM, or CAD kernels needed. |

## Next pages

- [Installation](/air-eda-source/en/docs/installation/)
- [Quickstart](/air-eda-source/en/docs/quickstart/)
- [MCP & Agent Workflow](/air-eda-source/en/docs/ai-mcp/)
