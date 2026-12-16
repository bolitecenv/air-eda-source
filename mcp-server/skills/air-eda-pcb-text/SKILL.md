---
name: air-eda-pcb-text
description: Place, inspect, move, update or remove native PCB text with the same stroke font as the editor.
---
# PCB text

Use list_board_texts with project_id. Page by offset and limit. include_readonly also shows imported and part-owned fields. Check editable and coordinates. Use move_refdes for component references and the artwork tools for logos.

Use 10 canvas units per mm. The board is seen from above with Y down. Rotation is clockwise around the text anchor. A back layer defaults to mirrored. Use item.bounds for actual ink extents. Preserve template strings such as `${PRODUCT_NUMBER} Rev.${REVISION}` and check item.shown_text.

1. For example, call find_board_text_space with project_id, text "REV A", layer "back_silkscreen", and height 10. Omit thickness for new legends to inherit the board minimum. Edits preserve the existing width. For an undersized legend, set thickness to the board minimum and verify height is at least twice that width. This samples free rectangles. A failed search does not prove no space exists.
2. Call preview_board_text with those fields and item.x and item.y. For an edit supply id and changed fields only. Review can_apply, issues and possible_overlaps. Only silk receives print checks. Check the board view for nearby components and existing ink. Only use allow_overlap after reviewing conservative bounding boxes. It cannot waive DRC.
3. Call add_board_text or update_board_text with the same input and expected_revision copied verbatim from the preview. For removal use remove_board_text with the exact id and list revision. Refresh after any intervening change.
4. Verify the saved item with list_board_texts. Run board DRC and inspect the relevant Gerber after changing printed legends or project metadata. Fabrication and user layers are documentation layers.
