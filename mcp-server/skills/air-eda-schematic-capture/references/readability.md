# Review and simplify an existing schematic

Use this workflow when a sheet is difficult to follow because every pin has a
net label, local circuits are scattered, or wire crossings obscure topology.
These are review criteria, not a promise that automatic arrangement produces a
finished drawing.

## Observe the actual drawing

Read `get_hierarchy`, `get_module`, and `get_schematic_sheet` for each affected
page. The latter returns `module` and `sheet`: `sheet.pin_anchors` contains world
coordinates for physical pins; `sheet.hierarchy.terminals` and
`sheet.hierarchy.instances[].ports` contain the resolved hierarchical anchors.
`sheet.symbols` contains local geometry, not world coordinates. After a move or
rotation, read the sheet again before choosing wire endpoints. Resolve missing
symbols from inspected library definitions before designing around their pins.

Call `render_schematic` before and after changes. It returns an inline PNG, its
canvas `viewport`, and unresolved/unplaced symbol warnings. Use a small
`viewport: {x, y, width, height}` for a close-up when labels or crossings are too
small to judge in the full-page image. `max_dimension` controls pixels, not
schematic geometry. This is a review rendering from API geometry, not a browser
screenshot; use a UI check if exact frontend appearance matters. Clients without
image support can still read the geometry but cannot complete visual review from
that alone.

Record baseline module net endpoints, ports, components and PCB state. A
readability-only change must preserve them. Record current check codes/counts so
pre-existing electrical or PCB issues are not mistaken for new problems.

## Choose a readable topology

Keep local circuits visible as wires: supply pin and bypass capacitor, resistor
and LED, feedback divider and its IC pin, or a connector and its local support
parts. Arrange repeated circuits with consistent row/column alignment. Use
labels for links between distant functional blocks when wires would crowd the
page; rails and high endpoint counts do not automatically justify pin labels.

Examples of decisions, not fixed templates:

- An LED matrix benefits from repeated resistor/LED chains, shared row/column
  trunks, and named ports at the boundary. Its grid is the circuit's topology.
- An MCU page should make supply/decoupling, debug connections, and boundary I/O
  readable together. Reserve space for refdes, values and pin names.
- A boost converter should show the input/inductor/switch/output path and the
  feedback divider locally. A remote supply label should not hide that path.

Use named `blocks` in `arrange_schematic` / `arrange_module_schematic` for initial
placement. Refine it against the actual pin geometry. Do not move all existing
parts unnecessarily when a local edit solves the problem.

## Author and preview the complete change

For simple physical-pin groups, `connect_nets` with repeated `net_name` entries
and `style="wire"` draws local groups joined by naming labels within the page.
This convenience command does not draw wires to module or instance ports.
`connect_module_endpoint` records typed endpoints; it is not a substitute for
visible wire geometry on an authored sheet.

For deliberate trunks, hierarchy wiring or complete label cleanup, submit a
`patch_module_layout` operation through `preview_project_changeset`, then apply
that exact ChangeSet with `apply_changeset`. Relevant operation fields are:

```json
{
  "op": "patch_module_layout",
  "module_id": "<inspected module id>",
  "components": {"<component/view id>": {"x": 0, "y": 0, "rotation": 0}},
  "labels": {},
  "wires": [{"id": "<unique wire id>", "points": [{"x": 0, "y": 0}, {"x": 20, "y": 0}]}]
}
```

Coordinates above illustrate syntax only. Use inspected world anchors. In the ChangeSet operation, supplied layout collections replace their whole
collection: preserve every unrelated entry. The standalone `patch_module_layout`
tool instead merges placement/label maps and does not expose authored wires; do
not confuse these two interfaces. Include intentional label/style changes and placements with the complete
wire replacement in the same candidate. Clear unwanted automatic labels with
`label_nets: []` and preserve any intentional free labels. Use current tool schemas for supported
fields; do not recreate deprecated `routes` or `wire_links`.

Drawn geometry is electrical truth. Wire ends touching another wire make a
junction; interior/interior crossings do not. Avoid ambiguous crossings at pins.
A free net label joins equal names on the same page; equal hierarchy port names
alone do not join terminals. Read the returned junctions and net membership,
not just whether lines appear to touch. Prefer orthogonal runs with distinct
trunk levels and room for text. Keep annotation wires out of electrical wiring.

For presentation-only edits, require a safe preview with no connectivity changes
(`pin_net_changes`), no new errors/regressions, and unchanged PCB geometry. If
preview reveals changed endpoints, correct the candidate from the unchanged
baseline. Do not apply an electrically different circuit just because it looks
cleaner.

## Verify and report

Run `run_design_check` with each affected `module_id` and `run_validation` for
the project. Render each page and inspect close-ups of dense areas; fix missing
junctions, overlapping names, and unintended crossings. A long-wire readability
warning may be appropriate for a coherent local bus; record that reason instead
of converting every endpoint to a label to silence the warning. Real dangling
ends must be repaired, including near misses at typed ports.

Save, reload, and re-read the sheet/module. Compare endpoint membership, parts,
ports and PCB against the baseline. Record what changed, visual and electrical
checks, and unresolved warnings. Finish the project activity with that outcome.
