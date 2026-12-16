---
title: Schematic, PCB & 3D
description: Hierarchical schematics, multi-layer PCB routing, manufacturing preview, and 3D view.
---

## Schematic Editor

Organize larger boards into hierarchical modules under `Top` (for example `Control`, `Motor Drive`, and `Power`) connected through module ports.

![Hierarchical schematic editor (Top / Control)](/air-eda-source/images/schematic-control.webp)

- Extract and reuse sub-modules
- Real-time ERC for unconnected pins, duplicate references, and power nets
- Net classes and differential pair constraints

## PCB Editor

Supports 4+ layer stackups with layer visibility and active-layer selection (`F.Cu`, `In1.Cu`, `In2.Cu`, `B.Cu`) in the board panel.

![4-layer, 107-part, 1,108-trace PCB layout](/air-eda-source/images/hero-pcb-2d.webp)

- 45° off-grid pad attach and A* autorouter (Steiner T-junctions, 90°/V-notch avoidance, chamfer cleanup, via collapse)
- Differential pair routing, length matching, copper pours, and via stitching
- Backend-rendered **Manufacturing preview** sharing the exact geometry used for Gerber export

![Backend manufacturing preview](/air-eda-source/images/mfg-preview.webp)

### Navigate and organize sheets

Open the sheet menu and choose **Pin left**. Switch between **Hierarchy** and **Folders**, or search by sheet name or reference. Use **Organize schematic** to compare the proposed layout with the current sheet before applying it. In v0.2.0, schematic edits preserve hierarchical bus bit selections and PCB net assignments. Check the affected ports and rerun ERC after editing.

### Copper and artwork

Use the circle beside a copper layer to highlight it. The active routing layer is a separate control. In **Route**, select **Rounded** to set the maximum radius, or choose arc or Bézier routing.

Use **Image** to place, rotate and resize artwork on either side. Check the print preview for mirrored back artwork. Full-color mode disables standard Gerber and production ZIP output. Use the EasyEDA Pro transfer workflow for supported two- or four-layer color boards. On six or more layers, color is for review only.

## 3D View

Click **3D** in the PCB toolbar to inspect board outline, copper, silkscreen, and mounted parts.

![RA6T2 board in 3D view](/air-eda-source/images/hero-pcb-3d.webp)

- Missing official KiCad 3D STEP models are fetched on demand, SHA-256 verified, and cached offline.
- The desktop app also searches any local KiCad installation for matching STEP files.
- 3D assembly STEP export runs in pure Rust with no external CAD kernel.
