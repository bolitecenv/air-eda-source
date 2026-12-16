---
name: air-eda-schematic-capture
description: Draw or edit an AIR-eda schematic — add parts, wire nets, use hierarchical modules, and replace pin maps — through the air-eda MCP tools. Use before any schematic mutation.
---

# AIR-eda schematic capture

## Start every session

1. `ensure_project` with the task's `project_id`. Preserve existing projects; only a
   task that names a new `project_id` gets a new project.
2. `get_design_rules` (pass `project_id` to include that project's recorded rules). It is
   the canonical house style; this skill only summarises how to apply it.

3. `begin_project_activity` with a meaningful task title. Edit the requested project
   directly and apply validated changes incrementally without per-edit confirmation.
   Use `update_project_activity` for analysis/validation progress and
   `finish_project_activity` when done. A stopped/stale activity must not be bypassed;
   re-observe before starting new work. Working copies are for user-requested alternatives.

## Inspect before you mutate

- Library parts: `search_library`, then `get_library_part` for the exact pin map. Never
  guess pin numbers, pin names, or footprints.
- Footprints: `search_footprints` / `get_footprint_geometry`. KiCad `Library:Name` refs
  give the most accurate pads.
- Hierarchy: `get_hierarchy` and `get_module` before any module edit. Module ports are
  typed (direction, signal type, width). Cross-module wiring is explicit
  (`connect_module_endpoint`); matching names never connect modules.

## Inspect and improve readability

Use `get_schematic_sheet` for resolved physical-pin and hierarchy-port coordinates,
then `render_schematic` for a whole-page image and close-ups before/after editing.
For an existing cluttered or label-heavy drawing, read
[the readability workflow](skill://air-eda-schematic-capture/references/readability.md).
It covers authored wire geometry, atomic preview, connectivity preservation, and
visual verification; named blocks alone are only the initial arrangement.

## Build the sheet

0. Plan pages **before adding parts or drawing wires**. A simple circuit can stay on one
   sheet. For larger designs, use a top-level overview and child module pages for power,
   MCU/control, and each interface. Keep an IC with its decoupling, clock, reset and
   termination parts; do not split by component type or arbitrary counts.
   Inspect `get_hierarchy`/`get_module`, then use `create_module`, typed ports,
   `instantiate_module`, and explicit `connect_module_endpoint` connections. Add parts to
   their intended page with `add_module_component`. Power/GND also need explicit
   cross-module endpoints; matching labels alone never connect pages.
   Existing wired or unwired components can use `preview_module_extraction` → `extract_module`.
   Inspect the moved/split drawing counts and boundary ports; require `connectivity_preserved`
   and `board_geometry_preserved`. Apply the identical request with `expected_fingerprint`
   equal to the returned `source_fingerprint`. Stale previews are rejected. Do not delete
   wires or labels to bypass a rejected migration. Saved placement territories currently
   need a separate migration and are rejected without mutation.
1. Use the exact `id` from `search_library.items[]` as `symbol_ref` for `add_component`, `add_module_component`, and batch additions. For example, the library part `device_r` can have the project instance ID `r1` and reference designator `R1`. Inspect that library ID with `get_library_part` before placing it.
2. `arrange_schematic` (top) or `arrange_module_schematic` (child page) with `blocks`:
   each entry has `name` and `component_ids` in reading order. Include every physical
   component on that page exactly once; all symbol units follow. Group an IC and its
   local support parts together. Blocks wrap at the paper width; omitted blocks use
   the legacy part-role layout. Existing placements remain unless `replace=true`.
   Inspect the result and refine local pin geometry with `patch_module_layout`.
3. Connect with `connect_nets` for atomic batches (one undo step; a bad pin leaves the
   project unchanged) or `connect_net` for one net.
4. Prefer **wires within functional blocks**, including local power/ground, dividers,
   RC filters and decoupling. Use **labels between blocks** or for genuinely long/crowded
   connections. A rail name or more than four pins is not a reason to label every pin.
   A single net can contain several wired groups: repeat its `net_name` in `connect_nets`
   with `style="wire"` and each group's pins. Each group gets one naming label, so the
   groups in the same module connect by name while local topology remains visible. For example, wire U1's
   supply pin to C1 locally and U2's supply pin to C2 locally in two +3V3 entries, using
   inspected pin numbers. Do not send all four pins as one sheet-spanning wire chain.
   `SCH_NET_SHOULD_BE_LABELED` calls for shorter local connections or labels between
   blocks, not automatic whole-net conversion with `set_net_style`.
   Label direction is automatic: a label reads away from its part, so a pin pointing left
   gets a left-reading label (text left of the anchor). Do not add calls to orient labels.
   After rotating or flipping a part, re-check `layout.label_mirrors` in `get_module`; if a
   label now reads back over the body, pass the corrected whole set as `label_mirrors` to
   `patch_module_layout`.
5. Unused pins: mark every pin the datasheet leaves open (NC, unused GPIO, spare gates) with
   `set_no_connect` in one batch. `ERC_UNCONNECTED_PIN` then lists only real omissions;
   never flag a pin just to clear the warning.
6. `run_design_check` after every schematic edit, passing `module_id` for each child
   page; run `run_validation` for the whole project. Review `SCH_SHEET_COMPLEXITY`
   above 40 components or 200 pins and `SCH_DRAWING_OUTSIDE_PAGE`. These are review
   triggers, not automatic cuts: split independent functions or document a coherent
   single-block exception. Do not clear them by labelling every pin or enlarging paper.

## Pin-map or footprint replacement

- Record the approved primary-source mapping first (datasheet revision and table).
- Apply the component replacement and the net-pin remap atomically.
- `sync_board_from_schematic` with `apply=false` first; inspect the changed parts, then
  apply. Validate before any routing.
- Build a custom footprint only from the manufacturer land-pattern / package drawing; never
  adapt a visually similar package.

## Critical-part provenance

`set_component_provenance` records primary-document review. Keep a field `pending` until
the primary evidence exists — never mark a part verified just to clear the gate. A
document mapping an MPN to a package code proves package identity only, not the pin map
or the land pattern.

When the schematic is ready for layout, continue with
`skill://air-eda-manual-routing/SKILL.md`.

Use list_sheet_annotations and edit_sheet_annotations for free text and grouping boxes. Preserve wire annotations. For pin, pad and primitive edits use get_editor_library and edit_library_items only after confirming library scope. See skill://air-eda-editor-operations/SKILL.md.

## Organize and verify a schematic

- After placing parts, before authoring local wires, inspect `check_schematic_quality`. For a large design use `group_interface_ports` first on the top module, then with an exact instance_id. DDR channels, SDIO, USB and other families are display groups. Check every link's net and peer, especially mixed groups. Grouping creates no electrical connection.
- For an existing board, use a working copy and capture its schematic endpoints and board first. Call `preview_schematic_layout` with project_id for the whole hierarchy or add module_id for a single sheet and coordinates. Review the page size, occupied area, overlaps, outside, issues_before/after, changed_connections and skipped sheets. For authored orthogonal wires compare routing_before and routing_after (length, crossings and vertices). Inspect branch points, fixed annotations and all four instance edges, including the automatic top supply and bottom ground. Review skipped or diagonal routes manually. Never remove wires just to make packing possible.
- Apply only a reviewed safe result. Pass preview_id as expected_preview to `arrange_schematic_smart` with identical scope, or to `compact_module` with the same module_id. Compact the parent to resize its child instance boxes. If stale, read the project again and preview again. Stop on any connectivity or PCB difference.
- Inspect the editor at normal zoom and page fit. Check titles, pin names, passive values, label direction, rails, connector groupings and decoupling proximity. Run the whole schematic and per-module design checks, compare all endpoints and PCB to the baseline, and report any retained pages. A safe preview is not a manufacturing check.

### Organizing large schematics

Use `get_sheet_navigation` to read the root, current order and per-sheet hierarchy ERC counts. Inspect the relevant sheets with `get_module` and `render_schematic`. Treat `suggest_sheet_folders` as a name-based draft. Check functional intent and preserve manual groupings unless asked to reorganize them. Keep uncertain sheets unfiled.

To save a requested organization, call `set_sheet_navigation` with project_id, expected_revision (the unchanged revision string) and navigation shaped as `{"folders":[{"name":"Power","module_ids":["pmic"]}],"unfiled":["misc"]}`. Include each non-root module definition once, irrespective of instance count. On conflict, read again and reconcile changes before writing. Verify the saved order. These folders change only navigation. Never edit electrical hierarchy or PCB placement to organize a list. Run full design checks separately.
