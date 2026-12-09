---
title: MCP & Agent Workflow
description: Connect Codex, Claude Code, or Antigravity to the bundled air-eda-local MCP server.
---

The desktop app bundles the `air-eda-local` MCP server and its runtime. No separate Node.js installation or manual server command is required.

## Connect Codex

1. Open AIR-eda and choose **MCP → Copy Codex settings (TOML)** from the application menu.
2. Paste the block into your Codex user config and restart Codex:
   - macOS / Linux: `~/.codex/config.toml`
   - Windows: `%USERPROFILE%\.codex\config.toml`
3. Keep AIR-eda open and ask Codex to call `list_projects` on `air-eda-local`. It accesses the same local projects as the editor.

For Claude Code, Antigravity, or other stdio MCP clients, use **MCP → Copy connection settings (JSON)**. Copy the settings again if you move the app or change `AIR_EDA_API_PORT`.

## Available MCP tools

| Area | Example tools |
| --- | --- |
| Projects & history | `list_projects`, `get_project`, `save_project_version`, `begin_project_activity` |
| Schematic & modules | `add_component`, `connect_nets`, `create_module`, `extract_module`, `arrange_schematic` |
| Library & sourcing | `search_library`, `search_sourcing_candidates`, `export_jlcpcb_bom` |
| Placement & routing | `analyze_board_placement`, `place_part`, `auto_route`, `route_diff_pair`, `match_lengths`, `add_pour` |
| Simulation & solvers | `run_circuit_simulation`, `run_analysis`, `analyze_dc_distribution`, `show_analysis_result` |
| Verification & export | `run_board_design_check`, `compare_jlcdfm`, `export_gerber`, `export_jlcpcb_package`, `export_board_3d` |

## Bundled skills

The MCP server includes focused workflow skills:

- `air-eda-schematic-capture` — Hierarchical schematics and ERC
- `air-eda-pcb-placement` — Territory analysis and component placement
- `air-eda-manual-routing` / `air-eda-diff-pair-routing` — Critical and differential-pair routing
- `air-eda-board-workflow` / `air-eda-cpu-module` — Multi-layer board bring-up
- `air-eda-release-gate` — Pre-release DRC, JLCDFM, and Gerber checks
