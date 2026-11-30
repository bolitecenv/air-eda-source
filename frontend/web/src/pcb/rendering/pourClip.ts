import type { RenderPour } from '../types';

type Point = [number, number];
type Knockout = RenderPour['knockouts'][number];

/// What a pour knock-out clears once confined to its own pour's outline —
/// the same rule as the backend Gerber export (`clip_knockout`). Drawn
/// verbatim, a knock-out near the outline also paints over a neighbouring
/// pour, which then looks (and in the Gerber was) missing copper.
export type ClippedKnockout =
  | { kind: 'whole' }
  | { kind: 'region'; points: Point[] }
  | { kind: 'outside' };

const SEGMENTS = 32;

/// Convex polygon covering a knock-out. Circles are circumscribed, so the
/// polygon never clears less than the round knock-out does.
export function knockoutPolygon(knockout: Knockout): Point[] {
  const grow = 1 / Math.cos(Math.PI / SEGMENTS);
  const arc = (cx: number, cy: number, r: number, from: number, steps: number): Point[] =>
    Array.from({ length: steps + 1 }, (_, i) => {
      const a = from + (2 * Math.PI * i) / SEGMENTS;
      return [cx + r * grow * Math.cos(a), cy + r * grow * Math.sin(a)];
    });
  if (knockout.kind === 'rect') {
    const { x, y, w, h } = knockout;
    return [[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
  }
  if (knockout.kind === 'disc') {
    return arc(knockout.x, knockout.y, knockout.r, 0, SEGMENTS).slice(0, -1);
  }
  const { x1, y1, x2, y2, width } = knockout;
  const heading = Math.atan2(y2 - y1, x2 - x1);
  return [
    ...arc(x2, y2, width / 2, heading - Math.PI / 2, SEGMENTS / 2),
    ...arc(x1, y1, width / 2, heading + Math.PI / 2, SEGMENTS / 2),
  ];
}

function signedArea(polygon: Point[]): number {
  let sum = 0;
  polygon.forEach(([ax, ay], i) => {
    const [bx, by] = polygon[(i + 1) % polygon.length];
    sum += ax * by - bx * ay;
  });
  return sum / 2;
}

/// Sutherland–Hodgman: `subject` (any simple polygon) ∩ `clip` (convex).
export function clipToConvex(subject: Point[], clip: Point[]): Point[] {
  const orientation = Math.sign(signedArea(clip));
  let output = subject.slice();
  for (let i = 0; i < clip.length && output.length > 0; i += 1) {
    const [ax, ay] = clip[i];
    const [bx, by] = clip[(i + 1) % clip.length];
    const side = ([px, py]: Point) => orientation * ((bx - ax) * (py - ay) - (by - ay) * (px - ax));
    const input = output;
    output = [];
    input.forEach((p, j) => {
      const q = input[(j + 1) % input.length];
      const sp = side(p);
      const sq = side(q);
      if (sp >= 0) output.push(p);
      if (sp >= 0 !== sq >= 0) {
        const t = sp / (sp - sq);
        output.push([p[0] + t * (q[0] - p[0]), p[1] + t * (q[1] - p[1])]);
      }
    });
  }
  return output;
}

export function clipKnockout(outline: Point[], knockout: Knockout): ClippedKnockout {
  const shape = knockoutPolygon(knockout);
  const clipped = clipToConvex(outline, shape);
  const area = Math.abs(signedArea(clipped));
  const full = Math.abs(signedArea(shape));
  if (clipped.length < 3 || area <= 1e-9) return { kind: 'outside' };
  if (area >= full * (1 - 1e-9)) return { kind: 'whole' };
  return { kind: 'region', points: clipped };
}

/// The pour's board-edge clearance strip, one stadium per outline edge.
export function edgeStripKnockouts(outline: Point[], edgeClearance: number): Knockout[] {
  if (!(edgeClearance > 0)) return [];
  return outline.map(([x1, y1], i) => {
    const [x2, y2] = outline[(i + 1) % outline.length];
    return { kind: 'track', x1, y1, x2, y2, width: 2 * edgeClearance } as Knockout;
  });
}
