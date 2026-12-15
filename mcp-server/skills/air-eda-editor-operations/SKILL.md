---
name: air-eda-editor-operations
description: Use AIR-eda editor commands for guarded undo and redo, pours, neck repair, Bézier handles, span tuning, connected drag, buses, schematic annotations and library primitives.
---

# Edit a design through MCP

Identify the project and active sheet first. Ask the editor to finish pending local edits before operating on the saved model if that state matters. Save a project version or work on a copy for multi-step changes. Record connectivity, DRC, integrity and critical lengths before and after PCB edits.

## Three ways to review changes

- For update_pour, fill_pours, unfill_pours, route_bezier, tune_trace_span and edit_sheet_annotations, omit commit_token. Inspect the preview. Repeat the identical arguments with commit_token set to the returned review_token to write. If the input or revision changes, preview again. Geometry previews alone do not certify manufacturability.
- For preview_neck_repair, preview_connected_drag, preview_bus_route and preview_bus_vias, inspect preview.candidate_id and preview.base_revision. Use apply_board_candidate only after reviewing the exact candidate. Discard stale candidates. Drag and bus previews are lightweight. Even safe_to_apply does not imply full DRC. Do not apply regressions automatically.
- For undo_project_edit or redo_project_edit, read get_edit_history immediately before moving one step. Verify the intended author, rationale and direction, available=true, expected_revision from revision and expected_changeset_id from the matching head. Do not undo another user's edit. If history changed, stop and reassess. Library records and saved versions have separate histories.

## Copper and planes

Use 10 board units per mm, top view, positive Y down. Fields ending in _mm accept millimetres. List existing native zones with get_board or get_project. Prefer zone_ids over all=true. Unfill retains the boundary. Use update_pour to change only requested fields, then fill_pours and verify plane continuity. Review other layers and returns. Imported KiCad fills may require editing at the source. For a neck, review movements and locked lengths per skill://air-eda-power-integrity/SKILL.md. Use cancel_autoroute only to stop the intended running job and recheck get_route_progress.

For route_bezier begin on a saved pad, start_via_id or continuation. Use control_points for two absolute board points with exact snapped start and end, or pass handles. Each handle [u,v] is a longitudinal and transverse fraction of the chord. For start A, end B and D=B−A, the cubic control point is A + u D + v [−Dy,Dx]. Use ascending u within 0.05–0.95 and v within ±1.5. Start with [[0.3,0.12],[0.7,-0.12]] for an S curve. Confirm the resolved net, snapped endpoints and stored layer. Inspect returned trace_ids after commit.

For preview_connected_drag supply picked_id, the contiguous trace_ids when relevant, grab and cursor. For a single endpoint specify drag_endpoint start or end. Confirm the original anchors, branches and via connections after applying. For buses, select 2–32 sources in lane order using exact pad coordinates, pin and component identity or saved tip_trace_id and end coordinates. Each lane needs net_name and width. Use preview_bus_route then apply. Re-read the persisted tips before preview_bus_vias with layer and next_layer. A preview alone cannot supply persisted via IDs. After changing layers, continue from start_via_id. Check lane order, crossings, returns and skew.

## Sheet and library operations

List annotations by module_id. Supply a changes array to edit_sheet_annotations. Use add, replace or delete by ID. A replacement needs the complete item. Sheet text uses its baseline, rectangles use the top-left corner with positive dimensions. Keep loose wires intact.

Library commands affect the canonical library, potentially beyond this project. Confirm the intended scope before saving. Use list_editor_libraries and get_editor_library. Copy document_id, kind, item IDs and base_revision from the current record. Use document coordinates. Symbols use mm and footprints use 10 units per mm. For edit_library_items provide 1–256 changes, using add with a complete item, set with id and patch, move with id and dx/dy, rotate for one quarter turn, or delete with id. For footprint pads, x/y describe the top-left of the pad bounds. Footprint drawings become silk polylines. Verify validation, units, pin numbers, electrical types, pad dimensions, holes, side and the bounds of every changed primitive. Preserve a copy of the original record. After authorization to change the library, repeat the preview with commit_token and confirm_library_write=true. Read back the saved record because IDs may change. Check which projects use pinned definitions before expecting the changes to propagate.
