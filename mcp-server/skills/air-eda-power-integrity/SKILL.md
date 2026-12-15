---
name: air-eda-power-integrity
description: Inspect AIR-EDA power distribution, reference planes, pour necks and via clearances after BGA escape or tuning. Use for DFM_POUR_NECK, islands, return paths, voltage drop and power-plane repairs.
---

# Check copper paths under load

Start from `get_power_paths`, `get_board_connectivity`, `run_board_design_check` and `run_board_integrity_check`. Record the rail, layer, source, sinks, load currents, copper thickness, allowed drop and which inputs are unknown. Keep each rail separate. Never infer a current from net naming.

1. Inspect filled copper with `inspect_board_region`. Follow each path from source to pads, including plane transitions, narrow ligaments between antipads, isolated islands and thermal spokes. Verify nearby high-speed references after every adjustment. A connected net may have too little copper.
2. For a neck, identify both limiting edges and the nearby via/pad owners. Try moving an obstruction, widening a local feed, reinforcing a pour or adding an allowed return connection. Keep minimum clearances and drill margins fixed. Do not solve one plane by cutting its neighbor.
3. For disconnected pour islands, use `preview_pour_island_stitches` and review the actual bridging layers before `stitch_pour_vias`. For necks, the PCB editor has a dedicated repair preview. Do not claim a repair ran unless the current client exposes the operation and returns evidence. If editing manually use `preview_board_changeset` and recheck the full board.
4. Refill and inspect again. Compare the actual neck locations and counts with the baseline. Treat an unchecked region as unknown. Reject new shorts, gaps, broken references or lost length matches. Compare informational findings separately from violations.
5. Where measured inputs exist, inspect `get_dc_analysis_conditions` and run `analyze_dc_distribution` for a saved case on an available runner. Wait for the completed result before reporting drop or current density. Include the revision, loads and worst location. A queued job, zero necks or connected copper cannot establish electrical or thermal performance.

## Review automatic repairs

Call preview_neck_repair with max_via_travel_mm and the exact length_locked_nets. The solver needs positive travel, native fills and assembly checks. If vias must stay fixed, skip this solver. Use include_details=true for the full candidate before review. Inspect the proposed changeset, skipped items, hole containment, plane and process warnings and all affected lengths. A no-repairable-necks response is not an overall DRC pass. Apply a reviewed candidate with apply_board_candidate only when permitted. Use update_pour, unfill_pours and fill_pours for specific native zones. Preview first as described in skill://air-eda-editor-operations/SKILL.md. Check connectivity and reference planes again after the final refill.
