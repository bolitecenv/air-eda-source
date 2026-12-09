---
title: CAD Collaboration (SolidCraft)
description: Coordinate boards and enclosures with SolidCraft and other 3D CAD tools using STEP, .mech.json, and MCP.
---

AIR-eda pairs pure-Rust 3D STEP export, mechanical constraint metadata (`.mech.json`), and MCP so electrical and mechanical layouts can evolve together with 3D CAD tools such as **SolidCraft**.

![SolidCraft (left) and AIR-eda (right) collaborating on a MagSafe pocket debugger](/air-eda-source/images/solidcraft-collab.webp)

## Building blocks

- **Pure-Rust STEP export (`export_board_3d`)** — Generates a 3D assembly STEP file containing the board, mounting holes, cutouts, and mounted components (official KiCad STEP + body outlines) without an external CAD kernel. Imports directly into SolidCraft, FreeCAD, or Fusion.
- **Mechanical constraints (`.mech.json`)** — Exports board outline, corner radii, mounting holes, connector positions/orientations, and maximum component heights (`preview_mechanical_constraints`).
- **Cross-tool MCP loop** — With both AIR-eda and SolidCraft connected over MCP, an agent can export the board STEP, update enclosure walls/bosses/cutouts, catch clearances or collisions, adjust component placement, and re-export.

The screenshot above shows a 4-layer, 76-part MagSafe pocket debugger laid out in AIR-eda alongside its matching translucent top cover, bottom case, MagSafe ring channel, and USB-C / header cutouts modeled in SolidCraft.
