---
title: DRC, JLCDFM & Outputs
description: Real-time DRC, approximate JLCPCB DFM inspection, manufacturing preview, and Gerber / BOM / CPL export.
---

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

## Manufacturing Preview & Export

- **Manufacturing preview** — Renders copper, solder mask, silkscreen, and outline from the exact Rust geometry used for Gerber export.
- **Manufacturing outputs** — Exports Gerbers, Excellon drill files, and JLCPCB-ready BOM and CPL files in one package.
