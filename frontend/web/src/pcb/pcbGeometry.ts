import type { PcbRouteMode } from './types';

const ROUTE_CORNER_DEADZONE = 18;

/** Keep short manual routes direct instead of creating unusable micro-corners. */
export function resolveEffectiveRouteMode(
  start: { x: number; y: number },
  end: { x: number; y: number },
  mode: PcbRouteMode,
): PcbRouteMode {
  if (mode === 'free') return mode;

  const dx = Math.abs(end.x - start.x);
  const dy = Math.abs(end.y - start.y);
  if (Math.hypot(dx, dy) < ROUTE_CORNER_DEADZONE) return 'free';
  if (mode === 'angle45' && Math.min(dx, dy) < ROUTE_CORNER_DEADZONE) return 'free';
  return mode;
}

export function distancePointToSegment(
  px: number,
  py: number,
  x1: number,
  y1: number,
  x2: number,
  y2: number,
): number {
  const dx = x2 - x1;
  const dy = y2 - y1;
  const lengthSquared = dx * dx + dy * dy;
  if (lengthSquared === 0) return Math.hypot(px - x1, py - y1);

  const position = Math.max(0, Math.min(1, ((px - x1) * dx + (py - y1) * dy) / lengthSquared));
  return Math.hypot(px - (x1 + position * dx), py - (y1 + position * dy));
}

export function pointInBox(
  px: number,
  py: number,
  bx1: number,
  by1: number,
  bx2: number,
  by2: number,
): boolean {
  return px >= bx1 && px <= bx2 && py >= by1 && py <= by2;
}

function segmentsCross(
  ax1: number,
  ay1: number,
  ax2: number,
  ay2: number,
  bx1: number,
  by1: number,
  bx2: number,
  by2: number,
): boolean {
  const orient = (ox: number, oy: number, px: number, py: number, qx: number, qy: number) => (
    (px - ox) * (qy - oy) - (py - oy) * (qx - ox)
  );
  const d1 = orient(ax1, ay1, ax2, ay2, bx1, by1);
  const d2 = orient(ax1, ay1, ax2, ay2, bx2, by2);
  const d3 = orient(bx1, by1, bx2, by2, ax1, ay1);
  const d4 = orient(bx1, by1, bx2, by2, ax2, ay2);
  return d1 * d2 < 0 && d3 * d4 < 0;
}

/** Whether a segment can be captured by an axis-aligned marquee selection. */
export function segmentIntersectsBox(
  x1: number,
  y1: number,
  x2: number,
  y2: number,
  bx1: number,
  by1: number,
  bx2: number,
  by2: number,
): boolean {
  if (pointInBox(x1, y1, bx1, by1, bx2, by2) || pointInBox(x2, y2, bx1, by1, bx2, by2)) {
    return true;
  }
  const edges: Array<[number, number, number, number]> = [
    [bx1, by1, bx2, by1],
    [bx2, by1, bx2, by2],
    [bx2, by2, bx1, by2],
    [bx1, by2, bx1, by1],
  ];
  return edges.some(([ex1, ey1, ex2, ey2]) => segmentsCross(x1, y1, x2, y2, ex1, ey1, ex2, ey2));
}
