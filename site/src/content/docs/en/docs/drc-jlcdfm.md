---
title: DRC, JLCDFM & Outputs
description: Real-time DRC, approximate JLCPCB DFM inspection, manufacturing preview, and Gerber / BOM / CPL export.
---

## Set up fabrication before routing

In **New project**, select **Set fabrication profile**. For an existing board, save **Copper Layers** in PCB settings first, then open **Design Rules → Fabrication profile**. Select the option to retain existing dimensions if the board uses custom clearances or via sizes.

JLCPCB FR-4 profiles cover even copper counts from 2 to 20. Standard boards use through vias. HDI uses ENIG and one to three build-up layers per side with at least two core layers. A 12-layer **2+8+2** stack uses two laser steps on each side of an eight-layer core. Specify the via-in-pad process if used.

**Enter physical stackup** lets you record copper and dielectric thicknesses in mm, materials, relative permittivity and loss tangent. Use actual stack data. An impedance-control request does not verify impedance or propagation delay.

## Manufacturing DRC

Open **DRC** in the PCB toolbar to detect footprint overlaps (`BOARD_PART_OVERLAP`), shorts, unconnected nets, clearance violations, short segments, and pour-only stubs (`DFM_SHORT_SEGMENT`, `DFM_POUR_ONLY_STUB`). Clicking any item focuses the violation on the canvas.

![Design Rule Check panel](/air-eda-source/images/drc-check.webp)

## JLCPCB DFM Check

Open **DFM** (or call `compare_jlcdfm` via MCP) to run a read-only check modeled after the JLCPCB Built-in profile, grouped into **Danger**, **Warning**, and **Good**.

![JLCPCB DFM Check panel](/air-eda-source/images/jlcdfm-check.webp)

- **Signal & Pads** — Trace spacing (4/6 mil), trace width (4/5 mil), pad spacing, PTH-to-trace, annular ring, THT-to-SMD, via-to-pad, board-edge clearance
- **Drill & Holes** — Plated slot width, PTH hole spacing, via-to-PTH
- **Solder Mask** — Solder mask bridge (4/6 mil), mask opening to adjacent trace

:::note
JLCPCB DFM Check is an approximate pre-fab diagnostic. Confirm final manufacturability with your fab house's official review.
:::

## Assembly review and export

In **PCBA**, select the assembly service. Inspect unverified orientations, thermal pad paste openings and fiducials. Select a component to locate it, then compare pin one with the package drawing. Confirm the rotation convention with the assembler.

The QRB2210 example uses an eight-layer HDI process. Its design rules and the comparison profile have different limits. Resolve process differences with the fabricator even when the ZIP export succeeds.

## Manufacturing Preview & Export

- **Manufacturing preview** — Renders copper, solder mask, silkscreen, and outline from the exact Rust geometry used for Gerber export.
- **Manufacturing outputs → Check and export ZIP** checks the saved design and generates Gerbers, Excellon drills, fabrication requirements, inspection reports and SHA-256 checksums. Export the BOM and placement CSV separately.

**Ready for submission** applies to the checked revision. Fix unresolved blockers such as a layer count mismatch, an incompatible stackup or missing via treatment. Rerun the checks after editing. The result covers AIR-EDA’s submission checks only.
