import { traceDistance } from './traceArc';
import { isCopperLayer, padSupportsCopperLayer, type PcbLayerId, type PcbSegment, type PcbSelected, type PcbVia } from './types';
import type { BoardPadDto } from './useBoardPads';
import { distancePointToSegment, segmentIntersectsBox } from './pcbGeometry';

type Point = { x: number; y: number };
const EPS = 1e-5;
const ENDPOINT_PICK_RADIUS_PX = 10;

/** Keep a usable endpoint target at every zoom while retaining a middle drag area. */
export function pickDragEndpoint(trace:PcbSegment,x:number,y:number,unitsPerPixel:number):'start'|'end'|undefined {
  const length=Math.hypot(trace.x2-trace.x1,trace.y2-trace.y1);
  const radius=Math.min(ENDPOINT_PICK_RADIUS_PX*unitsPerPixel,length*0.4);
  const start=Math.hypot(x-trace.x1,y-trace.y1),end=Math.hypot(x-trace.x2,y-trace.y2);
  return Math.min(start,end)<=radius ? (start<=end ? 'start' : 'end') : undefined;
}

export type EndpointHandleCandidate = {
  kind: 'trace' | 'drawing';
  id: string;
  endpoint: 'start' | 'end';
  x: number;
  y: number;
};

/** Pick an already-visible endpoint handle near the pointer so Move mode can
 * grab pad-side or hugged endpoints before falling through to pads/parts. */
export function pickSelectedSegmentEndpoint<T extends EndpointHandleCandidate>(
  handles: readonly T[],
  traces: readonly PcbSegment[],
  drawings: readonly PcbSegment[],
  x: number,
  y: number,
  unitsPerPixel: number,
  minWorldRadius = 1.2,
): T | null {
  if (handles.length === 0) return null;
  const pickRadius = Math.max(minWorldRadius, ENDPOINT_PICK_RADIUS_PX * unitsPerPixel);
  const traceMap = new Map(traces.map((t) => [t.id, t]));
  const drawingMap = new Map(drawings.map((d) => [d.id, d]));

  let best: T | null = null;
  let bestDist = Infinity;

  for (const handle of handles) {
    const dist = Math.hypot(x - handle.x, y - handle.y);
    if (dist > pickRadius || dist >= bestDist) continue;
    const segment = handle.kind === 'trace' ? traceMap.get(handle.id) : drawingMap.get(handle.id);
    if (!segment) continue;

    const otherX = handle.endpoint === 'start' ? segment.x2 : segment.x1;
    const otherY = handle.endpoint === 'start' ? segment.y2 : segment.y1;
    const segLen = Math.hypot(otherX - handle.x, otherY - handle.y);
    const otherDist = Math.hypot(x - otherX, y - otherY);
    if (otherDist + EPS < dist) continue;

    const dotInward = (x - handle.x) * (otherX - handle.x) + (y - handle.y) * (otherY - handle.y);
    const allowedRadius = dotInward <= 0
      ? pickRadius
      : Math.max(Math.min(minWorldRadius, segLen * 0.45), Math.min(pickRadius, segLen * 0.4));
    if (dist <= allowedRadius) {
      best = handle;
      bestDist = dist;
    }
  }

  return best;
}

/** True when `traces` can slide together via connected-trace dragging (non-empty, net-named, same copper layer, and parallel or part of a rounded run). */
export function canConnectedDragTraces(traces: readonly PcbSegment[]): boolean {
  if (traces.length === 0) return false;
  const first = traces[0];
  if (!first.netName || !isCopperLayer(first.layer)) return false;
  if (traces.some(t => t.bulge)) {
    return traces.every(t => t.netName === first.netName && t.layer === first.layer
      && t.width === first.width && Math.hypot(t.x2 - t.x1, t.y2 - t.y1) > EPS);
  }
  const vx = first.x2 - first.x1;
  const vy = first.y2 - first.y1;
  const vLen = Math.hypot(vx, vy);
  if (vLen <= EPS) return false;
  return traces.every((t) => {
    if (!t.netName || t.layer !== first.layer) return false;
    const tx = t.x2 - t.x1;
    const ty = t.y2 - t.y1;
    const tLen = Math.hypot(tx, ty);
    return tLen > EPS && Math.abs(vx * ty - vy * tx) <= EPS * vLen * tLen;
  });
}

/** Decide whether dragging `pickedTrace` in Move mode should perform connected trace sliding
 * or fall back to rigid movement (only for intentional mixed selections, un-netted, or non-copper). */
export function resolveMoveTraceDragGroup(
  pickedTrace: PcbSegment,
  selectedItems: readonly NonNullable<PcbSelected>[],
  traces: readonly PcbSegment[],
  liveItemExists: (item: NonNullable<PcbSelected>) => boolean,
): { mode: 'connected'; group: PcbSegment[]; selection: NonNullable<PcbSelected>[] } | { mode: 'rigid' } {
  if (!pickedTrace.netName || !isCopperLayer(pickedTrace.layer)) {
    return { mode: 'rigid' };
  }
  const liveSelected = selectedItems.filter(liveItemExists);
  const alreadyInGroup = liveSelected.some((item) => item.kind === 'trace' && item.id === pickedTrace.id);
  if (alreadyInGroup && liveSelected.some((item) => item.kind !== 'trace')) {
    return { mode: 'rigid' };
  }
  if (alreadyInGroup && liveSelected.length > 1) {
    const groupTraces = liveSelected
      .map((item) => traces.find((t) => t.id === item.id))
      .filter((t): t is PcbSegment => !!t);
    if (groupTraces.length === liveSelected.length && canConnectedDragTraces(groupTraces)) {
      return { mode: 'connected', group: groupTraces, selection: liveSelected };
    }
  }
  return { mode: 'connected', group: [pickedTrace], selection: [{ kind: 'trace', id: pickedTrace.id }] };
}

/** Pick copper for a possible drag; a click is still resolved by the router. */
export function pickRouteDragTrace(traces: readonly PcbSegment[], visible: ReadonlySet<string>, active: PcbLayerId, x:number, y:number, unitsPerPixel:number): PcbSegment | undefined {
  return traces.filter(t=>!!t.netName && visible.has(t.layer) && Math.hypot(t.x2-t.x1,t.y2-t.y1)>EPS)
    .map(trace=>({trace, distance:traceDistance(x,y,trace)}))
    .filter(item=>item.distance <= item.trace.width/2 + 4*unitsPerPixel || pickDragEndpoint(item.trace,x,y,unitsPerPixel)!==undefined)
    .sort((a,b)=>a.distance-b.distance || Number(b.trace.layer===active)-Number(a.trace.layer===active))[0]?.trace;
}

/** Move a segment sideways while retaining the two original connection points. */
export function connectedTraceDrag(trace: PcbSegment, delta: Point): PcbSegment[] {
  return connectedTraceGroupDrag(trace, [trace], delta, [], [], []);
}

/** Translate the selected copper as a unit, reconnecting its boundary nodes. */
export function connectedTraceGroupDrag(trace: PcbSegment, selected: readonly PcbSegment[], delta: Point, all: readonly PcbSegment[], vias: readonly PcbVia[], pads: readonly BoardPadDto[]): PcbSegment[] {
  const dx = trace.x2-trace.x1, dy = trace.y2-trace.y1;
  const length = Math.hypot(dx, dy);
  if (length < EPS) return [];
  const offset = (delta.x * -dy + delta.y * dx) / length;
  if (Math.abs(offset) < EPS) return [];
  const ox = -dy / length * offset, oy = dx / length * offset;
  const selectedIds = new Set(selected.map(t => t.id));
  const nodes = new Map<string, {point:Point; trace:PcbSegment; degree:number}>();
  const result = selected.map(t => {
    for (const point of [{x:t.x1,y:t.y1},{x:t.x2,y:t.y2}]) {
      const key = JSON.stringify([t.netName,t.layer,point.x,point.y]);
      const node = nodes.get(key);
      if (node) { node.degree++; if (t.width < node.trace.width) node.trace = t; }
      else nodes.set(key, {point, trace:t, degree:1});
    }
    return {...t,id:crypto.randomUUID(),x1:t.x1+ox,y1:t.y1+oy,x2:t.x2+ox,y2:t.y2+oy};
  });
  for (const {point, trace:t, degree} of nodes.values()) {
    const attached = degree === 1 || all.some(other => !selectedIds.has(other.id) && other.netName === t.netName && other.layer === t.layer && traceDistance(point.x,point.y,other) <= (t.width+other.width)/2 + EPS)
      || vias.some(v => v.netName === t.netName && Math.hypot(v.x-point.x,v.y-point.y) <= (v.diameter ?? 0)/2+t.width/2+EPS)
      || pads.some(p => p.net === t.netName && padSupportsCopperLayer(p, t.layer) && Math.abs(p.x-point.x) <= p.w/2+t.width/2 && Math.abs(p.y-point.y) <= p.h/2+t.width/2);
    if (attached) result.push({...t,id:crypto.randomUUID(),x1:point.x,y1:point.y,x2:point.x+ox,y2:point.y+oy});
  }
  if (selected.length === 1 && result.length === 3) {
    const tail=result[2];
    return [result[1], result[0], {...tail,x1:tail.x2,y1:tail.y2,x2:tail.x1,y2:tail.y1}];
  }
  return result;
}

/** A mid-segment junction would be stranded by a two-ended reroute. */
export function hasInteriorContacts(trace: PcbSegment, traces: readonly PcbSegment[], vias: readonly PcbVia[], pads: readonly BoardPadDto[]): boolean {
  const a = {x:trace.x1,y:trace.y1}, b = {x:trace.x2,y:trace.y2};
  // A contact overlapping an endpoint remains attached when that endpoint is
  // retained. Tiny pad-escape stubs often end a fraction of a unit away from
  // it; requiring their centres to be identical falsely calls them branches.
  const onInterior = (p: Point, radius = 0) => Math.hypot(p.x-a.x,p.y-a.y) > radius + EPS && Math.hypot(p.x-b.x,p.y-b.y) > radius + EPS
    && distancePointToSegment(p.x,p.y,a.x,a.y,b.x,b.y) <= radius + EPS;
  for (const via of vias) {
    if (via.netName === trace.netName && onInterior(via, (via.diameter ?? 0)/2 + trace.width/2)) return true;
  }
  for (const pad of pads) {
    if (pad.net !== trace.netName || !padSupportsCopperLayer(pad, trace.layer)) continue;
    const box = [pad.x-pad.w/2-trace.width/2, pad.y-pad.h/2-trace.width/2, pad.x+pad.w/2+trace.width/2, pad.y+pad.h/2+trace.width/2] as const;
    const endpointInside = (p:Point) => p.x>=box[0] && p.x<=box[2] && p.y>=box[1] && p.y<=box[3];
    if (!endpointInside(a) && !endpointInside(b) && segmentIntersectsBox(a.x,a.y,b.x,b.y,...box)) return true;
  }
  for (const other of traces) {
    if (other.id === trace.id || other.netName !== trace.netName || other.layer !== trace.layer) continue;
    const c={x:other.x1,y:other.y1}, d={x:other.x2,y:other.y2};
    const contactRadius = (trace.width + other.width) / 2;
    if (onInterior(c, contactRadius) || onInterior(d, contactRadius)) return true;
    // A long same-net segment can overlap or cross the middle even when both
    // of its endpoints lie outside the selected segment.
    if (distancePointToSegment((a.x+b.x)/2,(a.y+b.y)/2,c.x,c.y,d.x,d.y) <= contactRadius + EPS
      && distancePointToSegment(a.x,a.y,c.x,c.y,d.x,d.y) > contactRadius + EPS
      && distancePointToSegment(b.x,b.y,c.x,c.y,d.x,d.y) > contactRadius + EPS) return true;
    const cross=(p:Point,q:Point,r:Point)=>(q.x-p.x)*(r.y-p.y)-(q.y-p.y)*(r.x-p.x);
    if (cross(a,b,c)*cross(a,b,d)<0 && cross(c,d,a)*cross(c,d,b)<0
      && distancePointToSegment(a.x,a.y,c.x,c.y,d.x,d.y) > contactRadius + EPS
      && distancePointToSegment(b.x,b.y,c.x,c.y,d.x,d.y) > contactRadius + EPS) return true;
  }
  return false;
}
