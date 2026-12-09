"""Import the two RF boards with their analysis settings into the local editor."""
import argparse
import json
from pathlib import Path
from urllib.parse import urlencode
from urllib.request import Request, urlopen
from uuid import uuid4


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--api", default="http://127.0.0.1:18080")
    parser.add_argument("--editor", default="http://127.0.0.1:5174")
    args = parser.parse_args()
    root = Path(__file__).parent
    params = json.loads((root / "conditions.json").read_text())
    extension = "emc-radiation-openems"

    def request(path, data=None, method=None):
        headers = {}
        if isinstance(data, bytes):
            headers["Content-Type"] = "application/zip"
        elif data is not None:
            data = json.dumps(data).encode()
            headers["Content-Type"] = "application/json"
        with urlopen(Request(args.api.rstrip("/") + "/api/v1" + path, data, headers, method=method)) as response:
            return json.load(response)

    for name in ("through", "filter"):
        project_id = "rf-" + name + "-" + uuid4().hex[:12]
        request("/projects/import?" + urlencode({"project_id": project_id}),
                (root / (name + ".air-eda.zip")).read_bytes())
        path = "/projects/" + project_id + "/analysis/conditions"
        conditions = request(path + "?" + urlencode({"extension": extension}))
        request(path, {"expected_revision": conditions["revision"], "extension": extension,
                       "parameters": params}, "PUT")
        print(args.editor.rstrip("/") + "/?" + urlencode({"project": project_id, "view": "analysis"}))


if __name__ == "__main__":
    main()
