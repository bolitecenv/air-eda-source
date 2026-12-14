import type { PcbSegment } from './types';
import { distancePointToSegment } from './pcbGeometry';

type Geometry = Pick<PcbSegment, 'x1' | 'x2' | 'y1' | 'y2' | 'bulge'>;

export function traceCommand({x1, y1, x2, y2, bulge: b}: Geometry) {
  const start = `M${x1},${y1}`;
  if (!b) return `${start}L${x2},${y2}`;
  const r = Math.hypot(x2-x1, y2-y1) * (1+b*b) / (4*Math.abs(b));
  return `${start}A${r},${r} 0 ${Math.abs(b)>1?1:0} ${b>0?1:0} ${x2},${y2}`;
}

function circle({x1,y1,x2,y2,bulge}: Geometry) {
  const b = bulge!;
  const k = (1/b-b)/4;
  const cx = (x1+x2)/2-k*(y2-y1), cy = (y1+y2)/2+k*(x2-x1);
  return {cx, cy, r:Math.hypot(x1-cx,y1-cy), start:Math.atan2(y1-cy,x1-cx), sweep:4*Math.atan(b)};
}

export function traceDistance(x:number, y:number, t:Geometry) {
  if (!t.bulge) return distancePointToSegment(x,y,t.x1,t.y1,t.x2,t.y2);
  const {cx,cy,r,start,sweep} = circle(t);
  const tau = Math.PI*2;
  const angle = ((Math.atan2(y-cy,x-cx)-start)*Math.sign(sweep)+tau)%tau;
  return angle <= Math.abs(sweep) ? Math.abs(Math.hypot(x-cx,y-cy)-r)
    : Math.min(Math.hypot(t.x1-x,t.y1-y),Math.hypot(t.x2-x,t.y2-y));
}

// For clipping and the 3D mesh only. The editor retains one selectable object.
export function traceChords(t:Geometry): Geometry[] {
  if (!t.bulge) return [t];
  const {cx,cy,r,start,sweep} = circle(t);
  const count = Math.ceil(Math.abs(sweep)/(Math.PI/36));
  let {x1,y1} = t;
  return Array.from({length:count}, (_,i) => {
    const a = start+sweep*(i+1)/count;
    const x2 = i+1===count?t.x2:cx+r*Math.cos(a);
    const y2 = i+1===count?t.y2:cy+r*Math.sin(a);
    const part = {x1,y1,x2,y2};
    x1=x2; y1=y2;
    return part;
  });
}
