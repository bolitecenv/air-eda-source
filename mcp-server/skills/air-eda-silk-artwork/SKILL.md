---
name: air-eda-silk-artwork
description: Place SVG marks and raster images on PCB front or back silkscreen and verify the actual printed legend.
---

# Silk artwork

1. Use check_board_artwork on the intended project. Keep the source board intact when a comparison copy is requested. Use only supplied or authorized artwork. Supply image bytes in artwork.source as a base64 data URL up to 3 MiB. For monochrome artwork, outline SVG text and expand symbols, clips, gradients and dashed strokes first. PNG, JPEG and WebP are thresholded locally. Alpha below 128 is transparent. Dark ink is the default. Set invert true for light marks.
2. Call find_artwork_space with artwork.side (front or back), width and height. Coordinates use the top view and 10 units per mm. The origin is the board editor origin. Placement uses the center. Back reflection is automatic. Do not mirror the source a second time.
3. Call preview_board_artwork using the same settings plus x, y, source and name. Omit height for the source aspect ratio on initial import. Rotation is clockwise in degrees. Threshold spans 0–255, smooth spans 0–1. Set include_regions for the before/after contours. Review changes in area and possible overlaps, especially fine lines, legends and exposed contacts. Prefer moving or enlarging a mark before losing small details. Automatic correction is enabled by default. Do not claim barcode readability.
4. Call import_board_artwork with the reviewed settings and expected_revision from the preview. For edits supply id to preview and update_board_artwork. Changes merge into original settings. Unlock separately before editing. Use remove_board_artwork with id and a current revision when requested. Re-preview on conflicts.
5. Run check_board_artwork, board DRC and DFM after changes to placement or mask openings. For monochrome, verify the corresponding Gerber legend (GTO or GBO) and the printed-side orientation. Record unchanged connectivity and copper layers for a silk-only change.

## Full-color proofs

Read `check_board_artwork` for the palette, layers, image flags, constraints and revision. Use `set_board_color_silk` with that expected_revision and the complete settings object. Keep existing overrides unless explicitly changing them. An example palette is

```json
{"front":{"base":"#123129","ink":"#ffffff"},"back":{"base":"#f5f3e4","ink":"#143f32"},"overrides":{},"mask":"unknown","finish":"unknown","outer_oz":0}
```

Overrides use the exact rendered part ID, drawing ID, standalone text ID or monochrome artwork ID. Keep unknown process values until the project specifies them. The print base is independent of the physical mask. For JLCPCB, check 2/4 layers, white mask, ENIG and 1 oz outer copper. Changing these declarations does not change the physical stackup.

Set artwork.original_color=true in preview and import to preserve the source colors. Nonzero opacity defines coverage. Threshold and inversion apply to monochrome only. Inspect SVG, PNG or PDF proofs on both faces. Standard Gerber and production packages are blocked in this mode. Even an empty color_problems list does not qualify an order. Do not claim EasyEDA Pro output compatibility. To restore monochrome on request, preview and update color images with original_color=false before sending settings=null with the latest revision.

Synthetic air-ink-2l and air-ink-4l coupons were validated through an EasyEDA Pro extension and EasyEDA's own Gerber export. For that workflow verify both faces in JLCPCB Gerber Viewer 2D and select Advanced Options → Silkscreen Technology → EasyEDA multi-color silkscreen. The ordinary Silkscreen field can still read Black. Never infer color selection from the upload success message alone.

The Manufacturing outputs dialog can generate a local .eext for boards with 2 to 20 copper layers (even counts only) with straight polygon edges, line and arc tracks, through vias, fixed copper fills, rotated circular/rectangular SMD or round-drilled plated pads and custom mask openings. Boards with four or more layers also support blind, buried and outer adjacent microvias. Larger layer-specific lands use additional fixed copper. For HDI, check the matching via-process.json against every layer-pair drill file and land. Confirm laser drilling, fill, cap and compatibility with color printing separately with the fabricator. The eight-layer coupon was checked in EasyEDA Pro Gerber output only. Never submit AIR-Preview files. Re-export after routing edits because the transferred fills cannot reflow. Verify the separate via covering option and physical stackup before ordering. Preserve the original geometry and report blockers. The extension contains board artwork and copper. Only import a trusted local export into a new EasyEDA Pro project with permission to share that board. This is a bare-board transfer, not an assembly package or a release check.

JLCPCB multicolor is limited to two and four layers. Check project.design_rules.via_in_pad_plan and all via stack filling/capping flags even when color_problems is empty. Treat any requested fill, cap or via-in-pad process as review only. The four-layer one-step HDI test quote showed both HDI and multicolor charges with white mask, ENIG, 1 oz and Plugged. Buried vias and lamination required manual quotes. Selecting either Epoxy Filled & Capped or Copper paste Filled & Capped disabled multicolor. Never substitute Plugged for required fill or capping. Confirm the scope of laser via filling separately with the vendor.
