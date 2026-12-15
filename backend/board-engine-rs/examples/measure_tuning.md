# Batch length tuning

The dense job accepts a routed project and a set of signal groups. Use the
length-match panel's **Dense group tuning** file picker, or run this example
from the backend workspace with a self-contained project.

```sh
cargo run -p board-engine-rs --example measure_tuning -- input.json groups.json tuned.json --dense
cargo run -p board-engine-rs --example measure_board -- tuned.json --inspect
```

Use a new output path for each trial. A group is an array of at least two
paths. Each path lists one adjustable net followed by optional fixed series
sections. For example, the clock below crosses a series resistor. Only the
first section can be extended. A net must occur at most once across all paths.

```json
[
  [["DQ0"], ["DQ1"], ["DQS_P"], ["DQS_M"]],
  [["CLK", "CLK_R"], ["CMD"]]
]
```

The engine takes the longest original path in each group as its target. It
measures trace centerlines in the board plane. Give it point-to-point nets.
It sums all copper segments bearing a net name, so a branched topology is not
a pin-to-pin delay model. The example does not infer package delays, via
barrel length, return-path delay, propagation velocity or allowed skew.

The job can move other selected nets, reuse HDI via stacks on another layer
and add traces between existing via lands to restore cut pours. It runs the
fixed-length simplifier before committing. It returns an error and leaves the
input unchanged if it cannot reach the length targets or pass the final board
checks. Inspect the output separately for manufacturing and signal integrity.

The shared compute request is `match_lengths` with `options.dense_groups`
equal to the JSON array above. Do not pass a manual target, net filter or
reconstruction-only flag with these groups. The ordinary generator is
available via `--generate`. With neither switch, the example only simplifies
existing routes at their individual lengths.

## Bézier approaches

In the PCB editor, select the tuned nets in Length Match and choose
**Route meander approaches with Bézier curves**. The same operation is
available on a saved board through the measurement tool.

```sh
cargo run --release -p board-engine-rs --example measure_tuning -- tuned.json groups.json curved.json --bezier
cargo run --release -p board-engine-rs --example measure_board -- curved.json --inspect
```

The generator uses a continuous single-layer trace chain as a guide. It
requires one centred, semicircular interactive meander (lt- traces) with
straight leads and copper on both sides. It fits cubic spans between the
terminals and the tuning window and stores them as tangent circular arcs.
It can keep a constrained section straight, adjust amplitude, or add up to
three folds at the existing pitch to recover the original planar length.
It skips branches, changes of width or layer, and unsupported wave shapes.

Check the saved result for endpoint gaps, pair skew, plane coverage, DRC,
and changed manufacturing advisories. The fit preserves tangents, with no
guarantee of continuous curvature or matched electrical propagation delay.
