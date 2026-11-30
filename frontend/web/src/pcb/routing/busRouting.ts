import { buildPolylineSegments } from '../../common/routing';
import type { NetAnchor } from '../usePcbConnectivityGeometry';
import type { PcbLayerId, PcbRouteMode, PcbSegment } from '../types';

type Point = {x:number;y:number};
/** `viaId`: the member's tip is a via just placed by a bus layer change. */
export type BusAnchor = NetAnchor & {tipTraceId?: string; viaId?: string};

/** Apply the same path translation to every net so the bus keeps its pitch. */
export function buildBusSegments(anchors: readonly BusAnchor[], end: Point, mode:PcbRouteMode, layer:PcbLayerId, widthFor:(net:string)=>number): PcbSegment[] {
  if (!anchors.length) return [];
  const lead = anchors[0];
  const path = buildPolylineSegments(lead, end, mode).filter(s => Math.hypot(s.x2-s.x1,s.y2-s.y1) > 1e-6);
  return anchors.flatMap(anchor => path.map(segment => ({
    id:crypto.randomUUID(),layer,width:widthFor(anchor.netName),netName:anchor.netName,
    x1:segment.x1+anchor.x-lead.x,y1:segment.y1+anchor.y-lead.y,
    x2:segment.x2+anchor.x-lead.x,y2:segment.y2+anchor.y-lead.y,
  })));
}
