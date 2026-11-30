/// Shapes of `/api/v1/projects/:id/simulation` and the processing of raw
/// ngspice vectors back into schematic terms (nets, refdes).

export type SourceWaveform =
  | { shape: 'dc'; value: number }
  | { shape: 'pulse'; initial: number; pulsed: number; delay_s: number; rise_s: number; fall_s: number; width_s: number; period_s: number }
  | { shape: 'sine'; offset: number; amplitude: number; frequency_hz: number; delay_s: number }
  | { shape: 'pwl'; points: Array<[number, number]> };

export type SimSource = {
  id: string;
  name: string;
  kind: 'voltage' | 'current';
  positive_net: string;
  /// Null means the ground net.
  negative_net?: string | null;
  waveform: SourceWaveform;
  ac_magnitude?: number | null;
};

export type SimAnalysis =
  | { kind: 'operating_point' }
  | { kind: 'transient'; step_s: number; stop_s: number; start_s: number }
  | { kind: 'dc_sweep'; source_id: string; start: number; stop: number; step: number }
  | { kind: 'ac'; points_per_decade: number; start_hz: number; stop_hz: number };

export type ComponentSimSettings = { exclude?: boolean; model?: string | null; value?: string | null };

export type CircuitSimulationSettings = {
  ground_net: string;
  sources: SimSource[];
  components?: Record<string, ComponentSimSettings>;
  analysis: SimAnalysis;
};

export type Severity = 'error' | 'warning' | 'info';
export type SimDiagnostic = {
  severity: Severity;
  code: string;
  message: string;
  component_path?: string;
  refdes?: string;
  net?: string;
};
export type ElementKind = 'resistor' | 'capacitor' | 'inductor' | 'diode' | 'bjt' | 'mosfet' | 'voltage_source' | 'current_source';
export type SimElement = {
  name: string;
  kind: ElementKind;
  component_path?: string;
  refdes?: string;
  source_id?: string;
  nets: string[];
  model?: string;
  value?: number;
};
export type NetlistResult = {
  ok: boolean;
  netlist: string;
  nodes: Array<{ node: string; net: string }>;
  elements: SimElement[];
  models_used: string[];
  diagnostics: SimDiagnostic[];
};
export type ModelKind = 'diode' | 'npn' | 'pnp' | 'nmos' | 'pmos';
export type SpiceModelInfo = { id: string; kind: ModelKind; generic: boolean; aliases: string[]; description?: string | null; source?: string | null };
export type SimulationView = {
  revision: string;
  saved: boolean;
  settings: CircuitSimulationSettings;
  nets: string[];
  models: SpiceModelInfo[];
  netlist: NetlistResult;
};

export const defaultSettings = (): CircuitSimulationSettings => ({
  ground_net: 'GND',
  sources: [],
  components: {},
  analysis: { kind: 'operating_point' },
});

// --- SI text ---------------------------------------------------------------

const SI_PREFIX: Array<[string, number]> = [
  ['T', 1e12], ['G', 1e9], ['M', 1e6], ['k', 1e3], ['', 1], ['m', 1e-3], ['µ', 1e-6], ['n', 1e-9], ['p', 1e-12], ['f', 1e-15],
];

/// Schematic meaning, like the server: `M` is mega, `m` is milli, `meg` mega.
export function parseSi(text: string): number | null {
  const trimmed = text.trim().replace(/\s+/g, '');
  const match = /^([+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?)(meg|MEG|Meg|[TGMkKmuµμnpf])?([a-zA-ZΩ]*)$/.exec(trimmed);
  if (!match) return null;
  const base = Number(match[1]);
  const prefix = match[2] ?? '';
  const factor = /^meg$/i.test(prefix) ? 1e6
    : prefix === 'K' ? 1e3
      : prefix === 'u' || prefix === 'μ' ? 1e-6
        : SI_PREFIX.find(([p]) => p === prefix)?.[1] ?? 1;
  const value = base * factor;
  return Number.isFinite(value) ? value : null;
}

export function formatSi(value: number, unit = '', digits = 4): string {
  if (!Number.isFinite(value)) return String(value);
  if (value === 0) return `0 ${unit}`.trim();
  const magnitude = Math.abs(value);
  // Below a femto-unit (solver residue, leakage) a prefix would print
  // "0.000482 f"; the exponent says plainly how small it is.
  if (magnitude < 1e-15 * 0.9995) return `${value.toExponential(Math.max(0, digits - 2))} ${unit}`.trim();
  const [prefix, factor] = SI_PREFIX.find(([, f]) => magnitude >= f * 0.9995) ?? SI_PREFIX[SI_PREFIX.length - 1];
  const scaled = Number((value / factor).toPrecision(digits));
  return `${scaled} ${prefix}${unit}`.trim();
}

// --- results ---------------------------------------------------------------

/// What the circuit simulator returns (backend/circuit-sim-rs `Raw`, in the
/// shape and vector names of ngspice's shared library).
export type RawResult = {
  header: string;
  numVariables: number;
  variableNames: string[];
  numPoints: number;
  dataType: 'real' | 'complex';
  data: Array<{ name: string; type: string; values: Array<number | { real: number; img: number }> }>;
};

export type Trace = {
  key: string;
  label: string;
  quantity: 'voltage' | 'current' | 'phase';
  net?: string;
  element?: string;
  /// The net is held by a voltage source: its waveform is the stimulus, not
  /// the circuit's response.
  driven?: boolean;
  values: number[];
};

export type ProcessedResult = {
  analysis: SimAnalysis['kind'];
  x: { label: string; unit: string; values: number[]; log: boolean } | null;
  traces: Trace[];
  /// Operating point: net → volts.
  voltages: Record<string, number>;
  /// Operating point: element label → current quantity → amperes.
  currents: Array<{ element: string; refdes?: string; quantity: string; value: number }>;
};

const real = (value: number | { real: number; img: number }) => (typeof value === 'number' ? value : value.real);
const magnitudeDb = (value: number | { real: number; img: number }) => {
  const [re, im] = typeof value === 'number' ? [value, 0] : [value.real, value.img];
  return 20 * Math.log10(Math.max(Math.hypot(re, im), 1e-300));
};
const phaseDeg = (value: number | { real: number; img: number }) => (typeof value === 'number' ? (value < 0 ? 180 : 0) : (Math.atan2(value.img, value.real) * 180) / Math.PI);

/// ngspice vector names: `v(n_out)`, bare `n_out`, `i(v_vcc)`, `v_vcc#branch`,
/// `@q_q1[ic]`. All lowercase.
export function classifyVector(name: string, netlist: NetlistResult): Omit<Trace, 'values' | 'key'> | null {
  const lower = name.toLowerCase();
  const nodeToNet = new Map(netlist.nodes.map((n) => [n.node.toLowerCase(), n.net]));
  const elements = new Map(netlist.elements.map((e) => [e.name.toLowerCase(), e]));
  const voltage = /^v\(([^()]+)\)$/.exec(lower)?.[1] ?? (nodeToNet.has(lower) ? lower : null);
  if (voltage && nodeToNet.has(voltage)) {
    const net = nodeToNet.get(voltage)!;
    return { label: `V(${net})`, quantity: 'voltage', net };
  }
  const branch = /^i\(([^()]+)\)$/.exec(lower)?.[1] ?? /^([^#]+)#branch$/.exec(lower)?.[1];
  if (branch && elements.has(branch)) {
    const element = elements.get(branch)!;
    return { label: `I(${element.refdes ?? element.name})`, quantity: 'current', element: element.name };
  }
  const device = /@([a-z0-9_]+)\[([a-z0-9]+)\]/.exec(lower);
  if (device && elements.has(device[1])) {
    const element = elements.get(device[1])!;
    return { label: `${device[2].toUpperCase()}(${element.refdes ?? element.name})`, quantity: 'current', element: element.name };
  }
  return null;
}

export function processResult(raw: RawResult, netlist: NetlistResult, analysis: SimAnalysis): ProcessedResult {
  const complex = raw.dataType === 'complex';
  // The scale vector: `time`, `frequency`, or for a DC sweep `v(v-sweep)` /
  // `i(i-sweep)` (ngspice names it after the swept source type).
  const sweep = raw.data.find((vector) => ['time', 'frequency'].includes(vector.type)
    || /^(time|frequency|[vi]-sweep|[vi]\([vi]-sweep\))$/i.test(vector.name));
  let x: ProcessedResult['x'] = null;
  if (analysis.kind === 'transient') x = { label: '時間', unit: 's', values: (sweep?.values ?? []).map(real), log: false };
  if (analysis.kind === 'ac') x = { label: '周波数', unit: 'Hz', values: (sweep?.values ?? []).map(real), log: true };
  if (analysis.kind === 'dc_sweep') {
    const source = netlist.elements.find((e) => e.source_id === analysis.source_id);
    const unit = source?.kind === 'current_source' ? 'A' : 'V';
    x = { label: `掃引 ${source?.name ?? analysis.source_id}`, unit, values: (sweep?.values ?? []).map(real), log: false };
  }
  const driven = new Set(netlist.elements.filter((e) => e.kind === 'voltage_source').flatMap((e) => e.nets));
  const traces: Trace[] = [];
  const voltages: Record<string, number> = {};
  const currents: ProcessedResult['currents'] = [];
  for (const vector of raw.data) {
    if (vector === sweep) continue;
    const classified = classifyVector(vector.name, netlist);
    if (!classified) continue;
    const meaning = classified.net && driven.has(classified.net) ? { ...classified, driven: true } : classified;
    if (complex) {
      traces.push({ ...meaning, key: `${vector.name}:db`, label: `|${meaning.label}| dB`, values: vector.values.map(magnitudeDb) });
      traces.push({ ...meaning, key: `${vector.name}:phase`, label: `∠${meaning.label}°`, quantity: 'phase', values: vector.values.map(phaseDeg) });
      continue;
    }
    const values = vector.values.map(real);
    traces.push({ ...meaning, key: vector.name, values });
    if (analysis.kind === 'operating_point' && values.length > 0) {
      if (meaning.net) voltages[meaning.net] = values[0];
      else if (meaning.element) {
        const element = netlist.elements.find((e) => e.name === meaning.element);
        currents.push({ element: meaning.element, refdes: element?.refdes, quantity: meaning.label, value: values[0] });
      }
    }
  }
  if (analysis.kind === 'operating_point') {
    const ground = netlist.nodes.find((n) => n.node === '0')?.net;
    if (ground) voltages[ground] = 0;
  }
  traces.sort((a, b) => a.label.localeCompare(b.label));
  return { analysis: analysis.kind, x, traces, voltages, currents };
}

/// Resistor currents from the operating-point voltages, so a plain `.op` (no
/// savecurrents) still answers "how much flows through R2".
export function resistorCurrents(netlist: NetlistResult, voltages: Record<string, number>) {
  return netlist.elements
    .filter((e) => e.kind === 'resistor' && e.value && e.nets.every((net) => net in voltages))
    .map((e) => {
      const drop = voltages[e.nets[0]] - voltages[e.nets[1]];
      const current = drop / (e.value as number);
      return { element: e.name, refdes: e.refdes ?? e.name, drop, current, power: drop * current };
    });
}

/// The netlist actually run: device currents are saved for an operating point
/// so transistor Ib/Ic and diode currents are visible.
export function runnableNetlist(netlist: NetlistResult, analysis: SimAnalysis): string {
  if (analysis.kind !== 'operating_point') return netlist.netlist;
  return netlist.netlist.replace(/\n\.end\n?$/, '\n.options savecurrents\n.end\n');
}
