---
name: air-eda-length-matching
description: Match DDR byte lanes, clocks and chip-to-chip paths in AIR-EDA. Use for serpentine tuning, native arcs, series termination, skew, branches, space recovery and post-edit regression checks.
---

# Tune connected signal paths

1. Determine endpoint pairs, grouping and tolerance from the interface specification and actual topology. Separate byte lanes and associated strobe groups, clock pairs and command/address groups as appropriate. Record package or via delay requirements. Do not group an entire bus by prefix or impose zero skew without a requirement.
2. Save a baseline using `save_project_version`. Require `get_board_connectivity` to show the target endpoints joined. Inspect branches, vias and series resistors. A short fragment can falsely appear to be the shortest member.
3. Use `get_board_routing_summary` for planar lengths. Include each section of an end-to-end series path once. Never sum every branch of a multidrop net. Verify arc lengths along the centreline, not the endpoint chord. Report unresolved path decomposition explicitly.
4. Reserve straight tuning space over an intact reference. Shorten an unnecessary detour on the longest member before adding length to every other member. Compute each deficit from the chosen target and remeasure after each change.
5. Use `match_lengths` only for a group whose individual nets represent whole paths. Pass explicit nets and tolerance. One millimetre is 10 canvas units. For a series path tune one section at a time to its current length plus the path deficit. Do not pass all sections as independent equal targets. Protect differential spacing and coupling. Inspect whether the emitted geometry actually uses arcs before describing it as rounded.
6. When space runs out, reconstruct a straight section in a freer channel, then retune. Prefer fewer, wider excursions with adequate spacing. Avoid repeated tiny corners or tightly coupled parallel folds. After dragging a branch or via inspect every incident endpoint on every layer.

Re-read lengths, connectivity, `run_board_design_check`, `run_board_integrity_check` and `run_validation`. Report each group's target, tolerance, measured spread, unmatched paths and opens. Equal planar lengths alone do not verify timing. Include layer velocities, vertical travel and package delays only when known.
