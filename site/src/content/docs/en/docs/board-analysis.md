---
title: DC, Thermal & 3D EM (FDTD)
description: Local DC voltage drop, steady-state thermal, 2-port S-parameter, and far-field radiation solvers.
---

The desktop app bundles pure-Rust board solvers (`emc-fdtd-rs` and related crates). Open **Analysis** in the sidebar, set your inputs, and click **Run** to solve locally on your machine. Keep the app open during calculation; saved results can be reopened from **Analysis results**.

## DC Current & IR Drop

Define the target net, source and load pads, copper weight, and via plating thickness to compute IR drop and current concentration. Mesh refinement checks report convergence status (`estimated`, `unverified`, etc.).

![DC voltage drop configuration panel](/air-eda-source/images/analysis-dc-config.webp)

## Steady-State Thermal & Copper Loss

Combines component power dissipation and trace Joule heating to render a surface temperature overlay directly on the PCB. Ambient temperature and top/bottom convection coefficients are configurable.

![Thermal overlay on the planar metal detector board](/air-eda-source/samples/metal-detector/thermal-overlay.webp)

## 3D Electromagnetic Analysis (10 MHz+)

### 2-Port S-Parameters & Vertical E-Field `|Ez|`

Place 50 Ω ports to compute S11, S21, and dielectric vertical electric field `|Ez|` across frequency sweeps.

| 500 MHz (S21 −0.16 dB) | 2 GHz (S21 −11.54 dB) |
| --- | --- |
| ![Vertical E-field at 500 MHz](/air-eda-source/samples/rf-low-pass/filter-500.webp) | ![Vertical E-field at 2 GHz](/air-eda-source/samples/rf-low-pass/filter-2000.webp) |

### Far-Field Radiation

Overlays directional radiation patterns and E-field readings (V/m RMS) at a specified frequency and distance (for example, 2.45 GHz at 3 m) onto the board layout.

![2.45 GHz reference patch antenna far-field overlay](/air-eda-source/samples/metal-detector/reference-patch-far-field.webp)

:::caution[Reference estimates]
Mesh spacing, air-box margin, termination criteria, and conductor assumptions (such as PEC) affect accuracy. Use solver results for design comparison and validate critical performance on hardware prototypes.
:::
