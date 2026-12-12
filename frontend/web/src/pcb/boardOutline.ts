import { distancePointToSegment } from './pcbGeometry';

export type OutlinePoint = [number, number];
export type OutlineCorner = { kind: 'sharp' } | { kind: 'chamfer' | 'fillet'; size: number };
export type OutlineVertex = { point: OutlinePoint; corner: OutlineCorner };
export type BoardOutline =
  | { kind: 'circle'; center: OutlinePoint; radius: number }
  | { kind: 'polygon'; vertices: OutlineVertex[] };
export type OutlineEdge =
  | { kind: 'line'; start: OutlinePoint; end: OutlinePoint }
  | { kind: 'arc'; start: OutlinePoint; end: OutlinePoint; center: OutlinePoint; clockwise: boolean };
export type OutlineGeometry = {
  outline: BoardOutline;
  path: string;
  edges: OutlineEdge[];
  polygon: OutlinePoint[];
  bounds: [number, number, number, number];
  chord_error: number;
};

export type OutlineHit =
  | { kind: 'vertex'; index: number }
  | { kind: 'edge'; index: number }
  | { kind: 'circle-center' }
  | { kind: 'circle-radius' };

const MIN_OUTLINE_SPAN = 1;
const OUTLINE_EPS = 1e-6;

export function rectangleOutline(
  x = 100, y = 100, width = 800, height = 700, corners: OutlineCorner[] = [],
): BoardOutline {
  return {
    kind: 'polygon',
    vertices: ([[x, y], [x + width, y], [x + width, y + height], [x, y + height]] as OutlinePoint[])
      .map((point, i) => ({ point, corner: corners[i] ?? { kind: 'sharp' } })),
  };
}

export function outlineRectangle(outline: BoardOutline): [number, number, number, number] | null {
  if (outline.kind !== 'polygon' || outline.vertices.length !== 4) return null;
  const [a, b, c, d] = outline.vertices.map(v => v.point);
  return a[1] === b[1] && b[0] === c[0] && c[1] === d[1] && d[0] === a[0] && b[0] > a[0] && d[1] > a[1]
    ? [a[0], a[1], b[0] - a[0], d[1] - a[1]] : null;
}

/** Synchronous SVG path fallback for live drag rendering before server geometry arrives. */
export function outlineDraftPath(outline: BoardOutline): string {
  if (outline.kind === 'circle') {
    const [cx, cy] = outline.center;
    const r = outline.radius;
    if (!(r > 0)) return '';
    return `M ${cx - r} ${cy} A ${r} ${r} 0 1 0 ${cx + r} ${cy} A ${r} ${r} 0 1 0 ${cx - r} ${cy} Z`;
  }
  if (outline.vertices.length < 3) return '';
  return `M ${outline.vertices.map((v) => `${v.point[0]} ${v.point[1]}`).join(' L ')} Z`;
}

/** CSS cursor matching an outline segment's drag direction. */
export function outlineEdgeCursor(a: OutlinePoint, b: OutlinePoint): 'ns-resize' | 'ew-resize' | 'move' {
  if (Math.abs(a[1] - b[1]) < OUTLINE_EPS) return 'ns-resize';
  if (Math.abs(a[0] - b[0]) < OUTLINE_EPS) return 'ew-resize';
  return 'move';
}

function sameCorner(a: OutlineCorner, b: OutlineCorner): boolean {
  if (a.kind !== b.kind) return false;
  if (a.kind === 'sharp' || b.kind === 'sharp') return true;
  return Math.abs(a.size - b.size) < OUTLINE_EPS;
}

/** Whether two board outline definitions have identical geometry and corner styles. */
export function sameBoardOutline(a: BoardOutline, b: BoardOutline): boolean {
  if (a.kind !== b.kind) return false;
  if (a.kind === 'circle' && b.kind === 'circle') {
    return (
      Math.abs(a.center[0] - b.center[0]) < OUTLINE_EPS
      && Math.abs(a.center[1] - b.center[1]) < OUTLINE_EPS
      && Math.abs(a.radius - b.radius) < OUTLINE_EPS
    );
  }
  if (a.kind === 'polygon' && b.kind === 'polygon') {
    if (a.vertices.length !== b.vertices.length) return false;
    return a.vertices.every((v, i) => {
      const other = b.vertices[i];
      return (
        Math.abs(v.point[0] - other.point[0]) < OUTLINE_EPS
        && Math.abs(v.point[1] - other.point[1]) < OUTLINE_EPS
        && sameCorner(v.corner, other.corner)
      );
    });
  }
  return false;
}

/** Hit-test vertices and edges of a native board outline. */
export function hitTestBoardOutline(
  outline: BoardOutline,
  point: OutlinePoint,
  slack: number,
  renderedPolygon?: readonly OutlinePoint[],
): OutlineHit | null {
  const vertexSlack = slack * 1.4;
  if (outline.kind === 'circle') {
    const dist = Math.hypot(point[0] - outline.center[0], point[1] - outline.center[1]);
    if (dist <= vertexSlack) return { kind: 'circle-center' };
    if (Math.abs(dist - outline.radius) <= slack) return { kind: 'circle-radius' };
    return null;
  }

  const n = outline.vertices.length;
  if (n < 3) return null;

  let bestVertexIndex = -1;
  let bestVertexDist = Infinity;
  for (let i = 0; i < n; i += 1) {
    const [vx, vy] = outline.vertices[i].point;
    const dist = Math.hypot(point[0] - vx, point[1] - vy);
    if (dist < bestVertexDist) {
      bestVertexDist = dist;
      bestVertexIndex = i;
    }
  }
  if (bestVertexIndex >= 0 && bestVertexDist <= vertexSlack) {
    return { kind: 'vertex', index: bestVertexIndex };
  }

  let bestEdgeIndex = -1;
  let bestEdgeDist = Infinity;
  for (let i = 0; i < n; i += 1) {
    const a = outline.vertices[i].point;
    const b = outline.vertices[(i + 1) % n].point;
    const dist = distancePointToSegment(point[0], point[1], a[0], a[1], b[0], b[1]);
    if (dist < bestEdgeDist) {
      bestEdgeDist = dist;
      bestEdgeIndex = i;
    }
  }
  if (bestEdgeIndex >= 0 && bestEdgeDist <= slack) {
    return { kind: 'edge', index: bestEdgeIndex };
  }

  if (renderedPolygon && renderedPolygon.length >= 3) {
    let minRenderedDist = Infinity;
    for (let i = 0; i < renderedPolygon.length; i += 1) {
      const a = renderedPolygon[i];
      const b = renderedPolygon[(i + 1) % renderedPolygon.length];
      minRenderedDist = Math.min(minRenderedDist, distancePointToSegment(point[0], point[1], a[0], a[1], b[0], b[1]));
    }
    if (minRenderedDist <= slack) {
      if (bestVertexIndex >= 0 && bestVertexDist <= bestEdgeDist * 1.5) {
        return { kind: 'vertex', index: bestVertexIndex };
      }
      if (bestEdgeIndex >= 0) {
        return { kind: 'edge', index: bestEdgeIndex };
      }
    }
  }

  return null;
}

/** Move one vertex of a polygon outline, optionally keeping rectangle geometry intact. */
export function moveOutlineVertex(
  outline: BoardOutline,
  index: number,
  point: OutlinePoint,
  keepRectangle: boolean,
): BoardOutline {
  if (outline.kind !== 'polygon' || index < 0 || index >= outline.vertices.length) return outline;
  if (keepRectangle) {
    const rect = outlineRectangle(outline);
    if (rect) {
      const [x1, y1, w, h] = rect;
      const x2 = x1 + w;
      const y2 = y1 + h;
      const corners = outline.vertices.map((v) => v.corner);
      if (index === 0) {
        const nx1 = Math.min(point[0], x2 - MIN_OUTLINE_SPAN);
        const ny1 = Math.min(point[1], y2 - MIN_OUTLINE_SPAN);
        return rectangleOutline(nx1, ny1, x2 - nx1, y2 - ny1, corners);
      }
      if (index === 1) {
        const nx2 = Math.max(point[0], x1 + MIN_OUTLINE_SPAN);
        const ny1 = Math.min(point[1], y2 - MIN_OUTLINE_SPAN);
        return rectangleOutline(x1, ny1, nx2 - x1, y2 - ny1, corners);
      }
      if (index === 2) {
        const nx2 = Math.max(point[0], x1 + MIN_OUTLINE_SPAN);
        const ny2 = Math.max(point[1], y1 + MIN_OUTLINE_SPAN);
        return rectangleOutline(x1, y1, nx2 - x1, ny2 - y1, corners);
      }
      const nx1 = Math.min(point[0], x2 - MIN_OUTLINE_SPAN);
      const ny2 = Math.max(point[1], y1 + MIN_OUTLINE_SPAN);
      return rectangleOutline(nx1, y1, x2 - nx1, ny2 - y1, corners);
    }
  }
  return {
    ...outline,
    vertices: outline.vertices.map((v, i) => (i === index ? { ...v, point } : v)),
  };
}

/** Drag one edge of a polygon outline perpendicular to axis-aligned edges, or translate slanted edges. */
export function moveOutlineEdge(
  outline: BoardOutline,
  edgeIndex: number,
  startPoint: OutlinePoint,
  currentPoint: OutlinePoint,
): BoardOutline {
  if (outline.kind !== 'polygon' || outline.vertices.length < 3) return outline;
  const n = outline.vertices.length;
  const i = ((edgeIndex % n) + n) % n;
  const j = (i + 1) % n;
  const dx = currentPoint[0] - startPoint[0];
  const dy = currentPoint[1] - startPoint[1];
  const rect = outlineRectangle(outline);
  if (rect) {
    const [x1, y1, w, h] = rect;
    const x2 = x1 + w;
    const y2 = y1 + h;
    const corners = outline.vertices.map((v) => v.corner);
    if (i === 0) {
      const ny1 = Math.min(y1 + dy, y2 - MIN_OUTLINE_SPAN);
      return rectangleOutline(x1, ny1, x2 - x1, y2 - ny1, corners);
    }
    if (i === 1) {
      const nx2 = Math.max(x2 + dx, x1 + MIN_OUTLINE_SPAN);
      return rectangleOutline(x1, y1, nx2 - x1, y2 - y1, corners);
    }
    if (i === 2) {
      const ny2 = Math.max(y2 + dy, y1 + MIN_OUTLINE_SPAN);
      return rectangleOutline(x1, y1, x2 - x1, ny2 - y1, corners);
    }
    const nx1 = Math.min(x1 + dx, x2 - MIN_OUTLINE_SPAN);
    return rectangleOutline(nx1, y1, x2 - nx1, y2 - y1, corners);
  }

  const a = outline.vertices[i].point;
  const b = outline.vertices[j].point;
  const moveDx = Math.abs(a[1] - b[1]) < OUTLINE_EPS ? 0 : dx;
  const moveDy = Math.abs(a[0] - b[0]) < OUTLINE_EPS ? 0 : dy;
  return {
    ...outline,
    vertices: outline.vertices.map((v, idx) => (
      idx === i || idx === j
        ? { ...v, point: [v.point[0] + moveDx, v.point[1] + moveDy] as OutlinePoint }
        : v
    )),
  };
}

/** Translate a circular outline by dragging its center. */
export function moveOutlineCircleCenter(
  outline: BoardOutline,
  startPoint: OutlinePoint,
  currentPoint: OutlinePoint,
): BoardOutline {
  if (outline.kind !== 'circle') return outline;
  const dx = currentPoint[0] - startPoint[0];
  const dy = currentPoint[1] - startPoint[1];
  return {
    ...outline,
    center: [outline.center[0] + dx, outline.center[1] + dy],
  };
}

/** Resize a circular outline by dragging its circumference to a point. */
export function resizeOutlineCircleRadius(
  outline: BoardOutline,
  point: OutlinePoint,
): BoardOutline {
  if (outline.kind !== 'circle') return outline;
  const radius = Math.max(MIN_OUTLINE_SPAN, Math.hypot(point[0] - outline.center[0], point[1] - outline.center[1]));
  return { ...outline, radius };
}
