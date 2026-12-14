# Native copper neck repair

Run from the backend directory using the project JSON with its embedded footprints.
The output path must be new. The travel limit applies to each via in millimetres.

```sh
cargo run --release -p board-engine-rs --example repair_pour_necks -- \
  input.json candidate.json 0.08 --auto
```

The desktop backend can resolve project footprints and preview the same search
without writing a project. Send a JSON body to
`POST /api/v1/projects/:id/board/pour/neck-repair-preview`.

```json
{"max_via_travel_mm":0.08,"length_locked_nets":[]}
```

All nets containing native arcs and both members of every constrained differential
pair have their copper lengths locked automatically. List additional straight-only
matched nets in `length_locked_nets` or append their names after `--auto`.
The separate legacy command without `--auto` takes nominated via IDs instead.

The solver requires native filled zones and assembly checks. It probes the
same minimum width as DFM, finds narrow connections between via-anchored
regions, and tries local stack slides, trace offsets, reinforcement and length
compensation on a snapshot. It can fail on pad-only anchors, branches, complex
chains of narrow regions or insufficient tuning space. It returns no partial
result when any neck remains or the routing and process checks fail.

Inspect `changeset` and `preview` before applying the revision-bound candidate.
The server also reports changed process confirmations and informational issues.
A geometric repair grants no manufacturing approval. Keep automatic application
disabled if `preview.safe_to_apply` is false.
