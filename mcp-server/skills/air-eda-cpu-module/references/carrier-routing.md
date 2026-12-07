# Dense carrier routing

Use this when a carrier's routes are individually feasible but conflict when
combined, especially around a fine-pitch board-to-board connector or peripheral IC.

- Reserve neighboring signal and plane-stitch escapes together. A short ground
  stub can enclose the only escape of an adjacent supply or signal pin. Include
  that stub's explicit removal and replacement in the same previewed candidate,
  and require every ground endpoint to remain connected. Moving a via also
  changes obstacles on all copper layers; audit the complete replacement fanout.
- When repeated routing-order changes stall, retain complete candidate routes
  for all nets in a negotiated cost field. Accumulate history at actual conflict
  locations. Penalizing the whole length of every ripped-up net can starve its
  unavoidable terminal escape and cause oscillation. Stop when the conflict set
  stabilizes and inspect those specific pin/via neighborhoods; do not keep
  increasing search budgets without new geometry evidence.
- For a serial route through three or more terminals, reserve earlier legs
  against retracing while routing later legs. A nearest-neighbor ordering may
  put a fine-pitch terminal in the middle despite having only one available
  escape. Consider making that terminal an end and passing through a roomy
  header pad, or reflow its adjacent fanout as one unit. Preserve the intended
  signal topology and assess the extra length for the interface's speed.
- Smoothing must inspect other runs on the **same** net too. A shortcut that
  clears every foreign net can still retrace another leg or bypass a required
  terminal. Check crossings and graph degree after simplification; retain an
  original run when its proposed shortcut fails this audit. Tiny grid-to-pad
  tails may be folded into the exact pad vertex only when that change preserves
  clearance and topology.
- After full connectivity and save/reload, review each relevant power sink with
  explicit current, copper thickness and voltage-drop assumptions. A typical
  datasheet current is not a guaranteed maximum. Widen trunks only inside the
  observed trace/pad/via and differential-reference envelopes; record retained
  narrow-neck IDs and widths. Preview the complete widening, reload, and repeat
  every sink calculation. A DC estimate does not validate switcher loops,
  decoupling, return impedance, USB current policy or transient behavior.

The CPU-base example in `docs/agents/cpu-base/routing/` records this workflow:
`scalar-completion.evidence.json` proves whole-net closure and retained pair
integrity; `power-width.evidence.json` records the later per-sink improvement.
Its helper scripts are board-specific candidate generators, not a released
general autorouter. Do not replay coordinates on a different placement.
