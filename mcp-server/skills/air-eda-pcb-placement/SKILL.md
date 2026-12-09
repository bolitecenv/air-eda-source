---
name: air-eda-pcb-placement
description: Design PCB floorplans, functional zones, IC orientations, and tight IC+satellite clusters in AIR-eda before routing. Use for Stage 3 placement, re-placement, or whenever routing is tangled by poor component placement.
---

# AIR-eda PCB placement and zone design

Placement determines 80% of routing quality, EMI performance, and DFM margin. Never rush
to `auto_route` over a grid of loosely spaced passives. Build the board **outside-in** for
mechanical anchors and **inside-out** for IC clusters:

**Mechanical anchors & keepouts → Macro zone floorplan → IC orientation & order →
IC+satellite clusters → Quantitative audit (`analyze_board_placement`) → Visual review (`render_board`).**

Always remember: `BoardPart.x/y` is the **courtyard origin** (top-left of the unrotated/rotated
bounding box), not the component center. Use `get_board_pads` as the ground truth for real pin
positions and `analyze_board_placement` as the objective quality scorecard.

## Step 1 — Mechanical anchors and keepouts first

1. Establish the board outline (`set_board_outline` or `preview_board_outline` → `apply_board_outline`).
2. Place every mechanically constrained part first: edge connectors (`J*`), mounting holes (`H*`),
   user switches (`SW*`), enclosure-aligned LEDs, antennas, and sensors.
3. Lock them with `set_part_lock` so later passes never drift them.
4. Declare every physical keepout with `set_board_keepout`:
   - Connector plug/overhang clearance and mounting-hole screw head clearance.
   - Magnetic rings (e.g., MagSafe), RF antenna clearance, or enclosure height limits
     (`max_component_height_mm`).
5. Call `get_board_pads` immediately after locking edge connectors so you know the **exact
   pin order** (left-to-right vs right-to-left) that internal zones must feed into.

## Step 2 — Macro zone floorplan (no fragmented zones)

1. Call `get_pcb_territories` to map schematic module instances onto physical zones. For a flat
   schematic, partition components explicitly into functional zones:
   - **Power Entry & Regulation** (VBUS/VIN, protection, LDOs, buck/boost, load switches, voltage sense)
   - **MCU / Digital Core** (MCU, core decoupling, crystal, flash/memory, boot/reset)
   - **High-Speed Interface Corridors** (USB/Ethernet/MIPI/HDMI ESD + series termination between connector and MCU)
   - **I/O / Level-Shifting / Driver Band** (buffers, level shifters, series resistors between MCU and target connectors)
   - **Analog / Sensor / RF** (quiet zone separated from switching/power currents)
   - **Human Interface** (status LEDs, buttons, test points — placed where they never block high-speed corridors)
2. Assign each zone a **contiguous, non-overlapping rectangle** aligned with its connectors so
   power and signals flow monotonically in one direction.
3. **Hard floorplan rules:**
   - **Never split one power rail's ICs across opposite corners.** Keep all regulators and load
     switches sharing an input or output bus (e.g., `VBUS_5V → U2/U3/U4/U5 → VTARG`) in one
     cohesive power island.
   - **Never park unrelated parts inside a high-speed corridor.** Status LEDs, pull-ups, or
     bulk parts must not sit between a USB/Ethernet connector and its MCU pins.
   - **Separate noise sources from sensitive circuits.** Keep switching regulators, load switches,
     and high-current buses separated from crystals (`Y*`), ADC dividers, and analog references.

## Step 3 — IC orientation and bus-order alignment

Before placing any passive components, orient every multi-pin IC (`U*`) against its real pads:

1. Place each main IC inside its zone and call `get_board_pads` + `analyze_board_placement`.
2. Inspect `rotation_hints` and actual pin edges:
   - Orient the MCU so high-speed buses (QSPI/SPI/SDIO, USB, Ethernet) and the largest I/O
     port face their target zones without wrapping around the package.
   - Keep crystal pins (`XIN`/`XOUT`) facing away from switching power rails and high-speed buses.
3. **Match array order to pin order:** When multiple identical interface ICs sit in a band
   (e.g., level shifters `U8..U12` between an MCU edge and a connector `J2`), order the ICs
   left-to-right to minimize crossings across *both* the MCU side and the connector side — never
   order them arbitrarily by refdes number.
4. Keep every repeated buffer/shifter rotated consistently so its MCU-side pins (`VCCA`/A-side)
   face the MCU and its target-side pins (`VCCB`/B-side) face the connector.

## Step 4 — Micro-cluster placement (IC + satellites, never "rows by part type")

**Anti-pattern to forbid:** lining up all capacitors in one horizontal row and all resistors in
another row 6–10 mm away from their ICs.

Instead, build a **tight functional mini-cluster** around each IC using the distance targets in
[references/cluster-rules.md](references/cluster-rules.md):

| Satellite role | Target pad-to-pad distance | Orientation / placement rule |
|---|---|---|
| Core / internal LDO decoupling (`VREG`, `DVDD`, `VDD`) | **≤ 2.0–3.5 mm** (respect QFN fanout moat) | Hug the specific supply pin on standard packages; on ≤ 0.5 mm fine-pitch QFN/BGA, anchor at package corners or leave a 1.8–2.5 mm escape moat in front of dense signal edges |
| General IC decoupling (`100 nF` per supply pin) | **≤ 2.5 mm** (≤ 4.0 mm outside fine-pitch signal moat) | One cap per supply pin/side; never group all IC caps into a distant single bar, and never wall off a 0.4 mm QFN GPIO/bus edge at 0.5 mm |
| Crystal + load caps + damping resistor | **≤ 3.5 mm** (entire loop compact) | Hug `XIN`/`XOUT` directly; place load caps symmetrically on `Y*` pins with local GND vias; keep power/switching ICs ≥ 5 mm away |
| ESD + series termination (USB 27Ω, SPI/SWD series R) | **Inline** (0 U-turns) | Place strictly on the straight line `Connector → ESD → Series R → IC`; pair differential resistors side-by-side at matched distance |
| Level-shifter / driver mini-cluster | **≤ 2.5 mm** caps, **≤ 3.5 mm** series R | Attach each IC's `VCCA`/`VCCB` caps and output series resistors directly to *that* IC before stepping to the next IC |
| Regulator / load switch (`U` + `Cin` + `Cout` + `EN`/`FLT`/`FB`) | **≤ 3.0 mm** | Keep `Cin` at `IN`, `Cout` at `OUT`, feedback divider tight to `FB`, power flow straight through |
| LED + current-limit resistor / Switch + pull-up | **≤ 3.0 mm** | Keep each passive immediately adjacent to its LED or switch/MCU pin |

Register every critical IC + satellite cluster with `set_placement_group(group_id, name, part_ids, max_span_mm)`
so `BOARD_PLACEMENT_GROUP_SPREAD` guards the layout during later edits.

When using `auto_place_parts` on an unplaced board, treat its output only as a raw starting seed;
never leave raw auto-placed rows unrefined.

## Step 5 — Pre-routing placement audit gate

Do **not** proceed to Stage 4/5 routing until **all** of these pass:

1. Call `analyze_board_placement(project_id)`:
   - `decoupling_caps_far == 0` (every IC decoupling cap ≤ 4.5 mm, and target ≤ 2.5 mm for all
     critical MCU/regulator/shifter caps; document any intentional bulk-cap exception).
   - `territory_outliers_count == 0` and `territory_overlaps_count == 0` (no fragmented zones).
   - `distant_satellites` reviewed: no crystal, USB series resistor, or per-IC resistor stranded
     far from its owner.
   - `rotation_hints` empty (or any non-rotated IC justified by mechanical/corridor constraints).
   - `placement_groups` populated for every major IC cluster with `exceeds_limit == false`.
   - Compare `signal_hpwl_mm` and `ratsnest_crossings` across revisions to confirm monotonic improvement.
2. Call `run_board_design_check` (or `get_design_stage`): zero placement errors (`BOARD_PART_OVERLAP`,
   `BOARD_PAD_OUTSIDE_OUTLINE`, `BOARD_KEEPOUT_VIOLATION` on parts, `BOARD_PLACEMENT_GROUP_SPREAD`).
3. Call `render_board` and inspect visually: confirm clear zone boundaries, tight IC+satellite
   clusters, unobstructed high-speed corridors, and clean connector/silkscreen spacing.
4. Save a project version checkpoint (`save_project_version`) once placement passes.
