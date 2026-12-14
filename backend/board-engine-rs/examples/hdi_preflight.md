# HDI launch diagnostics

Run these commands in the backend workspace with two exports of the same
board. The base export includes the original copper and live zones. The
routed export must preserve that copper as a prefix and keep the other
project fields unchanged.

```sh
cargo run --release -p board-engine-rs --example hdi_access -- base.json routed.json > access.json
cargo run --release -p board-engine-rs --example hdi_preflight -- base.json launch-results
```

Use a fresh output directory. Both tools work on in-memory copies. The CLI never applies a probe to the input. Optimized HDI routing can use
the same solver on its own in-memory copy with the input zone settings and
standard lasers only.

## Existing opens

Each row describes one connection between two pad-bearing islands in the
routed project. For each island the tool checks the same set of pads on both
exports. It samples eight directions and tests centered, adjacent-layer
lasers to a depth of two layers from the mounting face. An inner result
counts a pad once, at the first depth that permits a trace. The blocker
histogram records the first failed laser check per pad.

- `local_exits` means both islands still have at least one local option.
- `lost_after_routing` means at least one island lost its last sampled option.
- `limited_on_base` means the initial copper already limits the sample.

These are screening results. The two ends can have mutually incompatible
options. A blocked sample does not exclude other directions, off-center
launches, branches, or a different allocation of copper.

## Joint trials

This experiment targets two build-up layers with live L2 GND fills and
differential pairs referencing L2. It detects packages with at least 32
round, equal-dimension, non-plated pads on either face. Only pads on nets
with at least two resolved terminals enter the denominator.

| Trial | L2 GND clearance | Laser land / drill in mm |
|---|---|---|
| A | Input | 0.250 / 0.100 |
| B | 0.20 mm | 0.250 / 0.100 |
| C | Input | Also allow 0.225 / 0.075 for pair launches |
| D | 0.20 mm | Also allow 0.225 / 0.075 for pair launches |
| E | 0.20 mm | Standard centred lasers, full enclosure of the land by a wide trace |

E is a separate comparison. It moves the round cap of a wide trace along
its own outgoing ray by 0.025 or 0.050 mm, retaining the full specified
width. The via stays centred. The cap must cover the entire via land
plus at least 0.025 mm. This trial can move neighbouring launches as a
group and checks the refill after each accepted change. The normal A*
pass does not use shifted caps. In the site JSON, compare `start` to
`via_center` for this offset and `via_center` to `center` for laser position.

Small lasers may shift together within a pair to clear adjacent launches.
Offsets are bounded by the available pad area. This option requires
separate manufacturing review. Trial settings do not alter the source.

Each trial writes a JSON report. A verified trial also writes a
`*-probe.json` project containing open test segments. Do not use it for
fabrication or count its stubs as routed nets.

- `depth` counts transitions from the mounting face. Null means unselected.
- Site coordinates, widths, land diameters and zone clearances in trial
  JSON use canvas units (10 per mm). Access rows label mm explicitly.
- Pair launches have equal local lengths on matching layers at both
  polarities of each participating BGA. The probes extend 0.40 mm for
  0.20 mm clearance and 0.43 mm for the 0.25 mm input to extend past the
  local reference cutout. Scalar probes extend 0.45 mm or stop on an
  adjacent same-net pad center at 0.40 mm. Wide rails can use the same
  exact junction on inner layers. Duplicate reversed segments and folds
  back across the shared joint are rejected.
- `verified` checks the chosen subset for copper DRC, design intent,
  endpoint gaps and reference coverage after refill. It does not certify
  perimeter escape, recoupling, complete length matching or manufacturability.
- The solver uses bounded search and local repair. Counts are feasible
  selections, not a certificate of maximum capacity.
- Each entry of `exclusive_sites` is a pair of pads for which both have
  nonempty domains but no combination of the sampled exits is compatible.
  This is a property of this limited set of shapes, not a proof that
  routing the net is physically impossible.

## Full-board validation

Start with the original unmodified project or a separately approved copy.
The examples require self-contained footprints. Keep the input traces and
vias, including the outline. Use a new output filename for each run.

```sh
AIR_MEASURE_BOARD_OUT=routed.json cargo run --offline --release -p board-engine-rs --example measure_board -- base.json --keep 8 > run.json
cargo run --offline --release -p board-engine-rs --example measure_board -- routed.json --inspect > inspect.json
cargo run --offline --release -p board-engine-rs --example hdi_access -- base.json routed.json > remaining.json
```

The full-board pass generates an independent A* candidate using launch
depths and directions from the verified subset. It never copies probe
segments. The scalar pass excludes length-locked nets, power paths, GND
and pair members. Separate pair candidates use the outer row of round
package pads to choose the first and last straight lengths. Actual paired
traces must pass the existing skew, clearance and reference checks before
transfer. The final pass tries up to 24 local exchanges, rebuilding up to
three generated two-pin blockers near a stack together with the open net.

Compare `end` on reload to `end` in the run. Check the fixed prefix with
`hdi_access`. The `hdi` inspection block counts full physical pair connections,
partially connected pairs and non-coincident overlapping 45-degree tips.
It checks the refilled ground, pair rules and design intent. These metrics
do not certify impedance, assembly, or fabrication. An empty copper DRC
result can still accompany open connections.

### Replaying the final HDI pass

For an unfiltered optimized HDI run with differential constraints and at
least eight passes, the router now tries joint recovery after local
exchange. To evaluate this stage alone on a previously routed snapshot,
use the original project as the fixed copper prefix. Only use a snapshot
whose entire added suffix may be rerouted. Use a new output filename.

```sh
cargo run --offline --release -p board-engine-rs --example hdi_close -- base.json routed.json closed.json
cargo run --offline --release -p board-engine-rs --example measure_board -- closed.json --inspect
cargo run --offline --release -p board-engine-rs --example hdi_access -- base.json closed.json
```

Compare the reloaded open count, pair continuity, reference support,
endpoint gaps, copper violations, via count and short zigzags. A pair
reservation can fail if the displaced nets cannot be restored. At a
centered launch, check the adjacent via radius plus plane clearance
plus half the trace width against the pitch before increasing search
limits. A deficit at the launch point persists in every exit direction.

For a snapshot already through local recovery, append `--extended-only`
after the three filenames to replay phases 13–16 alone. By default
`hdi_close` runs both stages. The extended pass considers radial starts
on filled, capped lands with the full trace cap on copper. It checks
both polarities against nearby occupied and requested via positions,
then tries shallow and buried escapes with wider reroute windows.
The last sweep may slide free single-net tips within a terminal to
remove short reversals. It keeps the original fixed prefix.

For a pitch P, an offset limited to R can put the trace endpoint at
most sqrt(P² + R²) away from the nearer of two opposite neighboring
via centers. With P = 0.4 mm and a 0.09 mm trace on a 0.25 mm land,
R is at most 0.08 mm. The resulting 0.408 mm falls short of 0.420 mm
when both neighbors perforate that reference plane. A single-neighbor
probe cannot establish that a full BGA assignment is feasible.

### Internal via recovery

Use `--transitions-only` on a snapshot through phase 16 to run internal
via recovery, mixed-depth wide-net fanout and final trimming. These also
run at the end of normal recovery. A trial removes generated internal
transitions close to the proposed landing, never through vias, surface
vias or the caller's fixed prefix. Affected nets must recover their pad
groups before the candidate can be accepted. Changing the second laser
does not remove the L1–L2 antipad.

Use `--trim-only` to replay only the DFM cleanup on a partially routed
snapshot. It uses the project's assembly DFM setting. The geometric
endpoint gap metric and DFM_DANGLING_TRACE measure different defects.
Check both, and check single-layer via findings after removing stubs.

### Congestion recovery and alternative reference plane

To replay the last pass on a phase 17 output, append `--congestion-only`
to `hdi_close`. It expands the via exchange window for wide rails, runs
a reverse search on the remaining signals, then restores displaced copper
that passes collision checks before reconnecting affected nets. The full
run includes this pass. Compare pad groups, the open list and the DFM
report on reload. The pass never changes the stack or design rules.

For a comparison only, generate a separate pair of 10-layer snapshots
with an extra L4 ground zone under L3 and the same clearance as L2.

```sh
cargo run --offline --release -p board-engine-rs --example hdi_reference -- base.json routed.json new-directory
```

The directory must be new. Only untouched pairs with both legs open on
the L2 reference are reassigned. Run subsequent trials with the returned
base and routed files together. The check requires actual GND pad contact
on at least one L4 region, unchanged existing reference support and clean
copper DRC. Check each new route against the refilled copper. Physical
connectivity and local projection tests do not establish impedance or
return-current performance.
