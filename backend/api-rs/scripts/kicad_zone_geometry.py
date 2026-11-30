"""Read saved KiCad zone copper and settings without refilling or saving the board."""
import json
import os
import sys


def main():
    import wx
    app = wx.AppConsole()
    import pcbnew
    board = pcbnew.LoadBoard(sys.argv[1])

    def ring(chain):
        return [[chain.CPoint(i).x / 100000.0, chain.CPoint(i).y / 100000.0]
                for i in range(chain.PointCount())]

    def shapes(polys):
        return [{"outline": ring(polys.Outline(i)),
                 "holes": [ring(polys.Hole(i, j)) for j in range(polys.HoleCount(i))]}
                for i in range(polys.OutlineCount())]

    connections = {pcbnew.ZONE_CONNECTION_NONE: "none", pcbnew.ZONE_CONNECTION_THERMAL: "thermal",
                   pcbnew.ZONE_CONNECTION_FULL: "solid", pcbnew.ZONE_CONNECTION_THT_THERMAL: "tht_thermal",
                   pcbnew.ZONE_CONNECTION_INHERITED: "inherited"}
    result = {"engine": "KiCad " + pcbnew.Version(), "zones": []}
    for zone in board.Zones():
        if zone.GetIsRuleArea():
            continue
        for layer in zone.GetLayerSet().Seq():
            if not pcbnew.IsCopperLayer(layer):
                continue
            polys = zone.GetFilledPolysList(layer).CloneDropTriangulation()
            polys.Unfracture()
            result["zones"].append({
                "layer": pcbnew.LayerName(layer), "net_name": zone.GetNetname(),
                "boundary": shapes(zone.Outline()), "regions": shapes(polys),
                "priority": zone.GetAssignedPriority(),
                "min_thickness": zone.GetMinThickness() / 100000.0,
                "thermal_gap": zone.GetThermalReliefGap() / 100000.0,
                "spoke_width": zone.GetThermalReliefSpokeWidth() / 100000.0,
                "pad_connection": connections[zone.GetPadConnection()],
                "fill_mode": "solid" if zone.GetFillMode() == pcbnew.ZONE_FILL_MODE_POLYGONS else "hatched",
                "filled": zone.IsFilled(), "needs_refill": zone.NeedRefill(),
            })
    json.dump(result, sys.stdout, ensure_ascii=False, allow_nan=False, separators=(",", ":"))
    sys.stdout.flush()
    os._exit(0)


if __name__ == "__main__":
    try:
        main()
    except Exception as error:
        json.dump({"error": str(error)}, sys.stdout)
        sys.stdout.flush()
        os._exit(1)
