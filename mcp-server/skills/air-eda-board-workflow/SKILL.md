---
name: air-eda-board-workflow
description: Take a board from idea to fabrication files in AIR-eda through six gated stages — schematic, board rules, placement, BGA fanout, critical-first routing, DRC/DFM release. Read first for any new board or "continue my board" request, especially when the user is new to PCB design.
---

# AIR-eda board workflow

For concurrent design workers read skill://air-eda-parallel-design/SKILL.md before editing. Use a separate local MCP connection for each assignment.

For QRB2210 or SMARC processor modules, start with skill://air-eda-qrb2210/SKILL.md.
Read the relevant guides below on demand. Tool-only hosts can call `list_skills` and
`read_skill` with the skill name or URI. Use the current revision and reconnect
if `guidance.reconnect_required` is true. Apply the current project's constraints.

A board is built in six stages. Each stage ends with a **gate**: a check whose result
decides whether the next stage may start. Never start a later stage to make an earlier
gate's problem go away — a placement problem is not fixed by routing, and a schematic
problem is not fixed by placement.

| # | Stage | Detailed skill |
|---|---|---|
| 1 | Schematic | `skill://air-eda-schematic-capture/SKILL.md` |
| 2 | Board rules and constraints | `skill://air-eda-manufacturing-profile/SKILL.md` |
| 3 | Part placement | this skill, then `skill://air-eda-manual-routing/SKILL.md` for moves |
| 4 | BGA / fine-pitch fanout | `skill://air-eda-hdi-design/SKILL.md`, [references/bga-fanout.md](references/bga-fanout.md) |
| 5 | Routing, critical nets first | `skill://air-eda-power-integrity/SKILL.md`, `skill://air-eda-length-matching/SKILL.md`, `skill://air-eda-routing-recovery/SKILL.md`, `skill://air-eda-diff-pair-routing/SKILL.md`, `skill://air-eda-manual-routing/SKILL.md` |
| 6 | DRC, DFM and release | `skill://air-eda-release-gate/SKILL.md` |

Which issue codes belong to which gate: [references/stage-gates.md](references/stage-gates.md).
`get_design_stage` applies the same mapping.

## Working with a beginner

The user may not know PCB terms. They own the decisions; you own the procedure.

- Before stage 1, ask only for what the design cannot proceed without: what the board
  does, its main parts or interfaces, board size or enclosure limits, connector and
  mounting-hole positions, the manufacturer (default: JLCPCB), and whether assembly is
  wanted. Do not ask about anything you can read from the project or a datasheet.
- At each gate, report in plain language: what was checked, the counts, what passed,
  what is blocked and why it matters for the physical board. Show `render_schematic` or
  `render_board` when a picture explains it.
- Ask the user, never decide for them: layer count and cost trade-offs, via-in-pad or
  HDI processes (they raise the price), moving a locked connector or hole, waiving a
  warning, and anything that changes what the board does.
- Name each stage as an activity: `begin_project_activity` with a title such as
  "Stage 3: part placement", `update_project_activity` at each check, and
  `finish_project_activity` at the gate. After a passed gate, `save_project_version`
  with the stage name so the user can return to it.

## Finding the current stage

Call `get_design_stage` before starting and at every gate. It runs every check, sorts
each issue into the stage whose gate it belongs to, and returns each stage as `pass`,
`fail`, `unverified` or `not_applicable` with code counts, issues and a next action.

- `current_stage` is the earliest failing stage: resume there. Tell the user which stage
  that is and why. For "continue my board", never assume a stage from the request alone.
- `attention` lists stages that pass but still carry warnings or an open decision
  (likely differential pairs without a constraint, an unaccepted process). Report them;
  they do not block the next stage, but each needs a fix or a written reason.
- `get_design_stage` with `stage` returns every issue of that one stage.

## Stage 1 — Schematic

Follow the schematic-capture skill: plan pages with `get_hierarchy`, inspect every part
with `search_library` + `get_library_part` before adding it, arrange named blocks, wire
with `connect_nets`. Flag pins the datasheet leaves open with `set_no_connect`. Start
`set_component_provenance` (as `pending`) for critical parts — ICs, connectors, power
parts — so the evidence is collected while the datasheet is open.

**Gate:** `run_design_check` for every module and `run_validation` for the project show
no ERC errors. Each remaining warning has a written reason. Every part has a footprint
(`list_missing_footprints` is empty).

## Stage 2 — Board rules and constraints

Decide the rules before placing parts; changing them after routing means re-routing.

1. Read `get_design_rules_config`. Set the copper layer count with
   `set_board_layer_count` before selecting the process. Use `list_fabrication_profiles`
   to compare supported JLCPCB FR-4 stacks. Match the escape depth and pad geometry,
   then send the chosen `fabrication_profile` with `update_design_rules_config`.
   Applying a profile resets copper and via defaults. Include necessary overrides
   in the same update and keep the existing physical stack unless given replacement
   data. Specify `via_in_pad_plan` when the design needs it. For other processes,
   use the custom design rules and verify manufacturing limits separately.
2. Wide or special nets: `set_net_setting` (power trace width, via size).
3. High-speed intent, from the interface datasheet or standard:
   - differential pairs (USB, Ethernet, LVDS, MIPI, PCIe): `set_diff_pair_constraint`;
   - equal-length groups (DDR, parallel buses, RGMII): record the group's nets and
     tolerance with `add_design_rule` — `match_lengths` takes them later.
4. Mechanical intent: `set_board_keepout` (antenna, magnetic sensor, under-connector
   areas). Record decisions with `add_design_rule` so later work honours them.

**Gate:** `get_design_rules_config` shows the chosen preset and layer count;
`list_diff_pair_constraints` lists every pair the interfaces need; the length groups are
recorded. Tell the user the stackup the rules assume.

## Stage 3 — Part placement

Read `skill://air-eda-pcb-placement/SKILL.md` before placing or reorganizing parts.

1. `sync_board_from_schematic` with `apply=false`, review, then `apply=true`.
2. Outline: `set_board_outline` (rectangle) or `preview_board_outline` →
   `apply_board_outline` for other shapes.
3. Fixed parts and keepouts first: connectors, mounting holes, switches, enclosure-aligned
   LEDs, and sensors. Place them, `set_part_lock`, and declare mechanical/magnetic/RF
   keepouts with `set_board_keepout`. When an enclosure is designed in mechanical CAD (for
   example SolidCraft over MCP), exchange it as files instead:
   [references/mechanical-cad.md](references/mechanical-cad.md). Parts that need an exact
   mechanical 3D model (or whose height is unknown) can be modelled in SolidCraft from
   `get_footprint_geometry` and attached via `preview_footprint_model` →
   `contribute_footprint_model` as documented there.
4. Macro zone floorplan: call `get_pcb_territories` and assign each functional zone
   (power island, MCU core, high-speed corridor, I/O band, analog/RF) a contiguous,
   non-overlapping rectangle. Never split one power rail's ICs across opposite corners or
   block high-speed corridors with unrelated parts.
5. Main ICs and pin-facing orientation: place main ICs in their zones, inspect actual pin
   edges with `get_board_pads` and `analyze_board_placement` (`rotation_hints`), and align
   multi-IC I/O bands to minimize crossings between MCU and connectors. Leave room around
   a BGA for its fanout vias.
6. IC + satellite mini-clusters: treat `auto_place_parts` only as an initial seed. Place
   each IC's decoupling caps (≤ 2.5 mm from power pin), crystal loop (≤ 3.5 mm), inline
   ESD/series resistors (no U-turns), and pull-ups directly beside their owning IC — never
   as detached horizontal rows sorted by part type. Register each cluster with
   `set_placement_group` and `max_span_mm`.
7. Keep high-current loops (regulator input/output, switch node) short, and keep
   analog, RF, crystals and switching parts apart.

Moving a part that already has copper: `preview_part_move` first.

**Gate:** `get_design_stage` reports `placement` as `pass` (or `unverified` with each
warning explained), and `analyze_board_placement` confirms no far decoupling caps
(`decoupling_caps_far == 0`), no fragmented territory outliers/overlaps, and clean
placement groups. `BOARD_NET_UNROUTED` is a routing issue, so it does not fail this
gate. Show the user `render_board` and get agreement on connector, zone, and hole
positions before routing.

## Stage 4 — BGA and fine-pitch fanout

Before any other routing, give every BGA ball (and every dense QFN/LGA centre pad) its
escape: a short trace to a via between balls (dogbone) or a via in the pad. The choice
depends on pitch and cost; follow [references/bga-fanout.md](references/bga-fanout.md).
`plan_bga_fanout` plans the escapes of one BGA as a previewed candidate: it picks a
dogbone when a via fits between the balls and otherwise asks for the user's via-in-pad
decision.

**Gate:** `get_design_stage` shows every connected ball of every BGA escaped (its
`fanout` evidence lists `unescaped` pins per package), no new clearance error appears, and via-in-pad findings show matching saved processes and valid geometry.
Resolve every outstanding process warning before submission.

## Stage 5 — Routing, critical nets first

Route in this order; each later class has less room, so the most constrained go first.

1. **Planes.** Ground and main power planes: `add_pour` on the inner layers, then
   `stitch_pour_vias` (plan, review, apply). Differential pairs need an unbroken
   reference plane under them.
2. **Differential pairs** with `route_diff_pair`, each previewed first, accepted only by
   the diff-pair skill's two-part gate.
3. **Equal-length groups.** Route every net of the group completely, then
   `match_lengths` with the group's `nets` and `tolerance` (canvas units, 10 = 1 mm).
   Nets it reports as still short need room made by hand, not a looser tolerance.
4. **Clocks, resets and sensitive analog**, short and away from switching nodes.
5. **Power traces** at their `set_net_setting` width, for rails that are not planes.
6. **Everything else**: `auto_route` for the remaining nets, then fix what it reports
   unrouted by hand. `auto_route` output is a draft, never acceptance evidence.

Every manual change follows the manual-routing skill's observe → decide → change →
verify loop with `preview_board_changeset`.

**Gate:** `get_board_connectivity` shows every net complete; each saved differential
pair passes its two-part gate; each length group is within tolerance **and** fully
connected; `run_board_integrity_check` shows no new issue.

## Stage 6 — DRC, DFM and release

1. `run_board_design_check`: clearance, shorts, edge, silkscreen and DFM codes.
2. `run_board_integrity_check`.
3. `compare_jlcdfm` for the manufacturer's DFM view (approximate, read-only).
4. Finish critical-part provenance with primary evidence — never mark `verified` to
   clear the gate.
5. `export_gerber` (the fabrication gate), then `get_manufacturing_status` and report
   every stage it lists, including those still `unverified`.

**Gate:** the release-gate skill's three gates pass and every warning has a written
disposition. Never tell the user the board is ready because auto-route finished or one
check is clean.

For board logos and bitmap or vector legends, read skill://air-eda-silk-artwork/SKILL.md.

For editable PCB lettering and project variable legends, read skill://air-eda-pcb-text/SKILL.md.

Read skill://air-eda-editor-operations/SKILL.md before using native routing gestures, pour changes, guarded undo/redo or canonical library edits. Read get_edit_history again before each single-step undo or redo.
