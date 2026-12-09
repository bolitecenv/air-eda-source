# Working with mechanical CAD

The board and its enclosure meet at a few numbers: the outline, the mounting holes,
the connector positions and how tall each part is. AIR-eda exchanges them as two files
each way, in one frame: millimetres, X right, Y up, Z = 0 on the board's bottom face,
origin at the outline's lower-left corner.

## Board → CAD

`export_board_3d(project_id, output_dir)` writes:

- `<id>.step` is an exact STEP assembly. It has the board solid (true outline, cut-outs,
  drilled holes) and each part as a product named by its reference designator, carrying
  the part's 3D model.
- `<id>.mech.json` holds the same geometry as numbers:
  - `frame` and how to map back to canvas units;
  - `board` (thickness, outline edges);
  - `holes`;
  - `parts[]` (side, `origin`, axes, `body_bounds`, `height_mm`);
  - `zones` (keep-outs and height limits);
  - `mechanical_fingerprint`.

Drive CAD sketches from the numbers in mech.json; use the STEP only to check fit.
In SolidCraft, open the STEP with `open(path, names: "instance")`.

Only `"model"` and `"declared"` heights are verified part heights. `"model"` comes from an
explicit 3D STEP model and is never less than the real part; `"declared"` is a datasheet
height someone recorded with its document. `"parametric"` comes from AIR-eda's built-in
pure-Rust parametric 3D generator for standard SMD/THT packages (chips, LEDs, QFN/DFN,
SOIC/VSSOP/SOT/QFP, crystals, pin headers/sockets, USB receptacles, switches, electrolytics,
DIP, shrouded connectors) — it produces accurate coloured multi-solid STEP geometry without
needing KiCad, though tight lid clearances should still be verified against the exact part's
datasheet (`declared_height` overrides parametric height). `"none"` marks non-populated
mechanical features (mounting holes, fiducials, test points) which emit no 3D body. `"unknown"`
marks a 1 mm placeholder for unrecognised custom footprints: give that footprint a model or a
height (below) before designing a lid over it. For through-hole leads, `protrusion_other_side_mm`
says how far they stick out below the board. Pass `fetch_official_models=true` to `export_board_3d`
in desktop mode if you also want to download and SHA-256-cache official KiCad STEP files on demand.
`model_source: "contributed"` marks a model or height shared by a user (with its `contribution` id
and review status).

## Parts without a model (and authoring custom 3D models in SolidCraft)

AIR-eda does not author 3D meshes inside the PCB editor. Instead, when a part needs a real
mechanical 3D model (or you want to replace a parametric/local KiCad model with an exact
datasheet body), build the STEP model in mechanical CAD (for example **SolidCraft over MCP**)
from the footprint's pad geometry and datasheet dimensions, then attach it to AIR-eda.

Model priority on desktop: **user/shared contributed model (`contributed`) > locally installed
or cached official KiCad STEP (`official`) > built-in pure-Rust parametric 3D (`parametric`) >
placeholder box (`box`)**.

### Coordinate conversion: AIR-eda footprint → SolidCraft (mm)

1. Call `get_footprint_geometry(footprint_ref)` to read `origin: [ox, oy]`, `body`, `pads[]`,
   and `silk[]` (all in canvas units: **10 canvas units = 1 mm, Y down**).
2. Convert every pad center and feature into the STEP model's native mechanical frame
   (**mm, X right, Y up, Z = 0 on the PCB mounting face, +Z upward away from the board,
   -Z downward through the board for THT leads**):
   - `pad_cx_mm = (pad.x + pad.width / 2 - ox) / 10`
   - `pad_cy_mm = -(pad.y + pad.height / 2 - oy) / 10`
   - `pad_w_mm = pad.width / 10`, `pad_h_mm = pad.height / 10`
   - Silkscreen point `[sx, sy]` → `[(sx - ox) / 10, -(sy - oy) / 10]`
3. Model the part in SolidCraft in millimetres directly in this frame (so `offset: [0, 0, 0]`
   and `rotate: [0, 0, 0]`):
   - Seat SMD leads/body bottom at `Z = 0` (must not sink below `Z = -0.3 mm`).
   - Align leads/terminals to `(pad_cx_mm, pad_cy_mm)` so `pad_overlap` is high and Pin 1 /
     connector openings face the exact footprint orientation.
   - Extend THT pins/shield tabs into `-Z` by their real tail length below the mounting face.
   - Export as STEP AP214 (`.step`, units in mm, ≤ 16 MiB).

### Preview, attach, and share

Models and heights are shared by `(footprint_name, land_pattern)` fingerprint: one contribution
reaches every project whose footprint has the same library name and pads, KiCad imports included
(at any rotation, on either side).

1. `preview_footprint_model(project_id, part, step_path | model_id, license, source)` with
   the part's STEP model (self-made in SolidCraft with `license: "self-made"`, or from the
   manufacturer with a redistributable licence), and/or `declared_height {mm, document}` from
   the datasheet. Read `problems`, `warnings`, `model.pad_overlap`, `model.underside_mm`, and
   `model.suggested_offset`; adjust `offset`/`rotate` (or fix the SolidCraft model) and preview
   again until `problems` is empty and the model sits cleanly over the pads on `Z = 0`.
2. An imported footprint with no recorded name lists `candidates` with the same pads.
   Confirm the library footprint from the datasheet or the KiCad project, then
   `set_footprint_library_name(project_id, parts, footprint_name)`. If that name is a KiCad
   library footprint with a bundled model and the same pads, or a candidate already has a
   model, that is all: the parts now use it.
3. Ask the user, then `contribute_footprint_model` with the same arguments. Accepted licences:
   `self-made`, `CC0-1.0`, `CC-BY-4.0`, `CC-BY-SA-4.0`, `KiCad-libraries`,
   `manufacturer-redistributable` (with the terms page as `source.url`).
4. Export again with `export_board_3d`: the part now has `geometry: "model"`,
   `height_source: "model"` (or `"declared"`), and `model_source: "contributed"`, and updates
   live in the 3D viewer and DRC height checks.
5. **PC app ↔ Cloud sharing**: When signed into the cloud in AIR-eda Desktop, open
   **部品ライブラリー → 3Dモデル** to publish local self-made models to the cloud shared
   library (**クラウドへ公開**) or pull cloud-shared models onto this PC (**クラウド共有モデルを同期**
   / **このPCへ取り込む**; desktop also syncs cloud-shared models automatically on sign-in
   without overwriting locally authored models).

A footprint that already has a bundled server model pack entry cannot be replaced on the hosted
server. Only the author or an administrator replaces (`expected_revision`) or removes
(`remove_footprint_model`) a contribution.

## CAD → board

Write `mechanical-constraints.json` in the same frame:

```json
{
  "schema": "air-eda.mechanical-constraints/1",
  "based_on": "<mechanical_fingerprint from the export>",
  "outline": {"kind": "polygon", "vertices": [{"point": [0, 0]}, {"point": [60, 0], "corner": {"kind": "fillet", "radius_mm": 3}}, {"point": [60, 40]}, {"point": [0, 40]}]},
  "parts": [
    {"refdes": "J1", "origin": [52.0, 20.0], "rotation_deg": 90, "tolerance_mm": 0.1, "reason": "USB-C opening"},
    {"refdes": "H1", "hole_center": [3.5, 3.5], "reason": "M3 boss"}
  ],
  "height_limits": [{"polygon": [[0, 0], [60, 0], [60, 40], [0, 40]], "side": "top", "max_height_mm": 8.0, "reason": "lid"}],
  "keepouts": [{"polygon": [[20, 15], [30, 15], [30, 25], [20, 25]], "side": "both", "reason": "boss"}]
}
```

Then:

1. `preview_mechanical_constraints(project_id, constraints_path)`. The constraints become
   ordinary board operations, previewed on a copy. The result lists:
   - the operations;
   - `revealed_intent_issues`: parts taller than a limit (`BOARD_COMPONENT_HEIGHT`), parts
     of unknown height inside one (`BOARD_COMPONENT_HEIGHT_UNVERIFIED`), and parts in a
     keep-out. These are what the constraint is for, so they do not block applying it.
   - `candidate_id`.
2. Show the user the operations and the revealed issues, then
   `apply_board_candidate(project_id, candidate_id)`.
3. Fix the revealed issues in placement: move the part, choose a lower part, or agree a
   different limit with the user.
4. Export again before the next round, and quote the new fingerprint.

The constraints file is the whole truth about the zones it creates (`mech-…` keep-outs):
a zone it no longer lists is removed. Parts it fixes are locked with reason
`enclosure: …`. Moving or unlocking an already locked part needs `unlock_locked`.
Constraints written against an older export are refused, because the frame may have
moved. Pass `allow_drift` only when the user accepts that.
