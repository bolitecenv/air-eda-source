// Circuit simulation summary: the simulator's raw vectors in schematic terms
// (nets, refdes) for an agent to read. Pure and dependency-free so the same
// file serves the MCP server (local runs) and the web editor (runs an agent
// asks a hosted server for). Keep the two copies identical:
//   mcp-server/src/circuitSummary.ts
//   frontend/web/src/simulation/circuitSummary.ts
// (mcp-server/tests/circuit-summary.test.mjs fails when they differ).

export type Analysis =
  | { kind: "operating_point" }
  | { kind: "transient"; step_s: number; stop_s: number; start_s?: number }
  | { kind: "dc_sweep"; source_id: string; start: number; stop: number; step: number }
  | { kind: "ac"; points_per_decade: number; start_hz: number; stop_hz: number };

export type NetlistResult = {
  ok: boolean;
  netlist: string;
  nodes: Array<{ node: string; net: string }>;
  elements: Array<{ name: string; kind: string; refdes?: string; source_id?: string; nets: string[]; value?: number }>;
  models_used: string[];
  diagnostics: Array<{ severity: "error" | "warning" | "info"; code: string; message: string; refdes?: string; net?: string; component_path?: string }>;
};

type Complex = { real: number; img: number };
export type RawResult = {
  numPoints: number;
  dataType: "real" | "complex";
  data: Array<{ name: string; type: string; values: Array<number | Complex> }>;
};

/// Points a single MCP run may produce. The web editor allows more; an agent
/// reads a summary, and one in-process run must not exhaust the server.
export const MCP_MAX_POINTS = 200_000;

export function pointCount(analysis: Analysis): number {
  switch (analysis.kind) {
    case "operating_point": return 1;
    case "transient": return (analysis.stop_s - (analysis.start_s ?? 0)) / analysis.step_s;
    case "dc_sweep": return Math.abs((analysis.stop - analysis.start) / analysis.step) + 1;
    case "ac": return Math.log10(analysis.stop_hz / analysis.start_hz) * analysis.points_per_decade + 1;
  }
}

/// The netlist actually run: device currents are saved for an operating point.
export function runnableNetlist(netlist: string, analysis: Analysis): string {
  return analysis.kind === "operating_point" ? netlist.replace(/\n\.end\n?$/, "\n.options savecurrents\n.end\n") : netlist;
}

type Meaning = { label: string; quantity: "voltage" | "current"; net?: string; element?: string; refdes?: string };

/// ngspice vector names → schematic meaning. Same rules as the web editor.
export function classifyVector(name: string, netlist: NetlistResult): Meaning | null {
  const lower = name.toLowerCase();
  const nodeToNet = new Map(netlist.nodes.map((n) => [n.node.toLowerCase(), n.net]));
  const elements = new Map(netlist.elements.map((e) => [e.name.toLowerCase(), e]));
  const voltage = /^v\(([^()]+)\)$/.exec(lower)?.[1] ?? (nodeToNet.has(lower) ? lower : null);
  if (voltage && nodeToNet.has(voltage)) {
    const net = nodeToNet.get(voltage)!;
    return { label: `V(${net})`, quantity: "voltage", net };
  }
  const branch = /^i\(([^()]+)\)$/.exec(lower)?.[1] ?? /^([^#]+)#branch$/.exec(lower)?.[1];
  if (branch && elements.has(branch)) {
    const e = elements.get(branch)!;
    return { label: `I(${e.refdes ?? e.name})`, quantity: "current", element: e.name, refdes: e.refdes };
  }
  const device = /@([a-z0-9_]+)\[([a-z0-9]+)\]/.exec(lower);
  if (device && elements.has(device[1])) {
    const e = elements.get(device[1])!;
    return { label: `${device[2].toUpperCase()}(${e.refdes ?? e.name})`, quantity: "current", element: e.name, refdes: e.refdes };
  }
  return null;
}

const re = (v: number | Complex) => (typeof v === "number" ? v : v.real);
const db = (v: number | Complex) => {
  const [a, b] = typeof v === "number" ? [v, 0] : [v.real, v.img];
  return 20 * Math.log10(Math.max(Math.hypot(a, b), 1e-300));
};
const deg = (v: number | Complex) => (typeof v === "number" ? (v < 0 ? 180 : 0) : (Math.atan2(v.img, v.real) * 180) / Math.PI);
const round = (v: number) => (Number.isFinite(v) ? Number(v.toPrecision(6)) : v);

function stats(xs: number[], ys: number[]) {
  let lo = 0;
  let hi = 0;
  for (let i = 1; i < ys.length; i++) {
    if (ys[i] < ys[lo]) lo = i;
    if (ys[i] > ys[hi]) hi = i;
  }
  return {
    min: round(ys[lo]), at_min: round(xs[lo]),
    max: round(ys[hi]), at_max: round(xs[hi]),
    first: round(ys[0]), final: round(ys[ys.length - 1]),
  };
}

/// Agent-readable summary. Waveforms carry per-trace statistics plus at most
/// `maxSamples` evenly spaced samples; `nets` limits which traces are listed.
export function summarize(raw: RawResult, netlist: NetlistResult, analysis: Analysis, options: { maxSamples: number; nets?: string[] }) {
  const sweep = raw.data.find((v) => ["time", "frequency"].includes(v.type) || /^(time|frequency|[vi]-sweep|[vi]\([vi]-sweep\))$/i.test(v.name));
  const vectors = raw.data
    .filter((v) => v !== sweep)
    .map((v) => ({ vector: v, meaning: classifyVector(v.name, netlist) }))
    .filter((entry): entry is { vector: typeof entry.vector; meaning: Meaning } => entry.meaning !== null);
  const kinds = new Map(netlist.elements.map((e) => [e.name, e.kind]));

  if (analysis.kind === "operating_point") {
    const node_voltages: Record<string, number> = {};
    const ground = netlist.nodes.find((n) => n.node === "0")?.net;
    if (ground) node_voltages[ground] = 0;
    const currents: Array<{ refdes: string; quantity: string; value_a: number }> = [];
    for (const { vector, meaning } of vectors) {
      const value = re(vector.values[0]);
      if (meaning.net) { node_voltages[meaning.net] = round(value); continue; }
      const kind = kinds.get(meaning.element!);
      if (kind === "resistor" || (kind === "bjt" && meaning.label.startsWith("IS("))) continue;
      currents.push(kind === "voltage_source"
        ? { refdes: meaning.element!, quantity: "supplied current (out of + terminal)", value_a: round(-value) }
        : { refdes: meaning.refdes ?? meaning.element!, quantity: meaning.label, value_a: round(value) });
    }
    const resistors = netlist.elements
      .filter((e) => e.kind === "resistor" && e.value && e.nets.every((net) => net in node_voltages))
      .map((e) => {
        const drop = node_voltages[e.nets[0]] - node_voltages[e.nets[1]];
        const current = drop / (e.value as number);
        return { refdes: e.refdes ?? e.name, from_net: e.nets[0], to_net: e.nets[1], drop_v: round(drop), current_a: round(current), power_w: round(drop * current) };
      });
    return { analysis: analysis.kind, node_voltages, resistor_currents: resistors, device_currents: currents };
  }

  const xs = (sweep?.values ?? []).map(re);
  const axis = analysis.kind === "transient" ? { name: "time", unit: "s" }
    : analysis.kind === "ac" ? { name: "frequency", unit: "Hz" }
      : { name: `sweep of source ${analysis.source_id}`, unit: netlist.elements.find((e) => e.source_id === analysis.source_id)?.kind === "current_source" ? "A" : "V" };
  const wanted = options.nets && options.nets.length > 0 ? new Set(options.nets) : null;
  const traces: Array<{ label: string; unit: string; values: number[] }> = [];
  for (const { vector, meaning } of vectors) {
    if (wanted && !(meaning.net && wanted.has(meaning.net)) && !(meaning.refdes && wanted.has(meaning.refdes))) continue;
    const unit = meaning.quantity === "voltage" ? "V" : "A";
    if (raw.dataType === "complex") {
      traces.push({ label: `|${meaning.label}|`, unit: "dB", values: vector.values.map(db) });
      traces.push({ label: `phase ${meaning.label}`, unit: "deg", values: vector.values.map(deg) });
    } else {
      traces.push({ label: meaning.label, unit, values: vector.values.map(re) });
    }
  }
  const stride = Math.max(1, Math.ceil(xs.length / Math.max(2, options.maxSamples)));
  const indices = xs.map((_, i) => i).filter((i) => i % stride === 0 || i === xs.length - 1);
  return {
    analysis: analysis.kind,
    x: { ...axis, points: xs.length, start: round(xs[0]), stop: round(xs[xs.length - 1]) },
    traces: traces.map((t) => ({ label: t.label, unit: t.unit, ...stats(xs, t.values) })),
    samples: {
      x: indices.map((i) => round(xs[i])),
      ...Object.fromEntries(traces.map((t) => [t.label, indices.map((i) => round(t.values[i]))])),
    },
  };
}
