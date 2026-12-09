---
title: Rust Architecture
description: The 9-crate Rust workspace, WebAssembly compute layer, and integration check.
---

AIR-eda implements its data model, routing engine, DRC, SPICE simulator, 3D FDTD solver, and parametric STEP exporter across 9 Rust crates and WebAssembly—with no external ngspice, openEMS, or OpenCASCADE binaries.

## Rust workspace (`backend/Cargo.toml`)

| Crate | Responsibility |
| --- | --- |
| `core-rs` | Schematic/PCB data model, hierarchy expansion, net classes, stackup, ERC / DRC |
| `board-engine-rs` | PCB geometry, A* autorouter, copper pours, Gerber / Drill output, STEP export |
| `board-compute-rs` | `wasm32-unknown-unknown` board compute module for the browser editor |
| `circuit-sim-rs` | SPICE-compatible DC operating point, DC sweep, AC, and transient simulator |
| `sim-netlist-rs` | Schematic-to-SPICE netlist extraction, model resolution, and pre-run diagnostics |
| `emc-fdtd-rs` | 3D FDTD electromagnetic solver, 2-port S-parameters, far-field, DC IR drop, steady-state thermal |
| `api-rs` | Axum + Tokio local API server, SQLite revision history, Git-friendly folder sync |
| `route-preview-rs` | Interactive 45° route preview, pad attach, and obstacle avoidance |
| `stroke-text-rs` | Stroke font renderer shared between Gerber output and 3D view |

## Other directories

- `frontend/web` — TypeScript + Canvas / WebGL UI backed by `board-compute-rs` (WASM)
- `desktop` — Electron shell bundling the local API, solvers, MCP runtime, and SHA-256 verified updater
- `mcp-server` — stdio MCP server and workflow skills

## Integration check

```sh
cd frontend/web && npm ci && npx playwright install chromium
cd ../.. && bash scripts/test-projects.sh
```

Builds the API, WASM module, and web editor, edits and saves a board in a temporary SQLite database, restarts the API, and verifies state and revision history.
