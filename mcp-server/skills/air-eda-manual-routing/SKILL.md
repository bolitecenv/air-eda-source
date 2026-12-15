---
name: air-eda-manual-routing
description: Place parts and route PCB copper by hand in AIR-eda with the preview-then-apply gate, a baseline issue ledger, and clearance arithmetic. Use for any manual trace, via, move, or pour change.
---

# AIR-eda manual routing

Every board change runs one loop: **observe → decide → change → verify**. A rejected
atomic change leaves the board untouched: inspect the reported collision, revise one
route, and retry. Never compensate with unrelated copper.

## Observe

- Re-read the affected pads and copper immediately before each change: `get_board_pads`
  (world coordinates are ground truth) and `inspect_board_region` with the bbox. Pin
  numbers, pad coordinates, rotation, and imported pad sizes are never reusable
  assumptions.
- `BoardPart.x/y` is the courtyard origin, not the component centre. Resolve every moved
  pad's world coordinate from footprint size, pad centre, flip, and rotation.
- Enumerate every live pad on a scalar net before proposing its route; never infer the
  endpoint count from the nearest pair.
- Inspect each proposed corridor once **without** a net filter: vias interact with every
  layer. Plated and shield pads are obstacles on every copper layer.
- A physical endpoint is `component_path + pin + resolved pad rectangle/side`.

## Decide

Keep an obstacle-envelope ledger before routing a critical segment or via. Work it with
[references/clearance-arithmetic.md](references/clearance-arithmetic.md).

- Reject any same-layer segment intersection with foreign copper first, then compute the
  clearances.
- Test every proposed segment against the raw, untruncated region trace list. A long shelf
  can cross fanout that looks outside the endpoint cluster.
- Use `probe_board_route_geometry` to calculate arbitrary via/surface-segment clearances,
  or to check all segments and vias of a proposed route. Pass the revision from the
  observation; reuse both returned `revision` and `geometry_revision` for later probes.
  A changed project or resolved footprint library is refused. The tool checks all
  resolved pad/track/via obstacles, including inner layers and physical copper strokes;
  its optional `allowed_bbox` checks proposed points and never hides outside obstacles.
  Counts include every obstacle even when nearest witnesses are truncated. Pads use
  conservative rotated rectangles: a negative pad margin can be conservative for a
  round pad, but zero negative margins never proves a route legal or complete.
  Use at most eight calls per local decision, including failed inputs. It does not
  simulate removals/moves or check zones, keepouts, new copper against itself, minimum
  dimensions, or full connectivity. Keep the complete preview/apply/verify gate below.
- Treat a fine-pitch adjacent-pin group as one atomic fanout unit. Dense bus pattern:
  SMD pad → short pad-axis escape → dogbone → via → inner shelf → via → destination.
- For branched routes, put an explicit vertex at every pad crossing and branch contact.
  Trace interiors meeting geometry does not create connectivity.

## Change

1. Guard every new trace/via ID against all board IDs. Replace copper only by removing it
   in the same changeset.
2. `preview_board_changeset` with the complete ordered changeset: moves, explicit
   removals, then additions.
3. Apply the **identical** operations with `apply_changeset` only when:
   - `safe_to_apply=true` and `regression_issue_count=0`
   - every affected net's progress is non-decreasing
   - every `diff_pair_metrics[].new_signal_issues` is empty
   - raw `new_issue_count=0`, with one exception: `BOARD_NET_UNROUTED` alone is allowed
     when an affected net strictly improves and per-code counts do not worsen.
4. Preview at most twice per ungrounded topology. After an unsafe preview, use the exact
   collision fingerprint (or a documented golden corridor) — do not guess a second
   geometry. Fingerprint-grounded scalar corrections may add two more previews while the
   topology stays fixed; stop after four.

## Verify

- Baseline ledger: compare exact issue fingerprints and per-code counts before and after.
  A new error, trace–pad clearance, short, manufacturing, or differential issue is a
  regression.
- `get_board_connectivity` must show the net complete. A zone-connected pad is complete
  only when the API proves it.
- `save_project`, `load_project`, then confirm every removed ID is absent and every new ID
  is present.
- If a regression slipped through, roll back only that change's IDs in one atomic
  changeset and record both the failed attempt and the restored baseline.

USB/high-speed pairs follow `skill://air-eda-diff-pair-routing/SKILL.md`.

For native route_bezier handles, preview_connected_drag of an existing route, ordered preview_bus_route and preview_bus_vias, follow skill://air-eda-editor-operations/SKILL.md. Use the editor's solver and review persisted endpoints before extending the next leg.
