---
name: air-eda-length-matching
description: Match DDR byte lanes, clocks and chip-to-chip paths in AIR-EDA. Use for serpentine tuning, native arcs, series termination, skew, branches, space recovery and post-edit regression checks.
---

# Tune connected signal paths

1. Determine endpoint pairs, grouping and tolerance from the interface specification and actual topology. Separate byte lanes and associated strobe groups, clock pairs and command/address groups as appropriate. Record package or via delay requirements. Do not group an entire bus by prefix or impose zero skew without a requirement.
2. Save a baseline using `save_project_version`. Require `get_board_connectivity` to show the target endpoints joined. Inspect branches, vias and series resistors. A short fragment can falsely appear to be the shortest member.
3. Use `get_board_routing_summary` for planar lengths. Include each section of an end-to-end series path once. Never sum every branch of a multidrop net. Verify arc lengths along the centreline, not the endpoint chord. Report unresolved path decomposition explicitly.
4. Reserve straight tuning space over an intact reference. Shorten an unnecessary detour on the longest member before adding length to every other member. Compute each deficit from the chosen target and remeasure after each change.
5. Use `match_lengths` only for a group whose individual nets represent whole paths. Pass explicit nets and tolerance. One millimetre is 10 canvas units. For a series path tune one section at a time to its current length plus the path deficit. Do not pass all sections as independent equal targets. Protect differential spacing and coupling. Use tangent native arcs for new meanders by default. Do not hand-build a zigzag, a chamfered accordion or a sampled polyline to close the deficit.
   - Run `inspect_length_tuning` before and after on the same nets. Compare native arcs and tangent breaks by net. Check turns between straight pieces even on a net that already has arcs. Review the rendered folds at the reported coordinates and check the two transitions into the original track.
   - If geometry was added without native arcs or introduced a sharp join, report it as unresolved and try a wider channel. Empty results or a missing inspection tool require direct inspection of saved trace bulges and endpoint tangents. Never infer smoothness from trace IDs or total length alone.
6. For full curved approaches on a single-layer unbranched route with one centred semicircular lt- meander, set `bezier: true` on `preview_length_smoothing`. Check both approaches in the rendered preview, including the via exits. The generator can change amplitude and turn count to preserve copper length. Inspect the saved geometry outside the tagged tuning window separately.

   For residual corners on an already tuned path use `preview_length_smoothing` with explicit tunable net names. It preserves individual copper lengths. Review affected nets, pair and reference-plane checks, new same-net spacing and pour necks, and the rendered geometry before using `apply_board_candidate`. Do not retarget fixed series sections or automatically include power ties that happen to carry lm- IDs. Reinspect after saving. Report remaining exceptions and any advisory findings.
7. When space runs out, reconstruct a straight section in a freer channel, then retune. Prefer fewer, wider excursions with adequate spacing. Avoid repeated tiny corners or tightly coupled parallel folds. After dragging a branch or via inspect every incident endpoint on every layer.

Re-read lengths, connectivity, `run_board_design_check`, `run_board_integrity_check` and `run_validation`. Report each group's target, tolerance, measured spread, unmatched paths and opens. Equal planar lengths alone do not verify timing. Include layer velocities, vertical travel and package delays only when known.

## Tune a selected interval

For a single straight or curved run use tune_trace_span with the saved trace_id, start at the user's click, and end at the cursor. Both points use board units. Use target_mm for the whole-net target or 0 for free drag. Set tolerance_mm, min_amplitude_mm, max_amplitude_mm, spacing_mm and radius_percent explicitly when specified. Prefer 100 percent radius for smooth reversals. Review the selected run, teeth, delta and available clearance. Repeat with commit_token from review_token. Re-read the resulting arc IDs, connectivity, actual lengths and DRC. For constructing a new approach see route_bezier in skill://air-eda-editor-operations/SKILL.md.
