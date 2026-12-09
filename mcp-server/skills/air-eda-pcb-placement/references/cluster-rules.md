# IC and satellite cluster placement reference

Use these concrete geometry patterns when placing support passives around each IC in Stage 3.
All distances are **pad-to-pad** in mm (1 mm = 10 canvas units).

## 1. Multi-pin MCU (QFN / QFP / BGA)

- **Pin-map audit first:** Read `get_board_pads` for the MCU and group pins by package edge
  (top / right / bottom / left) after choosing rotation.
- **Core regulator / internal LDO caps first** (e.g., RP2040 `VREG_VOUT`/`DVDD`, STM32 `VCAP`):
  place these **before** any other passive, within **1.5–2.0 mm** of the exact output/supply pin.
- **Fine-pitch QFN/BGA fanout moat (≤ 0.5 mm pitch, e.g., 0.4 mm QFN-56):**
  Never build a solid fence of 0603 passives 0.5 mm outside a dense multi-pin signal edge
  (GPIO bank, QSPI bus, USB pair) — the router needs **1.8–2.5 mm of unobstructed escape moat**
  for diagonal fanout and dogbone vias (unless via-in-pad or opposite-side back decoupling is
  explicitly chosen). Anchor decoupling caps at the **four package corners** (where power pins
  often sit without blocking signal banks) and just outside the 2.0 mm moat (**2.5–4.0 mm**).
- **Perimeter supply decoupling:** Distribute `100 nF` caps around the actual edges that carry
  `VDD`/`IOVDD` pins (≤ 2.5 mm on standard-pitch ICs; ≤ 4.0 mm across a fine-pitch fanout moat),
  oriented so the `VDD` pad faces the IC pin and the `GND` pad faces outward to a local GND via.
  Do not bunch all caps into one distant horizontal bar.
- **Crystal oscillator (`Y*` + load caps + series resistor):**
  - Place `Y*` directly beside `XIN`/`XOUT` (pad-to-pad ≤ 3.5 mm).
  - If a series damping resistor (`R_osc`) exists, place it strictly inline between `XOUT` and `Y*`
    (≤ 2.0 mm from both) — never push `Y*` 10+ mm away to fit `R_osc`.
  - Place both load capacitors directly beside `Y*` pins (≤ 2.0 mm) with their GND pads tied
    immediately to local GND vias.
  - Keep ≥ 5 mm clearance between the crystal loop and switching regulators, load switches, or
    high-current power trunks.
- **QSPI / SPI flash (`U_flash` + cap + pull-up):**
  - Place immediately adjacent to the MCU's QSPI/SPI pin edge (pad-to-pad ≤ 6–8 mm), oriented
    so `CLK`/`IO0..3`/`CS` run straight without crossing.
  - Tuck the flash decoupling cap ≤ 2.0 mm from `VCC`, and `CS` pull-up ≤ 3.0 mm from `CS`.

## 2. USB / High-speed differential corridor

- Enforce strict monotonicity along one axis:
  `Connector (J1) → ESD array (U_esd) → Series resistors (R_dp, R_dm) → MCU D+/D-`.
- Orient the ESD array (e.g., USBLC6-2SC6) so `D+`/`D-` flow straight through without crossing
  or swapping sides.
- Place the two series termination resistors **side-by-side** (parallel, equal distance from MCU
  pins, typically 2–4 mm from MCU or inline along the straight path to ESD) — never off to the
  side causing a dog-leg or U-turn.
- Place USB-C `CC1`/`CC2` 5.1k pull-down resistors directly beside `J1`'s `A5`/`B5` pads
  (≤ 4 mm) without obstructing the `D+`/`D-` corridor.
- Keep status LEDs, switches, and unrelated power traces completely outside this corridor.

## 3. Power island (LDOs, buck/boost, load switches, protection)

- Co-locate every IC sharing the same input bus (`VBUS`/`VIN`) or merged output bus (`VTARG`)
  into **one contiguous power island** near the power entry connector or the side that feeds the
  load trunk.
- Order each regulator linearly: `Input cap (≤ 2.5 mm to IN) → IC → Output cap (≤ 2.5 mm to OUT)`.
- Place enable pull-ups/pull-downs and fault pull-ups directly beside their `EN`/`FLT` pins
  (≤ 3.0 mm).
- Place ADC voltage-sense dividers (`R_top`, `R_bot`, `C_filt`) close to the sense tap or MCU
  ADC pin: specifically keep the RC filter capacitor `C_filt` close to the MCU ADC pin (≤ 3–5 mm)
  so high-impedance noise pickup is minimized.

## 4. Repeated I/O interface band (level shifters, buffers, line drivers)

- Treat each IC as an **atomic mini-cluster** rather than building three separate horizontal rows
  (IC row, cap row, resistor row):
  1. Orient the IC so A-side (MCU) faces the MCU and B-side (target connector) faces the connector.
  2. Put the B-side output series resistors (`33 Ω` / `22 Ω`) directly above/outside the B-side
     pins (≤ 3.5 mm), aligned to the connector pin order.
  3. Put the IC's `VCCA` and `VCCB` decoupling caps immediately beside its power pins (≤ 2.5 mm)
     on the left/right shoulder or A-side corner — never in a detached row 7 mm away.
  4. Put direction-control pull-downs (`DIR`) immediately beside the IC's `DIR` pin (≤ 3.0 mm).
- Reorder the mini-clusters horizontally to match the connector pin order and minimize crossings
  with the MCU edge. Check `analyze_board_placement` (`ratsnest_crossings` and `signal_hpwl_mm`)
  after ordering.

## 5. Recommended `set_placement_group` definitions

Always register placement groups before routing so `BOARD_PLACEMENT_GROUP_SPREAD` catches any
accidental drift:

| Group | Members | Suggested `max_span_mm` |
|---|---|---|
| `grp-mcu-decoup` | MCU + all its core/IO decoupling caps | `11.0–14.0` (depends on package size; body-center span) |
| `grp-mcu-xtal` | MCU (or crystal) + `Y*` + load caps + damping R | `9.0–11.0` (with MCU) or `6.0` (xtal loop only) |
| `grp-usb-esd` | USB connector + ESD IC + USB series resistors | `12.0–18.0` |
| `grp-flash` | Flash IC + flash decoupling cap + CS pull-up | `8.0` |
| `grp-pwr-<rail>` | Each regulator/load switch + its `Cin`/`Cout`/bias R | `7.0–9.0` |
| `grp-io-<ic>` | Each level shifter + its decoupling cap(s) + series R | `7.0–9.0` |
