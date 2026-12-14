---
name: air-eda-hdi-design
description: Plan dense BGA escapes, stacked or staggered microvias, core transfers and differential-pair return paths on AIR-EDA HDI boards. Use for fine pitch, reference cutouts, blocked inner rows and via-in-pad containment.
---

# Escape a BGA without closing the next channel

Read skill://air-eda-manufacturing-profile/SKILL.md first. Work from actual pad coordinates, net ownership, pad shapes and saved layer order. Inspect the entire array and surrounding planes with `get_board_pads` and `inspect_board_region`. Map edge exits and reserve room for supply returns and pairs before routing individual balls.

- Start with `plan_bga_fanout` in auto mode. Inspect pitch, skipped balls, assumed land and drill, and the actual span of each proposed via. A dogbone that fails to fit is a reason to evaluate HDI. A via-in-pad recommendation alone does not select a manufacturing process.
- A laser hop joins adjacent build-up layers. A buried mechanical transfer spans the core. For 3+2+3 the successive boundaries are L1–2, 2–3, 3–4, core 4–5, 5–6, 6–7 and 7–8. Inspect filling, cap, dielectric depth and land diameter at each end. Never substitute a skip via for a stack.
- For round pads, nominal radial drill margin equals (pad diameter − drill diameter)/2 − centre offset. Subtract the specified radial budget once. Check land overhang separately. With noncircular or rotated pads use geometry results. Preserve adjacent-pad clearance, mask and reference copper. Evaluate smaller or eccentric holes only inside the agreed process and edit scope.
- Compare aligned stacks and staggered escapes. If adjacent pair barrels cut the reference, move the transition along the exit or try another side. If a pair splits around an obstruction, keep the split short, preserve polarity, rejoin and check gap, uncoupled length, skew and the reference beneath both members. Inspect neighboring pairs too.
- Preview one representative region, then the full array. Count skipped and unescaped connected balls and look for blocked inner channels and new copper necks. Apply only a safe current candidate with `apply_board_candidate`. A useful local trial can still fail after all planes are filled.

Verify with `get_design_stage` at fanout, `run_board_design_check`, `get_board_connectivity` and `run_board_integrity_check`. Use skill://air-eda-diff-pair-routing/SKILL.md for pair acceptance. Reference projection checks alone cannot prove return-current integrity.
