---
title: Sample Projects
description: Downloadable AIR-eda ZIP samples for RC filtering, metal detection, and a 1 GHz microstrip RF filter.
---

Open any ZIP directly via **Open ZIP** on the AIR-eda home screen. Each import creates an independent local project.

## 1. Two-stage RC low-pass filter

Minimal board with two resistors, two capacitors, and two connectors, bundling KiCad-derived symbols and footprints.

- [rc-low-pass.air-eda.zip](/air-eda-source/samples/rc-low-pass.air-eda.zip)

## 2. Planar metal detector

A 4-layer board with concentric 10-turn TX/RX spiral coils comparing received voltage `V(SENSE)` magnitude and phase at 150 kHz.

- [Air reference (air.air-eda.zip)](/air-eda-source/samples/metal-detector/air.air-eda.zip)
- [Copper ring at 5 mm (ring-5mm.air-eda.zip)](/air-eda-source/samples/metal-detector/ring-5mm.air-eda.zip)

Run **Simulate → Run** in both projects to reproduce the **−2.970 mV, −1.822°** shift at 5 mm. Includes DC voltage drop and steady-state thermal presets. Details: [samples/metal-detector/README.md](https://github.com/bolitecenv/air-eda-source/blob/main/docs/samples/metal-detector/README.md)

## 3. 1 GHz microstrip low-pass filter

A 3-section stepped-impedance microstrip filter (no discrete components) paired with a 50 Ω through-line reference.

- [Filter board (filter.air-eda.zip)](/air-eda-source/samples/rf-low-pass/filter.air-eda.zip)
- [50 Ω through line (through.air-eda.zip)](/air-eda-source/samples/rf-low-pass/through.air-eda.zip)
- [S11 / S21 sweep data (response.csv)](/air-eda-source/samples/rf-low-pass/response.csv)

Compare 500 MHz (S21 −0.16 dB) and 2 GHz (S21 −11.54 dB) electric field overlays interactively on the [English landing page](/air-eda-source/en/#analysis). Details: [samples/rf-low-pass/README.md](https://github.com/bolitecenv/air-eda-source/blob/main/docs/samples/rf-low-pass/README.md)
