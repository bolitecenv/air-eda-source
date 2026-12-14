---
name: air-eda-release-gate
description: Decide whether an AIR-eda board is ready for fabrication — the three release gates, provenance blockers, sourcing, and what never counts as readiness evidence.
---

# AIR-eda release gate

## The three gates

All three must pass; none substitutes for another.

1. `run_validation` — ERC + DRC on the project.
2. `run_board_design_check` — copper clearance, shorts, edge clearance, placement
   overlap, track widths, unrouted connections, manufacturing DRC.
3. `export_gerber` — collects every board-design-check source and rejects any error,
   including unrouted nets and critical-part provenance. A blocked export returns HTTP 422
   with a blocker summary by code.

Warnings still need a written disposition.

## Submission requirements

Set `via_in_pad_plan` to match the laser or resin fill process and use
`via_in_pad_tolerance_mm` for the radial design budget. Review the results
with `get_via_in_pad_processes`. Each drill must be inside its same-net pad
with the specified filling and capping. Resolve geometry failures individually.

With an HDI preset, specify `hdi_enig_requirements` for the design build-up
or supply the physical stackup. Existing physical data must pass the checks.
Run the full checks and use a non-preview Gerber export. Keep the requirements,
inspection report and SHA256SUMS together with the CAM files. The final
status covers design submission only.

## Blockers that are not routing problems

- **Provenance:** a critical part blocks checks and export until every evidence field is
  present and both verifications are `verified` (`set_component_provenance`). Keep them
  `pending` until the primary datasheet pin map **and** manufacturer land pattern are
  reviewed. Never set `verified` to clear the gate.
- **Differential pairs:** each saved constraint must pass the two-part gate in
  `skill://air-eda-diff-pair-routing/SKILL.md`.
- **Drill data:** missing PTH hole metadata or a non-cardinal oval slot blocks export as
  `MFG_PTH_DRILL_UNSUPPORTED`; a hole is never silently omitted.

## Sourcing and assembly

- `get_project_sourcing` → `search_sourcing_candidates` → `set_project_sourcing` with
  `apply=false`, then the same selections with `apply=true`. Revisions are strings; a
  changed project returns 409.
- `export_jlcpcb_bom` rejects incomplete mappings unless `draft=true`. Catalog stock and
  prices are unverified.
- `export_placement` coordinates are footprint-body centres in mm, Y-up. Package zero
  angles still need assembly review.

## Never claim readiness from

- a completed `auto_route` or a successful write;
- a clean generic DRC alone;
- matched lengths without endpoint connectivity;
- a supplier selection or BOM export (not DFM, availability, or CPL certification).

Report unresolved constraints as blockers, with their codes and counts.
