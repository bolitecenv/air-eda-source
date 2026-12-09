---
title: Parts Libraries & KiCad
description: Bundled starter parts, air-eda-libraries packs, and on-demand official KiCad 3D STEP models.
---

## Offline starter parts

On first launch, AIR-eda imports the starter and `Device` packs from `air-eda-libraries` offline. Every new project can immediately place:

- `Device:R`, `Device:C`, `Device:LED` (0603 / 1608 metric)
- `Connector_Generic:Conn_01x02` (2.54 mm pitch 2-pin vertical header)

Each includes an assigned PCB footprint.

## Library manager

Open **Parts libraries** from the home screen to browse **Symbols**, **Footprints**, and **3D models**.

- **This PC** — Search installed families, custom parts, and standalone footprints. Use **Download all from AIR EDA** to install all remaining families (resumable if interrupted).
- **Add library** — Download individual versioned packs from [bolitecenv/air-eda-libraries](https://github.com/bolitecenv/air-eda-libraries/releases) with SHA-256 verification. Existing user records are preserved.
- **In project** — Copy pinned part definitions from an imported project ZIP into your local library.

## Official KiCad 3D models (STEP)

When you open **3D** on a PCB, AIR-eda reports any missing official models and download size, then fetches only what the board uses directly from [kicad-packages3D](https://gitlab.com/kicad/libraries/kicad-packages3D) with SHA-256 verification and local caching.

Project ZIPs record each official model's revision, path, SHA-256, and placement so other machines reproduce the exact same version.

## Library license

KiCad-derived symbols, footprints, converted records, and STEP models carry **CC BY-SA 4.0 with the KiCad design exception**. Original sources and notices are bundled in each release archive and accessible offline inside the app.
