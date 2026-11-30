"""Read-only native KiCad text geometry. No project plugins or files are executed.
The result contains rendered document geometry, not a copy of KiCad's font data.
"""
import json
import os
import sys


def main():
    import wx
    app = wx.AppConsole()
    import pcbnew
    board = pcbnew.LoadBoard(sys.argv[1])
    with open(sys.argv[2], encoding="utf-8") as source:
        source_fields = json.load(source)
    output = {"engine": "KiCad " + pcbnew.Version(), "texts": [], "errors": []}
    seen = set()

    def point(p):
        return [p.x / 100000.0, p.y / 100000.0]  # nm -> canvas

    def text(item, owner=None, role="user"):
        identity = item.m_Uuid.AsString()
        if identity in seen:
            return
        seen.add(identity)
        record = {
            # Board.GetLayerName may be a user alias (e.g. "Top Legend").
            # The importer needs the canonical physical layer identifier.
            "text": item.GetText(), "shown_text": item.GetShownText(False), "layer": pcbnew.LayerName(item.GetLayer()),
            "position": point(item.GetPosition()), "rotation": item.GetDrawRotation().AsDegrees(),
            "size": point(item.GetTextSize()), "thickness": item.GetTextThickness() / 100000.0,
            "mirrored": item.IsMirrored(), "bold": item.IsBold(), "italic": item.IsItalic(),
            "hidden": not item.IsVisible(), "horizontal_justify": int(item.GetHorizJustify()),
            "vertical_justify": int(item.GetVertJustify()), "owner": owner, "role": role,
            "strokes": [],
        }
        try:
            if not record["hidden"] and record["text"].strip():
                shape = item.GetEffectiveTextShape(False)
                for raw in shape.GetSubshapes():
                    segment = raw.Cast()
                    if not isinstance(segment, pcbnew.SHAPE_SEGMENT):
                        raise ValueError("Non-stroke font geometry is unsupported")
                    line = segment.GetSeg()
                    a, b, width = point(line.A), point(line.B), segment.GetWidth() / 100000.0
                    if record["strokes"] and record["strokes"][-1]["width"] == width and record["strokes"][-1]["points"][-1] == a:
                        record["strokes"][-1]["points"].append(b)
                    else:
                        record["strokes"].append({"points": [a, b], "width": width})
        except Exception as error:
            record["error"] = str(error)
        output["texts"].append(record)

    for item in board.GetDrawings():
        if isinstance(item, pcbnew.PCB_TEXT):
            text(item)
    for footprint in board.GetFootprints():
        owner = {"refdes": footprint.GetReference(), "position": point(footprint.GetPosition())}
        text(footprint.Reference(), owner, "reference")
        text(footprint.Value(), owner, "value")
        for item in footprint.GraphicalItems():
            if isinstance(item, pcbnew.PCB_TEXT):
                text(item, owner)
        # KiCad 8+ stores named footprint fields separately from graphics.
        if hasattr(footprint, "GetFields"):
            names = {name for record in source_fields
                     if all(abs(a-b) < 0.0001 for a,b in zip(record["position"], owner["position"]))
                     for name in record["names"]}
            for item in footprint.GetFields():
                if item.GetName() in names:
                    text(item, owner)
    json.dump(output, sys.stdout, ensure_ascii=False, allow_nan=False, separators=(",", ":"))
    sys.stdout.flush()
    # wx/macOS teardown can wait for an event loop that this one-shot converter
    # intentionally never enters. The process owns no output files to flush.
    os._exit(0)


if __name__ == "__main__":
    try:
        main()
    except Exception as error:
        json.dump({"error": str(error)}, sys.stdout)
        sys.stdout.flush()
        os._exit(1)
