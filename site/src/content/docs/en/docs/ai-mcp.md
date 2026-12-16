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

## Parallel design

Use a separate local MCP connection per agent. Bind each session to its project with `bind_agent_project`. On a shared board, assign separate net scopes and work in independent copies. Review each change set, check for conflicts and revalidate the merged layout. See the [parallel design workflow](https://github.com/bolitecenv/air-eda-source/blob/main/docs/parallel-design.md) (Japanese).

## Bundled skills

The MCP server includes focused workflow skills:

- `air-eda-schematic-capture` — Hierarchical schematics and ERC
- `air-eda-pcb-placement` — Territory analysis and component placement
- `air-eda-manual-routing` / `air-eda-diff-pair-routing` — Critical and differential-pair routing
- `air-eda-board-workflow` / `air-eda-cpu-module` — Multi-layer board bring-up
- `air-eda-release-gate` — Pre-release DRC, JLCDFM, and Gerber checks
- `air-eda-qrb2210` — QRB2210 SMARC EVT worked example with board-specific measurements
- `air-eda-manufacturing-profile` — Selecting a process and migrating existing rules
- `air-eda-hdi-design` — BGA escapes, stacked vias and reference planes
- `air-eda-length-matching` — DDR and inter-chip tuning with endpoint checks
- `air-eda-power-integrity` — Supply paths, copper necks and voltage drop
- `air-eda-routing-recovery` — Finding blocked endpoints and rerouting congested nets

## Updating the design skills

The desktop package contains the guides for that release. Reconnect `air-eda-local` after updating the app, or restart the AI client if it has no reconnect command. Automatic discovery depends on the client.

Skills over MCP clients discover entries with `skills/list` and `skills/get` and read their contents with `resources/read`. For a tools-only client, try this request.

> Check the AIR-EDA version with list_skills. Use read_skill to read air-eda-qrb2210, then read the relevant guides suggested by get_design_stage. Tell me what to check first on this board.

The `guidance.skills` field lists the guides for the selected stage. Cache by `guidance.revision`, the hash of all skill content and references. The top-level `revision` identifies the board. If `reconnect_required` is true, reconnect and refresh the cached guides.
