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
export type CopperPadWithNet = CopperPad & { net?: string | null };
export type CopperZone = { layer: string; netName: string; outline: readonly [number, number][] };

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
const netsCompatible = (a?: string | null, b?: string | null) => !a || !b || a === b;
const underVia = (via: PcbVia, point: Point) =>
  Math.hypot(via.x - point.x, via.y - point.y) <= Math.max(JOIN_TOLERANCE, (via.diameter ?? 0) / 2);

function pointInPolygon(p: Point, ring: readonly [number, number][]): boolean {
  if (ring.length < 3) return false;
  let inside = false;
  for (let i = 0, j = ring.length - 1; i < ring.length; j = i++) {
    const [xi, yi] = ring[i];
    const [xj, yj] = ring[j];
    const dx = xj - xi;
    const dy = yj - yi;
    const lenSq = dx * dx + dy * dy;
    const t = lenSq === 0 ? 0 : Math.max(0, Math.min(1, ((p.x - xi) * dx + (p.y - yi) * dy) / lenSq));
    if (Math.hypot(p.x - (xi + t * dx), p.y - (yi + t * dy)) <= JOIN_TOLERANCE) return true;
    if ((yi > p.y) !== (yj > p.y) && p.x < ((xj - xi) * (p.y - yi)) / (yj - yi) + xi) inside = !inside;
  }
  return inside;
}

function pointOnMatchingPad(
  p: Point,
  layer: string,
  netName: string | undefined,
  pads: readonly CopperPadWithNet[],
  extraRadius = 0,
): number {
  return pads.findIndex((pad) =>
    padLayerMatches(pad, layer)
    && netsCompatible(netName, pad.net)
    && Math.abs(p.x - pad.x) <= pad.w / 2 + JOIN_TOLERANCE + extraRadius
    && Math.abs(p.y - pad.y) <= pad.h / 2 + JOIN_TOLERANCE + extraRadius,
  );
}

function pointInZone(
  p: Point,
  layer: string,
  netName: string | undefined,
  zones: readonly CopperZone[],
): boolean {
  if (!netName) return false;
  return zones.some((zone) => zone.layer === layer && zone.netName === netName && pointInPolygon(p, zone.outline));
}

function viaConnectedLayers(
  via: PcbVia,
  activeTraces: ReadonlyMap<string, PcbSegment>,
  pads: readonly CopperPadWithNet[],
  zones: readonly CopperZone[],
): Set<string> {
  const layers = new Set<string>();
  const vp: Point = { x: via.x, y: via.y };
  const viaRadius = Math.max(JOIN_TOLERANCE, (via.diameter ?? 0) / 2);
  for (const trace of activeTraces.values()) {
    if (netsCompatible(via.netName, trace.netName) && distanceToSegment(vp, trace) <= viaRadius) {
      layers.add(trace.layer);
    }
  }
  for (const pad of pads) {
    if (!netsCompatible(via.netName, pad.net)) continue;
    const hit = Math.abs(vp.x - pad.x) <= pad.w / 2 + viaRadius
      && Math.abs(vp.y - pad.y) <= pad.h / 2 + viaRadius;
    if (!hit) continue;
    if (pad.plated) {
      layers.add('front_copper');
      layers.add('back_copper');
    } else {
      layers.add(pad.side === 'back' ? 'back_copper' : 'front_copper');
    }
  }
  if (via.netName) {
    for (const zone of zones) {
      if (zone.netName === via.netName && pointInPolygon(vp, zone.outline)) {
        layers.add(zone.layer);
      }
    }
  }
  return layers;
}

function addDistinctAttachment(attachments: Point[], p: Point) {
  if (!attachments.some((existing) => Math.hypot(existing.x - p.x, existing.y - p.y) <= JOIN_TOLERANCE)) {
    attachments.push(p);
  }
}

/**
 * Find leftover dangling or unconnected traces and dead vias to remove cleanly
 * after deleting tracks or moving parts, while preserving completed routes
 * (pad-to-pad, pad-to-pour, T-junctions between pads, and multi-layer vias).
 */
export function findUnconnectedCopper(
  traces: readonly PcbSegment[],
  vias: readonly PcbVia[],
  pads: readonly CopperPadWithNet[],
  zones: readonly CopperZone[] = [],
  hasPlacedParts = true,
): CopperSelection {
  if ((traces.length === 0 && vias.length === 0) || (hasPlacedParts && pads.length === 0)) {
    return { traceIds: [], viaIds: [] };
  }

  const activeTraces = new Map(traces.map((trace) => [trace.id, trace]));
  const activeVias = new Map(vias.map((via) => [via.id, via]));

  let changed = true;
  while (changed) {
    changed = false;
    for (const [id, via] of [...activeVias.entries()]) {
      if (viaConnectedLayers(via, activeTraces, pads, zones).size < 2) {
        activeVias.delete(id);
        changed = true;
      }
    }

    for (const [id, trace] of [...activeTraces.entries()]) {
      const [start, end] = endpoints(trace);
      const attachments: Point[] = [];
      let startAnchored = false;
      let endAnchored = false;

      if (pointOnMatchingPad(start, trace.layer, trace.netName, pads) >= 0 || pointInZone(start, trace.layer, trace.netName, zones)) {
        startAnchored = true;
        addDistinctAttachment(attachments, start);
      }
      if (pointOnMatchingPad(end, trace.layer, trace.netName, pads) >= 0 || pointInZone(end, trace.layer, trace.netName, zones)) {
        endAnchored = true;
        addDistinctAttachment(attachments, end);
      }

      for (const other of activeTraces.values()) {
        if (other.id === trace.id || other.layer !== trace.layer || !netsCompatible(trace.netName, other.netName)) continue;
        if (distanceToSegment(start, other) <= JOIN_TOLERANCE) {
          startAnchored = true;
          addDistinctAttachment(attachments, start);
        }
        if (distanceToSegment(end, other) <= JOIN_TOLERANCE) {
          endAnchored = true;
          addDistinctAttachment(attachments, end);
        }
        for (const otherEnd of endpoints(other)) {
          if (distanceToSegment(otherEnd, trace) <= JOIN_TOLERANCE) {
            addDistinctAttachment(attachments, otherEnd);
          }
        }
      }

      for (const via of activeVias.values()) {
        if (!netsCompatible(trace.netName, via.netName)) continue;
        const viaPoint: Point = { x: via.x, y: via.y };
        if (underVia(via, start)) {
          startAnchored = true;
          addDistinctAttachment(attachments, start);
        } else if (distanceToSegment(viaPoint, trace) <= Math.max(JOIN_TOLERANCE, (via.diameter ?? 0) / 2)) {
          addDistinctAttachment(attachments, viaPoint);
        }
        if (underVia(via, end)) {
          endAnchored = true;
          addDistinctAttachment(attachments, end);
        } else if (distanceToSegment(viaPoint, trace) <= Math.max(JOIN_TOLERANCE, (via.diameter ?? 0) / 2)) {
          addDistinctAttachment(attachments, viaPoint);
        }
      }

      const validT = attachments.length >= 2 && (startAnchored || endAnchored);
      if (!(startAnchored && endAnchored) && !validT) {
        activeTraces.delete(id);
        changed = true;
      }
    }
  }

  // Phase 2: remove isolated islands / single-pad loops that connect fewer than
  // 2 distinct pads and do not land in a copper pour zone.
  const visitedTraces = new Set<string>();
  const visitedVias = new Set<string>();
  const tracePadTouches = new Map<string, Set<number>>();
  const traceTouchesZone = new Map<string, boolean>();
  for (const trace of activeTraces.values()) {
    const padSet = new Set<number>();
    let hitsZone = false;
    for (const p of endpoints(trace)) {
      pads.forEach((pad, index) => {
        if (padLayerMatches(pad, trace.layer)
          && netsCompatible(trace.netName, pad.net)
          && Math.abs(p.x - pad.x) <= pad.w / 2 + JOIN_TOLERANCE
          && Math.abs(p.y - pad.y) <= pad.h / 2 + JOIN_TOLERANCE) {
          padSet.add(index);
        }
      });
      if (pointInZone(p, trace.layer, trace.netName, zones)) hitsZone = true;
    }
    tracePadTouches.set(trace.id, padSet);
    traceTouchesZone.set(trace.id, hitsZone);
  }

  for (const seed of activeTraces.values()) {
    if (visitedTraces.has(seed.id)) continue;
    const compTraceIds: string[] = [];
    const compViaIds: string[] = [];
    const compPadIndices = new Set<number>();
    let compTouchesZone = false;
    const queue: Array<{ kind: 'trace'; item: PcbSegment } | { kind: 'via'; item: PcbVia }> = [{ kind: 'trace', item: seed }];
    visitedTraces.add(seed.id);

    while (queue.length > 0) {
      const node = queue.pop()!;
      if (node.kind === 'trace') {
        const trace = node.item;
        compTraceIds.push(trace.id);
        const padSet = tracePadTouches.get(trace.id);
        if (padSet) for (const idx of padSet) compPadIndices.add(idx);
        if (traceTouchesZone.get(trace.id)) compTouchesZone = true;

        for (const other of activeTraces.values()) {
          if (visitedTraces.has(other.id) || !netsCompatible(trace.netName, other.netName)) continue;
          const sameLayerJoined = other.layer === trace.layer && (
            endpoints(trace).some((e) => distanceToSegment(e, other) <= JOIN_TOLERANCE)
            || endpoints(other).some((e) => distanceToSegment(e, trace) <= JOIN_TOLERANCE)
          );
          const sharedPad = (() => {
            const otherPads = tracePadTouches.get(other.id);
            if (!padSet || !otherPads) return false;
            for (const idx of padSet) if (otherPads.has(idx)) return true;
            return false;
          })();
          if (sameLayerJoined || sharedPad) {
            visitedTraces.add(other.id);
            queue.push({ kind: 'trace', item: other });
          }
        }
        for (const via of activeVias.values()) {
          if (visitedVias.has(via.id) || !netsCompatible(trace.netName, via.netName)) continue;
          const vp: Point = { x: via.x, y: via.y };
          if (distanceToSegment(vp, trace) <= Math.max(JOIN_TOLERANCE, (via.diameter ?? 0) / 2)) {
            visitedVias.add(via.id);
            queue.push({ kind: 'via', item: via });
          }
        }
      } else {
        const via = node.item;
        compViaIds.push(via.id);
        const vp: Point = { x: via.x, y: via.y };
        const viaRadius = Math.max(JOIN_TOLERANCE, (via.diameter ?? 0) / 2);
        pads.forEach((pad, idx) => {
          if (netsCompatible(via.netName, pad.net)
            && Math.abs(vp.x - pad.x) <= pad.w / 2 + viaRadius
            && Math.abs(vp.y - pad.y) <= pad.h / 2 + viaRadius) {
            compPadIndices.add(idx);
          }
        });
        if (via.netName && zones.some((z) => z.netName === via.netName && pointInPolygon(vp, z.outline))) {
          compTouchesZone = true;
        }
        for (const other of activeTraces.values()) {
          if (visitedTraces.has(other.id) || !netsCompatible(via.netName, other.netName)) continue;
          if (distanceToSegment(vp, other) <= viaRadius) {
            visitedTraces.add(other.id);
            queue.push({ kind: 'trace', item: other });
          }
        }
      }
    }

    if (!compTouchesZone && compPadIndices.size < 2) {
      for (const id of compTraceIds) activeTraces.delete(id);
      for (const id of compViaIds) activeVias.delete(id);
    }
  }

  return {
    traceIds: traces.filter((t) => !activeTraces.has(t.id)).map((t) => t.id),
    viaIds: vias.filter((v) => !activeVias.has(v.id)).map((v) => v.id),
  };
}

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
