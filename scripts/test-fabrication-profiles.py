"""Run against a local api-rs binary with an isolated, disposable project DB.

Usage: python3 scripts/test-fabrication-profiles.py /path/to/api-rs
"""
import hashlib
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time
from urllib.error import HTTPError, URLError
from urllib.request import Request, urlopen

fixture = (Path(__file__).resolve().parents[1] / "docs/samples/rc-low-pass.air-eda.zip").read_bytes()


def request(path, method="GET", body=None, failure=None):
    raw = isinstance(body, bytes)
    headers = {"Content-Type": "application/zip" if raw else "application/json"}
    data = body if raw or body is None else json.dumps(body).encode()
    try:
        with urlopen(Request(base + path, data, headers, method=method), timeout=20) as response:
            result = json.load(response)
    except HTTPError as exc:
        result = json.load(exc)
        if exc.code == failure:
            return result
        raise AssertionError((path, exc.code, str(result)[:350])) from exc
    assert not failure, (path, failure)
    return result


def crossing(trace, n, k):
    # Reroute 1 mm of VIN on the back, transferring down and back up.
    edits = {"traces": [
        {"before": trace, "after": dict(trace, x2=135)},
        {"after": dict(trace, id="middle", layer="back_copper", x1=135, x2=145)},
        {"after": dict(trace, id="return", x1=145)},
    ], "vias": []}
    copper = ["front_copper"] + [f"in{i}_copper" for i in range(1, n-1)] + ["back_copper"]
    spans = list(range(k+1)) + list(range(n-k-1, n))
    for x in [135, 145]:
        for a, b in zip(spans, spans[1:]):
            via = dict(id=f"tap-{x}-{a}", x=x, y=trace["y1"], net_name=trace["net_name"],
                       diameter=4.5, drill=2.5)
            if k:
                core = a == k
                via.update(diameter=3.5 if core else 2.5, drill=1.5 if core else 1.,
                           stack=dict(kind="buried" if core else "micro", start_layer=copper[a],
                                      end_layer=copper[b], filling=True, capping=True))
            edits["vias"].append({"after": via})
    return edits


def run_case(n, k):
    path = "/" + request("/import", "POST", fixture)["id"]
    if n != 2:
        request(path + "/board", "PATCH", {"layer_count": {"before": 2, "after": n}})
        mismatch = request(path + "/export/gerber", failure=422)
        assert "BOARD_DESIGN_RULES_LAYER_MISMATCH" in {i["code"] for i in mismatch["issues"]}
    profile = dict(layer_count=n, hdi_steps=k, finish="ENIG", thickness_mm=1.6)
    config = path + "/design-rules-config"
    request(config, "PUT", {"fabrication_profile": profile})
    request(config, "PUT", {"fabrication_profile": dict(profile, layer_count=n+2)}, failure=422)
    assert request(config)["fabrication_profile"] == profile
    trace = next(t for t in request(path)["board"]["traces"] if t["id"] == "route-0")
    edits = crossing(trace, n, k)
    request(path + "/board", "PATCH", edits)
    issues = request(path + "/board/design-check")["report"]["issues"]
    assert all(i["severity"] == "info" for i in issues), (n, k, str(issues)[:450])
    result = request(path + "/export/gerber")
    assert result["release_eligible"]
    docs = result["submission_files"]
    assert json.loads(docs["board-inspection.json"])["fabrication_profile"] == profile
    files = {**result["files"], **docs}
    for line in docs["SHA256SUMS"].splitlines():
        digest, name = line.split("  ", 1)
        assert hashlib.sha256(files[name].encode()).hexdigest() == digest
    holes = sum(line.startswith("X") for name, data in files.items()
                if name.endswith(".drl") for line in data.splitlines())
    assert holes >= len(edits["vias"]), (n, k, holes)
    print(f"L{n} steps={k} via_count={len(edits['vias'])} OK")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as root:
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
            port = listener.getsockname()[1]
        base = f"http://127.0.0.1:{port}/api/v1/projects"
        server = subprocess.Popen([sys.argv[1]], env=dict(os.environ, AIR_EDA_DATA_DIR=root,
                                   AIR_EDA_API_PORT=str(port)), stdout=subprocess.DEVNULL)
        try:
            for _ in range(100):
                if server.poll() is not None:
                    raise RuntimeError("api-rs exited before startup")
                try:
                    request("")
                    break
                except URLError:
                    time.sleep(0.1)
            else:
                raise RuntimeError("api-rs failed to start")
            for layers in range(2, 21, 2):
                for steps in range(min(layers // 2, 4)):
                    run_case(layers, steps)
        finally:
            server.terminate()
            server.wait(timeout=10)
