---
title: Quickstart
description: Open a project, edit schematics and PCB, simulate, and export manufacturing files.
---

![AIR-eda local project home](/air-eda-source/images/app-home.webp)

## 1. Open or create a project

From **This PC** on the home screen:

- **New project** — Start an empty board (basic parts work offline).
- **Open folder** — Open a Git-friendly folder-backed project.
- **Open ZIP** — Import an `.air-eda.zip` archive. The [two-stage RC low-pass filter](/air-eda-source/samples/rc-low-pass.air-eda.zip) is a quick way to try the editors.

## 2. Edit schematics and simulate

Switch to **Schematic** in the left sidebar.

1. Use **Add parts** (`Device:R`, `Device:C`, `Device:LED`, etc.), then wire pins and place net labels.
2. Open **Simulate** in the top bar to run DC, AC, or transient simulations directly on the sheet.

## 3. Lay out the PCB and check 3D

1. Switch to **PCB** and click **Update from schematic** to sync footprints and nets.
2. Place components and route traces manually or with the autorouter.
3. Toggle **3D** for the solid view and **Manufacturing preview** to inspect the exact Gerber geometry.

## 4. Check DRC / JLCDFM and export

1. Open **DRC** to inspect overlaps, shorts, and clearance violations.
2. Open **DFM** to review the JLCPCB DFM check summary.
3. Click **Manufacturing outputs** to export Gerbers, Excellon drill files, BOM, and CPL.

## 5. Save a checkpoint

Use **Versions** in the sidebar to save named checkpoints with comments.
