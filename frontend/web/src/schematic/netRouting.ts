import type { SchematicPoint } from './types';

/** Shared display bounds. Routing decisions live on the server. */
export type ObstacleBox = { left: number; right: number; top: number; bottom: number };
export type RoutePoint = { x: number; y: number };
export type RouteMode = 'hvh' | 'vhv';

type BuiltRoute = {
  d: string;
  points: RoutePoint[];
  labelX: number;
  labelY: number;
  mode: RouteMode;
  mid: number;
};

function toPath(points: RoutePoint[]): string {
  return points.map((point, index) => `${index === 0 ? 'M' : 'L'} ${point.x} ${point.y}`).join(' ');
}

function labelPosition(a: RoutePoint, b: RoutePoint): RoutePoint {
  return Math.abs(b.x - a.x) >= Math.abs(b.y - a.y)
    ? { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 - 12 }
    : { x: (a.x + b.x) / 2 + 12, y: (a.y + b.y) / 2 };
}

/** SVG-only rendering of a server-resolved polyline. */
export function pathFromPoints(points: RoutePoint[]): string {
  return toPath(points);
}

/// Decorate server geometry with SVG-only label and handle positions. It does
/// not add, move, project or canonicalize wire vertices.
export function routeFromPoints(points: SchematicPoint[]): BuiltRoute {
  // Callers filter malformed DTOs rather than inventing a placeholder route.
  const safe = points;
  const horizontalFirst = Math.abs(safe[1].y - safe[0].y) < 1e-6;
  const mode: RouteMode = horizontalFirst ? 'hvh' : 'vhv';
  const mid = safe.length >= 3
    ? (horizontalFirst ? safe[1].x : safe[1].y)
    : (horizontalFirst ? (safe[0].x + safe[safe.length - 1].x) / 2 : (safe[0].y + safe[safe.length - 1].y) / 2);
  const middle = Math.floor(safe.length / 2);
  const [a, b] = safe[middle - 1] && safe[middle] ? [safe[middle - 1], safe[middle]] : [safe[0], safe[safe.length - 1]];
  const label = labelPosition(a, b);
  return { d: toPath(safe), points: safe, labelX: label.x, labelY: label.y, mode, mid };
}
