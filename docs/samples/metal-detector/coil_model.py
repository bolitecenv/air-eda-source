"""Calculate AIR-eda SPICE settings from the sample PCB and a passive copper ring.

Run: python3 coil_model.py metal-detector.air-eda.zip --height-mm 5
Omit --height-mm for the air reference. Requires NumPy.
"""
import argparse
import json
import math
import zipfile
from pathlib import Path

import numpy as np

MU0 = 4 * math.pi * 1e-7
RHO = 1.724e-8  # annealed copper, ohm m at 20 C
FREQ = 150_000
OMEGA = 2 * math.pi * FREQ


CENTER_MM = np.array([20.0, 20.0])
LAYER_Z = {"front_copper": 0.0, "in1_copper": -0.2,
           "in2_copper": -1.4, "back_copper": -1.6}


def winding(board, net):
    zone, = [z for z in board["zones"] if z["net_name"] == net]
    # The editable ribbon has corresponding left/right edge vertices in reverse order.
    edges = np.asarray(zone["outline"]) / 10
    left, right = np.split(edges, 2)
    centerline = (left + right[::-1]) / 2
    width = np.linalg.norm(left[0] - right[-1])
    spiral = centerline[1:-1] - CENTER_MM  # exclude the two terminal leads
    angle = np.unwrap(np.arctan2(spiral[:, 1], spiral[:, 0]))
    turns = (angle[-1] - angle[0]) / (2 * math.pi)
    radii = np.linalg.norm(spiral, axis=1)
    if abs(turns - 10) > 1e-3 or np.any(np.diff(radii) >= 0):
        raise ValueError(f"Review the spiral geometry for {net}")
    outer, inner = 2 * radii[0] + width, 2 * radii[-1] - width
    fill = (outer - inner) / (outer + inner)
    # Mohan et al., circular current-sheet expression. Diameters in mm.
    inductance = MU0 * turns**2 * (outer + inner) * 0.00025 * (
        math.log(2.46 / fill) + 0.20 * fill**2)

    def on_layer(xy, layer):
        return np.column_stack((xy, np.full(len(xy), LAYER_Z[layer])))

    tracks = [t for t in board["traces"] if t.get("net_name") == net]
    def endpoints(t):
        return on_layer(np.array([[t["x1"], t["y1"]], [t["x2"], t["y2"]]]) / 10, t["layer"])
    sections = [on_layer(centerline, zone["layer"])]
    for track in tracks:
        pts = endpoints(track)
        if np.allclose(pts[-1, :2], sections[0][0, :2]):
            sections.insert(0, pts)
        elif np.allclose(pts[0, :2], sections[-1][-1, :2]):
            sections.append(pts)
        else:
            raise ValueError(f"Review the feed routing for {net}")
    length = sum(np.linalg.norm(np.diff(section, axis=0), axis=1).sum() for section in sections)
    via_length = 0.0
    for prev, following in zip(sections, sections[1:]):
        dz = abs(prev[-1, 2] - following[0, 2])
        if dz and not any(v.get("net_name") == net and
                          np.allclose([v["x"], v["y"]], 10 * prev[-1, :2]) for v in board["vias"]):
            raise ValueError(f"Missing layer transition on {net}")
        via_length += dz
    barrel_area = math.pi * (0.175**2 - 0.15**2)  # 0.30 mm drill, 25 µm plating
    resistance = RHO * 1e3 * (length / (width * 0.035) + via_length / barrel_area)
    # Close only the mutual-inductance loop between the circuit contacts.
    loop = np.vstack([*sections, sections[0][0]]) * 1e-3
    return loop, length, resistance, inductance


def filaments(points, step_mm):
    mids, vectors = [], []
    for a, b in zip(points, points[1:]):
        n = max(1, math.ceil(np.linalg.norm(b - a) / (step_mm * 1e-3)))
        piece = (b - a) / n
        mids.extend(a + (i + 0.5) * piece for i in range(n))
        vectors.extend([piece] * n)
    return np.array(mids), np.array(vectors)


def mutual(first, second):
    # Midpoint quadrature of the Neumann integral over the two closed filaments.
    a, da = first
    b, db = second
    result = 0
    for i in range(0, len(a), 80):
        distance = np.linalg.norm(a[i:i + 80, None] - b[None, :], axis=2)
        result += np.sum((da[i:i + 80] @ db.T) / distance)
    return result * MU0 / (4 * math.pi)


def calculate(board, height_mm=None, step_mm=0.6):
    windings = [winding(board, net) for net in ("TX_WIND", "RX_WIND")]
    rcu = [w[2] for w in windings]
    inductances = [w[3] for w in windings]
    loops = [filaments(w[0], step_mm) for w in windings]
    m = mutual(*loops)
    # Coils share a 100 nH / 1 ohm common reference branch. The two 10 µH
    # chip inductors are series tuning elements. RX shunt = 680 ohm || 68 nF.
    impedance = np.array([[47 + rcu[0], 0], [0, 10 + rcu[1]]], dtype=complex)
    impedance += 1j * OMEGA * np.array([[inductances[0] + 10e-6, m], [m, inductances[1] + 10e-6]])
    impedance += 1 + 1j * OMEGA * 100e-9
    if height_mm is not None:
        if height_mm <= 0:
            raise ValueError("Height above the copper must be positive")
        # Closed nonmagnetic copper wire ring, radius 10 mm, wire diameter
        # 0.25 mm, centered over TX. Single shorted turn; no ferrous model.
        angle = np.linspace(0, 2 * np.pi, 193)
        points = np.column_stack((CENTER_MM[0] + 10*np.cos(angle), CENTER_MM[1] + 10*np.sin(angle),
                                  np.full_like(angle, height_mm))) * 1e-3
        ring = filaments(points, step_mm)
        mr = np.array([mutual(loop, ring) for loop in loops])
        radius, wire = 0.010, 0.000125
        rr = RHO * (2 * math.pi * radius) / (math.pi * wire**2)
        lr = MU0 * radius * (math.log(8 * radius / wire) - 1.75)
        impedance += OMEGA**2 * np.outer(mr, mr) / (rr + 1j * OMEGA * lr)
    # The passive two-port is exactly representable by a T circuit at FREQ.
    # Its metal-present equivalent is frequency-specific.
    common = impedance[0, 1]
    tx = impedance[0, 0] - common
    rx = impedance[1, 1] - common
    values = dict(r1=tx.real, r2=rx.real, r4=common.real,
                  l1=tx.imag/OMEGA, l2=rx.imag/OMEGA, l3=common.imag/OMEGA)
    if min(values.values()) <= 0:
        raise ValueError("This geometry needs a model beyond positive R/L elements")
    load = 1/(1/680 + 1j * OMEGA * 68e-9)
    # Unit source at the input; output current through the load leaves port 2.
    loaded = impedance.copy()
    loaded[1, 1] += load
    currents = np.linalg.solve(loaded, [1, 0])
    sense = -currents[1] * load
    return dict(frequency_hz=FREQ, height_mm=height_mm, geometry_L_H=inductances,
                geometry_M_H=m, winding_length_mm=[w[1] for w in windings],
                winding_resistance_ohm=rcu, equivalent=values,
                sense_v_peak=abs(sense), phase_deg=np.angle(sense, deg=True))


def settings(result):
    return dict(ground_net="GND", sources=[dict(id="drive", name="TX generator",
                kind="voltage", positive_net="DRIVE", negative_net="GND", ac_magnitude=1,
                waveform=dict(shape="sine", offset=0, amplitude=1, frequency_hz=FREQ))],
                components={"/top/c/"+k: {"value": format(v, ".12g")} for k,v in result["equivalent"].items()},
                analysis=dict(kind="ac", points_per_decade=100,
                              start_hz=15_000 if result["height_mm"] is None else FREQ,
                              stop_hz=1_500_000 if result["height_mm"] is None else FREQ * 1.01))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("project", type=Path)
    parser.add_argument("--height-mm", type=float)
    parser.add_argument("--settings", action="store_true", help="Print simulation settings as JSON")
    args = parser.parse_args()
    with zipfile.ZipFile(args.project) as archive:
        result = calculate(json.loads(archive.read("board.json")), args.height_mm)
    print(json.dumps(settings(result) if args.settings else result, indent=2))
