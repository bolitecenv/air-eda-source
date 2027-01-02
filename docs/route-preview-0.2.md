# Migrating route-preview-rs from 0.1 to 0.2

Seven Rust entry points in `route_preview_rs::via_clearance` now take grouped coordinates.
Update the source checkout and any version constraint on the path dependency together.
Update your workspace lockfile with `cargo update -p route-preview-rs` and review the diff.
Rebuild the Rust consumer and any WASM bundles from the same source revision.
The project file format, serialized geometry, JavaScript interface and MCP calls are unchanged.

Use `[x, y]` for a point and `[[x1, y1], [x2, y2]]` for the track start and end.
All lengths and coordinates still use canvas units (10 units per mm).
Supply full diameters and full track width. Preserve the existing coordinate system,
layer indices, endpoint order, same-net flag and tolerance.

| Function | 0.1 arguments | 0.2 arguments |
|---|---|---|
| via_track_gap | x, y, d, x1, y1, x2, y2, w | [x, y], d, [[x1, y1], [x2, y2]], w |
| check_via_vs_track | x, y, d, x1, y1, x2, y2, w, min, same_net, eps | [x, y], d, [[x1, y1], [x2, y2]], w, min, same_net, eps |
| check_via_vs_via | x1, y1, d1, x2, y2, d2, min, eps | [x1, y1], d1, [x2, y2], d2, min, eps |
| check_via_vs_via_drill | x1, y1, drill1, x2, y2, drill2, min, eps | [x1, y1], drill1, [x2, y2], drill2, min, eps |
| check_hole_vs_track | x, y, drill, x1, y1, x2, y2, w, min, eps | [x, y], drill, [[x1, y1], [x2, y2]], w, min, eps |
| check_hole_vs_via_land | x, y, drill, ox, oy, land_d, min, eps | [x, y], drill, [ox, oy], land_d, min, eps |
| ViaClearanceScene::check_with_spec_and_drill | x, y, d, drill, span, layer_count, outline | [x, y], d, drill, span, layer_count, outline |

`d` is the copper diameter. `drill` is the hole diameter. Return types and signed-gap semantics are preserved.
For example, a via center 6 units from the track centerline, with a diameter of 4 and a track width of 2, leaves a gap of 3 units (0.3 mm).

```rust
use route_preview_rs::via_clearance::via_track_gap;

// 0.1: via_track_gap(13., 17., 4., 7., 23., 19., 23., 2.)
let gap = via_track_gap([13., 17.], 4., [[7., 23.], [19., 23.]], 2.);
assert_eq!(gap, 3.);
```

The lower-level `via_via_gap` and `via_drill_gap` signatures still take individual coordinates.
From `backend/`, run `cargo test --locked -p route-preview-rs -p board-engine-rs` and
`cargo clippy --locked --workspace --all-targets -- -D warnings`.
For rollback, restore the previous dependency commit, callers and Cargo.lock together.
