# Reproducing the dense multilayer benchmark

Run from the backend directory with a self-contained AIR-EDA project.
The blank input must keep the component library, placed parts, net assignments,
stack, board outline, zones, keepouts and design rules. Remove routed copper,
vias and cached fills. Keep any drawings that define the outline.

The first command below measures the blank board. The router regenerates the
planes and their stitches. The second routing invocation continues from the
saved copper, with the blank board's original drawings held fixed.
Use a fresh output directory for every experiment.

```sh
cargo build --release -p board-engine-rs --example measure_board
export RAYON_NUM_THREADS=8 AIR_MEASURE_PROGRESS=1
measure=target/release/examples/measure_board
out=$(mktemp -d)
"$measure" bare.json --inspect > "$out/bare.verify"
AIR_MEASURE_BOARD_OUT="$out/initial.json" "$measure" bare.json 0 1 > "$out/initial.run"
"$measure" "$out/initial.json" --inspect > "$out/initial.verify"
AIR_MEASURE_BOARD_OUT="$out/refined.json" "$measure" "$out/initial.json" --resume bare.json > "$out/refined.run"
"$measure" "$out/refined.json" --inspect > "$out/refined.verify"
```

A zero time limit lets the initial search finish. In dense conventional
multilayer mode, continuation tries coarser grids and can relocate generated
vias. It stops after a full sweep without a verified decrease in physical
opens, on cancellation, or when all connections are complete. The progress
counter resets on resume. Use the physical totals in the saved measurements.

For each stage, compare the run's `start` with the preceding inspection's
`end` and its `end` with the reloaded inspection's `end`. Check the missing
counts by net. Total improvement can hide a loss on another net when comparing
different initial routing strategies. Plane connections count towards the
physical total even on the blank board.

Compare individual short violations against the blank board. Equal aggregate
counts alone do not prove that there are no new shorts. Check endpoint offsets
separately from connectivity. Overlapping rounded tips can make electrical
contact even when their centers differ. The connectivity metric does not
establish length matching, signal integrity or fabrication readiness.
