"""Apply the saved stimulus or thermal conditions to an imported local sample."""
import argparse
import json
from pathlib import Path
from urllib.parse import quote
from urllib.request import Request, urlopen


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("project_id", help="ID shown in the editor sidebar")
    parser.add_argument("case", choices=["air", "ring-5mm", "thermal"])
    parser.add_argument("--api", default="http://127.0.0.1:18080", help="local AIR-eda API origin")
    args = parser.parse_args()
    base = args.api.rstrip("/") + "/api/v1/projects/" + quote(args.project_id, safe="")
    presets = json.loads(Path(__file__).with_name("presets.json").read_text())

    def request(path, body=None):
        req = Request(base + path, method="GET" if body is None else "PUT",
                      data=None if body is None else json.dumps(body).encode(),
                      headers={"Content-Type": "application/json"})
        with urlopen(req, timeout=30) as response:
            return json.load(response)

    project = request("")
    nets = {n["name"] for n in project["schematic"]["nets"]}
    if not {"TX_WIND", "RX_WIND", "RETURN_TEST", "DRIVE", "COMMON", "SENSE", "GND"} <= nets:
        parser.error("Open the planar metal detector sample and use its project ID.")
    layers = {(z["net_name"], z["layer"]) for z in project["board"].get("zones", [])}
    if not {("TX_WIND", "front_copper"), ("RX_WIND", "back_copper")} <= layers:
        parser.error("These presets require the circular, stacked-coil revision of the sample.")
    if args.case == "thermal":
        extension = "thermal-steady-2d5"
        path = "/analysis/conditions"
        current = request(path + "?extension=" + extension)
        request(path, {"expected_revision": current["revision"], "extension": extension,
                       "parameters": presets["thermal"]})
    else:
        current = request("/simulation")
        request("/simulation", {"expected_revision": current["revision"], "settings": presets[args.case]})
    print(f"{args.project_id}: {args.case} saved. Reload the editor to see the settings.")


if __name__ == "__main__":
    main()
