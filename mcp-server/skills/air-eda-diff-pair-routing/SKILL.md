---
name: air-eda-diff-pair-routing
description: Route and accept a differential pair (USB 2/3 and similar) in AIR-eda with route_diff_pair, exact previews, and the two-part connectivity + signal-integrity acceptance gate.
---

# AIR-eda differential-pair routing

Follow the general loop in `skill://air-eda-manual-routing/SKILL.md`; this skill adds
the pair-specific rules.

## Constraint first

`set_diff_pair_constraint` (spacing, `max_skew`, `length_tolerance` in canvas units,
10 = 1 mm) from the approved fabrication stackup. A constraint records intent; it does not
establish impedance.

## Route with route_diff_pair

- Send the **identical** request to `preview_diff_pair_route` before every
  `route_diff_pair` apply. Require route IDs, branch-local metrics, the board-preview
  delta, affected progress, and `safe_to_apply`.
- Use the next branch index per member (`replace_existing=true` may reuse 0).
- Branch-only extension: `centerline=[]`, `replace_existing=false`, and nonempty plain
  and/or layered branches for **both** members.
- Mixed layers: `plus/minus_layered_branches` with `plus/minus_vias`; every via endpoint
  must equal a branch endpoint. `replace_existing` removes traces, not vias.
- Retracting provisional copper: `remove_trace_ids` / `remove_via_ids` in the same
  previewed request. IDs must be unique, live, and on this constraint's nets. Never combine
  them with `replace_existing`, and require the preview's and apply's removed IDs to match.
- A crossover or connector layer transition belongs in the same fully previewed candidate.
  Never add an unreviewed single-member or dummy segment.

Returned length/skew cover only the added branch copper. Judge whole-net length and skew
from `get_board_routing_summary`.

## Length compensation

- Use non-overlapping physical copper. A same-net retrace or out-and-back segment is not
  added length.
- When moving one member's layer change to clear an obstacle, add the same x displacement
  before the via and subtract it from the post-via shelf, then recheck via-to-opposite-member
  clearance.
- For duplicate connector pads, prefer a degree-≤2 chain over a T and add a matching mate
  detour for skew.

## Shunt-ESD on the path

Each member must be one serial chain: Hub → ESD signal pad → connector. The ESD pad has
exactly two incident same-net segments. Do not hide a bypass with a short-side skew loop:
remove the full bypass suffix for both members and rebuild the chain.

## Acceptance gate (both parts required)

1. **Connectivity:** both members report `connected_segments == required_segments` in
   `get_board_connectivity`.
2. **Signal integrity:** `run_board_integrity_check` reports no issue for the constraint.
   It emits one `SIGPAIR_INCOMPLETE_CONNECTIVITY` per constraint when either member is
   incomplete; record both member ratios from its message.

Matched length, equal via counts, a reference plane, or an empty geometry report never
proves endpoint connectivity. An incomplete physical path is `in_progress`.
