---
title: Circuit Simulation (SPICE)
description: Built-in pure-Rust SPICE simulation (DC, AC, transient) inside the schematic editor.
---

AIR-eda includes a built-in SPICE engine (`circuit-sim-rs`) and netlist extractor (`sim-netlist-rs`). Run simulations directly from the schematic side panel with no external SPICE setup.

![Circuit simulation panel in the schematic editor](/air-eda-source/images/circuit-sim-waveform.webp)

## Analysis modes

- **DC Operating Point** — Steady-state node voltages and branch currents
- **DC Sweep** — Static transfer curves across a voltage or current sweep
- **AC Frequency Sweep** — Magnitude (dB) and phase (°) Bode plots
- **Transient** — Time-domain startup and steady-state waveforms

## Workflow

1. Open **Simulate** in the schematic toolbar.
2. Select the reference ground net (usually `GND`).
3. Add **Voltage** or **Current** sources directly onto nets (they are excluded from the PCB and BOM).
4. Configure the sweep and click **Run**, then toggle `V(...)` and `I(...)` plot chips.

## Diagnostics & model overrides

Before running, the diagnostics list flags missing stimuli, unmodeled connectors, and generic semiconductor substitutions. You can override simulation models per component (for example, adding coil resistance or mutual coupling) while keeping real BOM values intact, and inspect the generated SPICE netlist directly in the panel.
