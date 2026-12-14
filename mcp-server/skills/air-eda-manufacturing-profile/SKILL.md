---
name: air-eda-manufacturing-profile
description: Select, apply and audit an AIR-EDA FR-4 fabrication profile before placement or when migrating a routed board. Use for new multilayer boards, HDI build-ups, layer mismatch, finish, stack data and via-in-pad process warnings.
---

# Choose a fabrication profile

1. Read `get_design_rules_config`, `get_board` and `get_board_pads`. Record the actual layer count, ordered finish, saved stack, narrowest pitch, pad sizes, existing via spans, defaults, overrides and protected routing. A part number alone does not establish escape space.
2. On a new design set the agreed even copper count (2–20) with `set_board_layer_count` before `list_fabrication_profiles`. On a populated board, inspect layers in use and save a version before changing the stack. Preserve the current count unless a change is in scope.
3. Compare standard through holes with HDI candidates. For N layers and k build-up steps per side, the core has N − 2k copper layers, at least two. A 12-layer, two-step proposal is 2+8+2. Test the escape geometry before increasing cost. The candidate list filters layer counts, not package fit or order availability.
4. Use `update_design_rules_config` with the selected `fabrication_profile`. Example for that 12-layer proposal:

```json
{"fabrication_profile":{"layer_count":12,"hdi_steps":2,"finish":"ENIG"},"via_in_pad_plan":"copper_filled_planarized"}
```

Applying a profile replaces copper and via defaults. Include any required dimensional overrides in the same patch. Clearance, line and via dimensions use 10 units/mm. Board thickness, physical layer thicknesses and `via_in_pad_tolerance_mm` use mm. Do not send a whole stale configuration. Record the process only when intended. Use epoxy fill and copper cap for applicable mechanical holes, and both processes only when both are used.

5. Read back the result. Compare the specified stack, net-class overrides, assembly checks and actual via geometry. Supply `physical_stackup` only from known data. An imported stack that conflicts with the profile needs reconciliation. Preserve the stack and report missing facts instead of synthesizing thicknesses.
6. Run `run_board_design_check` and `get_via_in_pad_processes`. For hundreds of identical warnings, first compare the saved process with the actual operations. Then examine the remaining sites individually for partial containment, wrong net, missing filling/capping or insufficient tolerance. Do not bulk-accept unresolved sites.

For escape trials read skill://air-eda-hdi-design/SKILL.md. Use skill://air-eda-release-gate/SKILL.md for submission. The server implements a supported subset of the [JLCPCB limits](https://jlcpcb.com/capabilities/pcb-capabilities). Recheck the current process for unusual options.
