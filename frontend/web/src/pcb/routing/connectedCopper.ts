import type { PcbSegment, PcbVia } from '../types';

/// A pad as the connectivity walk sees it: a world-axis box on one side, or
/// on every copper layer when plated through.
export type CopperPad = {
  x: number;
  y: number;
  w: number;
  h: number;
  side: string;
  plated: boolean;
};

export type CopperSelection = { traceIds: string[]; viaIds: string[] };

/// How far apart two copper endpoints may be and still count as joined, in
/// canvas units (10 = 1 mm): rounding in stored coordinates, not a gap.
const JOIN_TOLERANCE = 0.05;

type Point = { x: number; y: number };

function distanceToSegment(p: Point, s: PcbSegment): number {
  const dx = s.x2 - s.x1;
  const dy = s.y2 - s.y1;
  const lengthSq = dx * dx + dy * dy;
  const t = lengthSq === 0 ? 0 : Math.max(0, Math.min(1, ((p.x - s.x1) * dx + (p.y - s.y1) * dy) / lengthSq));
  return Math.hypot(p.x - (s.x1 + t * dx), p.y - (s.y1 + t * dy));
}

function padLayerMatches(pad: CopperPad, layer: string): boolean {
  if (pad.plated) return true;
  return pad.side === 'back' ? layer === 'back_copper' : layer === 'front_copper';
}

function insidePad(p: Point, layer: string, pads: readonly CopperPad[]): boolean {
  return pads.some((pad) => padLayerMatches(pad, layer)
    && Math.abs(p.x - pad.x) <= pad.w / 2 + JOIN_TOLERANCE
    && Math.abs(p.y - pad.y) <= pad.h / 2 + JOIN_TOLERANCE);
}

const endpoints = (s: PcbSegment): Point[] => [{ x: s.x1, y: s.y1 }, { x: s.x2, y: s.y2 }];

/// KiCad's "select connected" (U). `run` follows tracks and vias from the
/// seed until it reaches a pad: the copper between two pads, which is what
/// one usually wants to rip up. `net` takes every track and via on the
/// seed's nets. Joins are geometric — shared endpoints, a T onto a track's
/// side, a via under an endpoint — so copper without a net name still walks.
export function connectedCopper(
  seed: CopperSelection,
  traces: readonly PcbSegment[],
  vias: readonly PcbVia[],
  pads: readonly CopperPad[],
  mode: 'run' | 'net',
): CopperSelection {
  if (mode === 'net') {
    const nets = new Set<string>();
    for (const trace of traces) if (seed.traceIds.includes(trace.id) && trace.netName) nets.add(trace.netName);
    for (const via of vias) if (seed.viaIds.includes(via.id) && via.netName) nets.add(via.netName);
    if (nets.size > 0) {
      const run = connectedCopper(seed, traces, vias, pads, 'run');
      const traceIds = new Set([...run.traceIds, ...traces.filter((t) => t.netName && nets.has(t.netName)).map((t) => t.id)]);
      const viaIds = new Set([...run.viaIds, ...vias.filter((v) => v.netName && nets.has(v.netName)).map((v) => v.id)]);
      return { traceIds: [...traceIds], viaIds: [...viaIds] };
    }
    // Unnamed copper: the whole connected island, walking through pads.
    return walk(seed, traces, vias, []);
  }
  return walk(seed, traces, vias, pads);
}

function walk(
  seed: CopperSelection,
  traces: readonly PcbSegment[],
  vias: readonly PcbVia[],
  stopPads: readonly CopperPad[],
): CopperSelection {
  const traceIds = new Set<string>();
  const viaIds = new Set<string>();
  const queue: Array<{ kind: 'trace'; item: PcbSegment } | { kind: 'via'; item: PcbVia }> = [];
  const addTrace = (trace: PcbSegment) => {
    if (traceIds.has(trace.id)) return;
    traceIds.add(trace.id);
    queue.push({ kind: 'trace', item: trace });
  };
  const addVia = (via: PcbVia) => {
    if (viaIds.has(via.id)) return;
    viaIds.add(via.id);
    queue.push({ kind: 'via', item: via });
  };
  for (const trace of traces) if (seed.traceIds.includes(trace.id)) addTrace(trace);
  for (const via of vias) if (seed.viaIds.includes(via.id)) addVia(via);

  // Copper ends at a pad: a join inside one does not carry the selection on.
  const passable = (point: Point, layer: string) => !insidePad(point, layer, stopPads);
  const underVia = (via: PcbVia, point: Point) =>
    Math.hypot(via.x - point.x, via.y - point.y) <= Math.max(JOIN_TOLERANCE, (via.diameter ?? 0) / 2);

  while (queue.length > 0) {
    const next = queue.pop()!;
    if (next.kind === 'via') {
      const via = next.item;
      for (const trace of traces) {
        if (endpoints(trace).some((end) => underVia(via, end))) addTrace(trace);
      }
      continue;
    }
    const trace = next.item;
    for (const other of traces) {
      if (traceIds.has(other.id) || other.layer !== trace.layer) continue;
      // An end of this track on the other (shared end, or a T onto its side),
      // or an end of the other on this track's side.
      const joined = endpoints(trace).some((end) => passable(end, trace.layer) && distanceToSegment(end, other) <= JOIN_TOLERANCE)
        || endpoints(other).some((end) => passable(end, trace.layer) && distanceToSegment(end, trace) <= JOIN_TOLERANCE);
      if (joined) {
        addTrace(other);
        continue;
      }
      // The pad-entry stub: a track that lies wholly inside the pad this one
      // ends in belongs to the run, but the walk still stops there.
      const stubInPad = endpoints(trace).some((end) => !passable(end, trace.layer)
        && endpoints(other).some((otherEnd) => distanceToSegment(otherEnd, trace) <= JOIN_TOLERANCE || distanceToSegment(end, other) <= JOIN_TOLERANCE)
        && stopPads.some((pad) => insidePad(end, trace.layer, [pad]) && endpoints(other).every((o) => insidePad(o, other.layer, [pad]))));
      if (stubInPad && !traceIds.has(other.id)) traceIds.add(other.id);
    }
    for (const via of vias) {
      if (endpoints(trace).some((end) => underVia(via, end))) addVia(via);
    }
  }
  return { traceIds: [...traceIds], viaIds: [...viaIds] };
}

/// The pads a copper selection lands on: an end of a selected track inside
/// the pad on that track's layer, or a selected via over it.
export function padsTouchedBy<P extends CopperPad>(
  selection: CopperSelection,
  traces: readonly PcbSegment[],
  vias: readonly PcbVia[],
  pads: readonly P[],
): P[] {
  const traceIds = new Set(selection.traceIds);
  const viaIds = new Set(selection.viaIds);
  const ends = traces.filter((t) => traceIds.has(t.id)).flatMap((t) => endpoints(t).map((point) => ({ point, layer: t.layer as string })));
  const viaPoints = vias.filter((v) => viaIds.has(v.id));
  return pads.filter((pad) =>
    ends.some(({ point, layer }) => insidePad(point, layer, [pad]))
    || viaPoints.some((via) => insidePad(via, pad.plated ? 'front_copper' : pad.side === 'back' ? 'back_copper' : 'front_copper', [pad])));
}
