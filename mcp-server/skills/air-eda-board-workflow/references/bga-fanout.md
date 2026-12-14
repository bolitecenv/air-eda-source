# BGA and fine-pitch fanout

Fan out before routing anything else near the package. Once traces surround a BGA, its
inner balls have no way out.

## Read the package first

- `get_board_pads` for the part: ball pitch, ball pad diameter, which balls carry which
  net, and which are unconnected. Use the world coordinates it returns.
- `get_design_rules_config`: via drill and diameter, via-to-pad and via-to-via
  clearance, minimum track width and clearance, and the layer count.
- The manufacturer's BGA guidance in the datasheet, when it gives a recommended escape.

## Choose the escape

| Ball pitch | Usual escape | Notes |
|---|---|---|
| 1.0 mm and up | Dogbone: short trace to a through via in the gap between four balls | Standard process; one track fits between vias |
| 0.8 mm | Dogbone with a small via (for example 0.2 mm drill / 0.4 mm pad) | Check via-to-pad clearance against the rules before committing |
| 0.65 mm and below | Via in pad (filled and capped), or HDI microvias | The gap between balls is usually too small for a standard via; this raises the board price |

Compute instead of guessing: a dogbone via sits at the centre of four balls, at distance
`pitch × √2 / 2` from each ball centre. It fits when that distance minus the ball pad
radius minus the via pad radius is at least the via-to-pad clearance. If it does not
fit, the board needs via in pad or HDI. Tell the user the choice and its cost impact
before placing any via.

## Plan the escapes with `plan_bga_fanout`

`plan_bga_fanout` with the BGA's `refdes` does the computation above for you and returns
one candidate; it writes nothing.

1. Call it with the default `style=auto`. It reports `dogbone_fit` for the rules' default
   and minimum via, and plans a dogbone for every connected ball that is not escaped yet,
   pointing away from the package centre.
2. If it returns `recommendation=via_in_pad`, no standard via fits between the balls.
   Explain the choice to the user (via in pad with filled and capped vias, a smaller via
   within the fabricator's limits, or HDI microvias) and its cost. Call again with
   `style=via_in_pad`, or with `via_diameter_mm` and `via_drill_mm`, only after they choose.
3. Read `skipped[]`: each ball left out names the copper or rule in the way. Report them;
   they are escaped by hand later, or after the blocking copper is moved.
4. Apply with `apply_board_candidate(candidate_id)` only when `preview.safe_to_apply` is
   true. If `blamed_pins` is returned, call again with `exclude_pins` set to it.
5. `get_design_stage` with `stage=fanout` to confirm the escaped count.

On a large board each preview inside the plan can take tens of seconds; tell the user
before calling it.

## Place escapes by hand

- Outer one or two rows of balls can usually escape on the top layer directly; give vias
  only to the balls that cannot.
- Dogbones in one quadrant point the same way (away from the package centre), so the
  channels between via rows stay open for inner-layer routing.
- Ground and power balls: a via per ball (or per adjacent pair) straight into the plane.
- Leave unconnected balls without vias.
- For balls `plan_bga_fanout` skipped, or a pattern it does not make, build each quadrant as one changeset of `add_via` and short `add_trace` operations,
  `preview_board_changeset` it, and apply the identical operations with `apply_changeset`
  only when the preview is safe. Guard every new ID against all board IDs.

## Via in pad

Before routing, choose the layer count and preset. Use `update_design_rules_config`
to set `jlcdfm_assembly_checks` and `via_in_pad_plan`. Choose `copper_filled_planarized`
for laser microvias, `epoxy_filled_capped` for other filled/capped vias, or `both`
when both operations are planned. Supply `physical_stackup` only from documented
fabricator data. Leave unknown thicknesses and finish unconfirmed.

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

## Check

`run_board_design_check` after each quadrant. Compare against the pre-fanout counts in
stage-gates.md; a new clearance or short is a regression to undo in one atomic
changeset, not to route around.
