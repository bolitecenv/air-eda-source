type Trace = {
  id: string; net_name?: string; layer: string; bulge?: number;
  x1: number; y1: number; x2: number; y2: number;
};
type End = { trace: Trace; heading: number; x: number; y: number };
type Site = { net: string; layer: string; x: number; y: number; turn_deg: number; trace_ids: string[] };

// Measure actual tangents, including reversed arcs. A mixed chain can have
// many arcs and still retain sharp corners between two unrounded sections.
export function inspectTuning(project: unknown, nets?: string[]) {
  const traces = (project as {board?: {traces?: Trace[]}})?.board?.traces;
  if (!Array.isArray(traces)) throw new Error("Board traces are unavailable");
  const filter = nets?.length ? new Set(nets) : null;
  const joins = new Map<string, End[]>();
  const rows = new Map<string, {net: string; segments: number; native_arcs: number; sharp_joins: number}>();
  const sites: Site[] = [];
  const tuned = (t: Trace) => /^(lm|lt)-/.test(t.id);
  for (const t of traces) {
    const net = t.net_name;
    if (!net || (filter && !filter.has(net))) continue;
    if (tuned(t)) {
      const row = rows.get(net) ?? { net, segments: 0, native_arcs: 0, sharp_joins: 0 };
      row.segments++;
      if (t.bulge) row.native_arcs++;
      rows.set(net, row);
    }
    const angle = Math.atan2(t.y2 - t.y1, t.x2 - t.x1);
    const half = 2 * Math.atan(t.bulge ?? 0);
    const add = (x: number, y: number, heading: number) => {
      const key = JSON.stringify([net, t.layer, Math.round(x * 1e5), Math.round(y * 1e5)]);
      const ends = joins.get(key) ?? [];
      ends.push({ trace: t, heading, x, y });
      joins.set(key, ends);
    };
    add(t.x1, t.y1, angle - half);
    add(t.x2, t.y2, angle + half + Math.PI);
  }
  for (const ends of joins.values()) {
    if (ends.length !== 2 || !ends.every(e => tuned(e.trace))) continue;
    const [a, b] = ends;
    const turn = Math.acos(Math.max(-1, Math.min(1, -Math.cos(a.heading - b.heading)))) * 180 / Math.PI;
    if (turn <= 2) continue;
    const net = a.trace.net_name!;
    rows.get(net)!.sharp_joins++;
    sites.push({ net, layer: a.trace.layer, x: a.x, y: a.y, turn_deg: turn, trace_ids: [a.trace.id, b.trace.id] });
  }
  const results = [...rows.values()];
  return {
    scope: "lm-/lt- segments, same-layer two-trace internal joins only. Coordinates in canvas units. No coverage of untagged geometry.",
    threshold_deg: 2,
    native_arcs: results.reduce((sum, row) => sum + row.native_arcs, 0),
    sharp_joins: sites.length,
    examples: sites.slice(0, 20),
    results,
  };
}
