---
name: air-eda-routing-recovery
description: Recover congested AIR-EDA routes while protecting complete nets, endpoint alignment, shorts, reference planes and lengths. Use for stalled A*, rip-up, blocked BGA exits, hybrid routing and zigzag reduction.
---

# Recover routes from the remaining endpoint pairs

Record `get_board_connectivity`, `get_board_routing_summary`, `run_board_design_check` and `run_board_integrity_check`. Save the good revision with `save_project_version`. Identify protected hand routes, locked objects, differential pairs, tuned groups and existing violations by location. Keep the same denominator for all comparisons.

- Group open connections by shared physical obstruction. With `inspect_board_region` and `probe_board_route_geometry`, test pad exits, available layers, via landing space, the channel and the destination independently. Solve an inaccessible endpoint before searching a longer middle route.
- Reserve the expensive paths first. Keep working manual escapes, clocks and pairs fixed. For a blocked corridor compare another exit, a staggered transfer and a small reroute of the blocking nets together. Inspect plane cutouts and pad clearance after each trial.
- `auto_route` can replace traces and vias on selected nets. Pass explicit nets in A* mode. Exclude any net whose hand-routed section cannot be replaced. Use a previewed local edit instead. For a long asynchronous run poll `get_route_progress`, then re-read the persisted board. Do not use direct mode to make an open count disappear.
- Compare candidates on identical geometry. Reject new shorts, endpoint gaps, clearance failures, broken references or lost protected connections. Rank surviving candidates by completed endpoint pairs, then via count, unnecessary direction reversals and length. Inspect short S turns separately from intentional tuning. Replacing two corners with a straight or 45-degree approach must preserve the centreline junction and branch connectivity.
- If no candidate improves the result, report the smallest blocking set and which constraint fails. Evaluate placement, process or clearance changes separately, within the user's scope. Never hide open connections by removing pads or changing net membership.

Verify the saved revision after combining improvements. A candidate with fewer remaining opens and another with smoother copper can conflict when combined. Repeat the checks on the merged geometry. Count required vs connected segments and complete vs total nets separately.
