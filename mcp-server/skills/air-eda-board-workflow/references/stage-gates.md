# Which issue codes belong to which gate

`run_board_design_check` reports every board issue at once. At an early stage most of
them are expected (nothing is routed yet), so judge each gate only by its own codes.
`get_design_stage` applies this mapping for you; an issue code not listed here is
counted in the release stage, so nothing is dropped. `BOARD_EDGE_CLEARANCE` and
`BOARD_KEEPOUT_VIOLATION` count as placement when a part breaks them and as routing when
a track or via does.

A code from an **earlier** stage that appears later is a regression: go back to that
stage instead of working around it.

## Stage 1 — Schematic

`run_design_check` / `run_validation`: every `ERC_*` error. `ERC_UNCONNECTED_PIN`
warnings are real omissions unless the pin is flagged with `set_no_connect`.
`SCH_SHEET_COMPLEXITY` and `SCH_DRAWING_OUTSIDE_PAGE` mean the page plan needs work.

## Stage 3 — Placement

Must be zero:

- `BOARD_COMPONENT_NOT_PLACED`, `BOARD_PART_UNKNOWN_COMPONENT`,
  `BOARD_DUPLICATE_PART_ID`, `BOARD_DUPLICATE_COMPONENT_REALIZATION`
- `BOARD_PART_FOOTPRINT_MISSING`, `BOARD_PART_INVALID_LAYER`
- `BOARD_PART_OVERLAP`
- `BOARD_PAD_OUTSIDE_OUTLINE`, `BOARD_OUTLINE_INVALID`
- `BOARD_KEEPOUT_VIOLATION` with `forbid_parts`

Must be explained to the user if present: `BOARD_PLACEMENT_GROUP_SPREAD` (decoupling too
far from its IC), `BOARD_EDGE_CLEARANCE` on a pad.

Expected and ignored at this stage: `BOARD_NET_UNROUTED`.

## Stage 4 — Fanout

Must not increase compared with the pre-fanout check:

- `BOARD_VIA_PAD_CLEARANCE`, `BOARD_VIA_VIA_CLEARANCE`, `BOARD_VIA_TRACK_CLEARANCE`,
  `BOARD_HOLE_CLEARANCE`, `BOARD_TRACE_PAD_CLEARANCE`, `BOARD_VIA_SHORT`,
  `BOARD_VIA_SIZE_RULE`, `BOARD_VIA_DRILL_TOO_LARGE`
- `DFM_VIA_TO_PAD` (a via close to, but not inside, a pad: solder can wick into it)
- `DFM_VIA_ANNULAR_RING`

Needs a user decision: `DFM_VIA_IN_PAD_PROCESS` (filled and capped vias cost extra) and
`MFG_HDI_VIA_PROCESS` (blind/buried/micro vias need sequential lamination).

## Stage 5 — Routing

Must be zero at the gate: `BOARD_NET_UNROUTED`, `BOARD_SHORT`, `BOARD_COPPER_SHORT`,
every `*_CLEARANCE` code, `BOARD_TRACK_TOO_THIN`, `BOARD_COPPER_OUTSIDE_OUTLINE`,
`BOARD_VIA_OUTSIDE_OUTLINE`, `BOARD_CONNECTIVITY_REGRESSION`, every
`SIGPAIR_*` error from `run_board_integrity_check`.

Clean up before stage 6: `BOARD_REDUNDANT_BRANCH`, `DFM_DANGLING_TRACE`,
`DFM_POUR_ONLY_STUB`, `DFM_POUR_NECK`.

## Stage 6 — Release

Everything above, plus: `BOARD_SILK_*`, `BOARD_SOLDERMASK_EXPANSION_INVALID`,
`DFM_TRACE_SPACING`, `DFM_PTH_ANNULAR_RING`, `DFM_CHECKS_DISABLED`, and every `MFG_*`
code (critical-part provenance, drill data, imported zones, artwork). The Gerber export
gate collects them all; its 422 blocker summary is the final list.
