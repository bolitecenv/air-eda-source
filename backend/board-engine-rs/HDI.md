# HDI routing and manufacturing checks

Select the board layer count before applying a JLCPCB HDI preset. A build-up
step adds one dielectric and one copper layer on each face. For example,
10 copper layers with the 2-step profile use L1–L2, L2–L3, L8–L9 and L9–L10
laser pairs, plus the L3–L8 mechanical core. The two-step setting alone
does not provide dielectric thicknesses, a return plane or fabrication approval.

| Geometry | Profile in mm |
| --- | --- |
| Laser drill / land | 0.10 / 0.25 |
| Mechanical core drill / land | 0.15 / 0.35 |
| Through drill / land minimum | 0.25 / 0.45 |
| Laser land to foreign pad | 0.15, provisional |
| Through land to foreign pad | at least 0.20 |
| Hole to hole, same / different nets | 0.13 / 0.24 |
| Hole to trace | at least 0.15 |
| Track width / spacing | 0.09 / 0.09 |

The laser landing clearance is a design assumption. Obtain explicit fabrication
confirmation for the pad combination, via filling, stacking and finish. See the
[JLCPCB HDI guide](https://jlcpcb.com/help/article/hdi-pcb-capabilities-faq)
and [capability table](https://jlcpcb.com/capabilities/pcb-capabilities).
The selected profile assumes ENIG. The physical stackup and via-in-pad
process are checked separately during release. A preview can contain blockers.

HDI A* adds to existing copper. The first pass starts at dense inner balls.
Later passes try wider fanout coverage, additional build-up steps and buried
escapes. Each emitted via occupies only its own layer span. Existing copper,
explicit widths, selected nets and constrained routes are respected. Use the
dedicated routing workflows for differential pairs, length targets and saved
power paths. These still count in the board-wide open connection report.

## Reproducing a local check

Run from the backend directory. Supply a self-contained project with the
profile already selected. Use a new output path for every measurement.

```sh
cargo test --offline --release -p board-engine-rs -p api-rs hdi_
cargo build --offline --release -p board-engine-rs --example measure_board --example diagnose_open
out=$(mktemp -d)
AIR_MEASURE_BOARD_OUT="$out/routed.json" target/release/examples/measure_board "$input" --keep 5
target/release/examples/measure_board "$out/routed.json" --inspect
target/release/examples/diagnose_open "$out/routed.json"
AIR_HDI_PROJECT="$out/routed.json" cargo test --offline --release -p api-rs hdi_local_manufacturing_preview -- --ignored --nocapture
```

The local preview test checks the default laser/core tool sizes, layer-pair
hit counts and Gerber outline. Review its separate blocker list before any
release decision. The connectivity report includes all opens even if the
interactive issue list has reached its display limit.
