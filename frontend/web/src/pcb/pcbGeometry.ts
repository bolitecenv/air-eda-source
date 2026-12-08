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

/** Whether a segment intersects or lies inside an axis-aligned marquee box (Liang-Barsky). */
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
  const dx = x2 - x1;
  const dy = y2 - y1;
  let t0 = 0;
  let t1 = 1;
  const clips: Array<[number, number]> = [
    [-dx, x1 - bx1],
    [dx, bx2 - x1],
    [-dy, y1 - by1],
    [dy, by2 - y1],
  ];
  for (const [p, q] of clips) {
    if (p === 0) {
      if (q < 0) return false;
    } else {
      const r = q / p;
      if (p < 0) {
        if (r > t1) return false;
        if (r > t0) t0 = r;
      } else {
        if (r < t0) return false;
        if (r < t1) t1 = r;
      }
    }
  }
  return t0 <= t1;
}
