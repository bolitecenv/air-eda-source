---
name: air-eda-silk-artwork
description: Place SVG marks and raster images on PCB front or back silkscreen and verify the actual printed legend.
---

# Silk artwork

1. Use check_board_artwork on the intended project. Keep the source board intact when a comparison copy is requested. Use only supplied or authorized artwork. Supply image bytes in artwork.source as a base64 data URL up to 3 MiB. Outline SVG text and expand symbols, clips, gradients and dashed strokes first. PNG, JPEG and WebP are thresholded locally. Alpha below 128 is transparent. Dark ink is the default. Set invert true for light marks.
2. Call find_artwork_space with artwork.side (front or back), width and height. Coordinates use the top view and 10 units per mm. The origin is the board editor origin. Placement uses the center. Back reflection is automatic. Do not mirror the source a second time.
3. Call preview_board_artwork using the same settings plus x, y, source and name. Omit height for the source aspect ratio on initial import. Rotation is clockwise in degrees. Threshold spans 0–255, smooth spans 0–1. Set include_regions for the before/after contours. Review changes in area and possible overlaps, especially fine lines, legends and exposed contacts. Prefer moving or enlarging a mark before losing small details. Automatic correction is enabled by default. Do not claim barcode readability.
4. Call import_board_artwork with the reviewed settings and expected_revision from the preview. For edits supply id to preview and update_board_artwork. Changes merge into original settings. Unlock separately before editing. Use remove_board_artwork with id and a current revision when requested. Re-preview on conflicts.
5. Run check_board_artwork, board DRC and DFM after changes to placement or mask openings. Verify the corresponding Gerber legend (GTO or GBO) and the printed-side orientation. Record unchanged connectivity and copper layers for a silk-only change.
