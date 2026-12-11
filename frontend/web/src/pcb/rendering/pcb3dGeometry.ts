import * as THREE from 'three';
import { isNonPlatedHole, type FootprintGeometry, type FootprintPad } from '../footprints';
import { resolvePadShape, type RenderPad } from '../pcbHelpers';

export type BoardDrillHole = {
  cx: number;
  cy: number;
  width: number;
  height: number;
  rotZ: number;
  plated: boolean;
  kind: 'pth' | 'npth' | 'via';
};

export type ClippedSegment = {
  x1: number;
  y1: number;
  x2: number;
  y2: number;
  capStart: boolean;
  capEnd: boolean;
};

/** Body in the model holder's local coordinates; the holder applies side/rotation. */
export function createFallbackBody(
  geometry: FootprintGeometry,
  material: THREE.Material,
  mmPerCanvasUnit: number,
): THREE.Mesh {
  const box = new THREE.Mesh(
    new THREE.BoxGeometry(geometry.bodyW * mmPerCanvasUnit, geometry.bodyH * mmPerCanvasUnit, 1),
    material,
  );
  box.position.set(
    (geometry.bodyX + geometry.bodyW / 2 - (geometry.originX ?? geometry.width / 2)) * mmPerCanvasUnit,
    -(geometry.bodyY + geometry.bodyH / 2 - (geometry.originY ?? geometry.height / 2)) * mmPerCanvasUnit,
    0.5,
  );
  return box;
}

/** World transform of a unit-box fallback instance, including its footprint pose. */
export function fallbackInstanceMatrix(geometry: FootprintGeometry, holder: THREE.Matrix4, mm: number): THREE.Matrix4 {
  const local = new THREE.Matrix4().compose(new THREE.Vector3(
    (geometry.bodyX + geometry.bodyW / 2 - (geometry.originX ?? geometry.width / 2)) * mm,
    -(geometry.bodyY + geometry.bodyH / 2 - (geometry.originY ?? geometry.height / 2)) * mm,
    0.5,
  ), new THREE.Quaternion(), new THREE.Vector3(geometry.bodyW * mm, geometry.bodyH * mm, 1));
  return holder.clone().multiply(local);
}

/** Resolve drill hole width/height in mm for a PTH or NPTH pad, matching 2D rendering. */
export function padHoleDimensionsMm(
  pad: FootprintPad,
  mm: number,
): { width: number; height: number; isOval: boolean } | null {
  if (!pad.platedThrough && !isNonPlatedHole(pad)) return null;
  const rawW = Math.max(0.8, pad.holeWidth ?? pad.holeDiameter ?? Math.min(pad.w, pad.h) * 0.45);
  const rawH = Math.max(0.8, pad.holeHeight ?? pad.holeDiameter ?? rawW);
  const width = rawW * mm;
  const height = rawH * mm;
  const isOval =
    (pad.holeShape ?? (Math.abs(rawW - rawH) < 0.05 ? 'circle' : 'oval')).toLowerCase() === 'oval'
    && Math.abs(width - height) >= 0.005;
  if (!isOval) {
    const d = Math.min(width, height);
    return { width: d, height: d, isOval: false };
  }
  return { width, height, isOval: true };
}

/** Sample a CCW 2D polygon for a circular or oval/slotted hole in mm coordinates. */
export function sampleHolePolygon(
  cx: number,
  cy: number,
  width: number,
  height: number,
  rotZ: number,
  segments = 20,
): THREE.Vector2[] {
  const count = Math.max(8, segments);
  const points: THREE.Vector2[] = [];
  if (Math.abs(width - height) < 0.005) {
    const r = Math.min(width, height) / 2;
    for (let i = 0; i < count; i++) {
      const a = (i / count) * Math.PI * 2;
      points.push(new THREE.Vector2(cx + r * Math.cos(a), cy + r * Math.sin(a)));
    }
    return points;
  }

  const major = Math.max(width, height);
  const minor = Math.min(width, height);
  const r = minor / 2;
  const halfStraight = (major - minor) / 2;
  const axisAngle = width >= height ? rotZ : rotZ + Math.PI / 2;
  const cos = Math.cos(axisAngle);
  const sin = Math.sin(axisAngle);
  const pushLocal = (lx: number, ly: number) => {
    points.push(new THREE.Vector2(cx + lx * cos - ly * sin, cy + lx * sin + ly * cos));
  };
  const halfSteps = Math.max(6, Math.round(count / 2));
  for (let i = 0; i <= halfSteps; i++) {
    const a = -Math.PI / 2 + (i / halfSteps) * Math.PI;
    pushLocal(halfStraight + r * Math.cos(a), r * Math.sin(a));
  }
  for (let i = 0; i <= halfSteps; i++) {
    const a = Math.PI / 2 + (i / halfSteps) * Math.PI;
    pushLocal(-halfStraight + r * Math.cos(a), r * Math.sin(a));
  }
  return points;
}

/** Build a 2D pad copper shape centered at (0, 0), punching the drill hole when plated. */
export function createPadShape(
  pad: FootprintPad,
  mm: number,
  hole?: { width: number; height: number } | null,
): THREE.Shape | null {
  const w = pad.w * mm;
  const h = pad.h * mm;
  if (w <= 0 || h <= 0) return null;
  if (hole && (hole.width >= w - 0.005 || hole.height >= h - 0.005)) {
    return null;
  }

  const kind = resolvePadShape(pad as RenderPad);
  let shape: THREE.Shape;
  if (kind === 'circle') {
    const d = Math.min(w, h);
    shape = new THREE.Shape(sampleHolePolygon(0, 0, d, d, 0, 24));
  } else if (kind === 'oval') {
    shape = new THREE.Shape(sampleHolePolygon(0, 0, w, h, 0, 24));
  } else if (kind === 'right_triangle') {
    shape = new THREE.Shape([
      new THREE.Vector2(-w / 2, h / 2),
      new THREE.Vector2(-w / 2, -h / 2),
      new THREE.Vector2(w / 2, h / 2),
    ]);
  } else if (kind === 'roundrect') {
    const r = Math.min(w, h) * Math.max(0, Math.min(0.5, pad.roundrectRatio ?? 0.25));
    if (r <= 1e-4) {
      shape = new THREE.Shape([
        new THREE.Vector2(-w / 2, -h / 2),
        new THREE.Vector2(w / 2, -h / 2),
        new THREE.Vector2(w / 2, h / 2),
        new THREE.Vector2(-w / 2, h / 2),
      ]);
    } else {
      const hw = w / 2;
      const hh = h / 2;
      shape = new THREE.Shape();
      shape.moveTo(-hw + r, -hh);
      shape.lineTo(hw - r, -hh);
      shape.absarc(hw - r, -hh + r, r, -Math.PI / 2, 0, false);
      shape.lineTo(hw, hh - r);
      shape.absarc(hw - r, hh - r, r, 0, Math.PI / 2, false);
      shape.lineTo(-hw + r, hh);
      shape.absarc(-hw + r, hh - r, r, Math.PI / 2, Math.PI, false);
      shape.lineTo(-hw, -hh + r);
      shape.absarc(-hw + r, -hh + r, r, Math.PI, (Math.PI * 3) / 2, false);
    }
  } else {
    shape = new THREE.Shape([
      new THREE.Vector2(-w / 2, -h / 2),
      new THREE.Vector2(w / 2, -h / 2),
      new THREE.Vector2(w / 2, h / 2),
      new THREE.Vector2(-w / 2, h / 2),
    ]);
  }

  if (hole) {
    shape.holes.push(new THREE.Path(sampleHolePolygon(0, 0, hole.width, hole.height, 0, 20)));
  }
  return shape;
}

/** Build an open-ended vertical barrel wall along a closed 2D ring from zBottom to zTop. */
export function createHoleBarrelGeometry(
  ring: THREE.Vector2[],
  zBottom: number,
  zTop: number,
): THREE.BufferGeometry {
  const n = ring.length;
  const positions = new Float32Array(n * 6 * 3);
  const normals = new Float32Array(n * 6 * 3);
  let offset = 0;

  for (let i = 0; i < n; i++) {
    const p0 = ring[i];
    const p1 = ring[(i + 1) % n];
    const dx = p1.x - p0.x;
    const dy = p1.y - p0.y;
    const len = Math.hypot(dx, dy) || 1;
    const nx = dy / len;
    const ny = -dx / len;

    const verts: Array<[number, number, number]> = [
      [p0.x, p0.y, zBottom],
      [p1.x, p1.y, zBottom],
      [p1.x, p1.y, zTop],
      [p0.x, p0.y, zBottom],
      [p1.x, p1.y, zTop],
      [p0.x, p0.y, zTop],
    ];
    for (const [vx, vy, vz] of verts) {
      positions[offset] = vx;
      positions[offset + 1] = vy;
      positions[offset + 2] = vz;
      normals[offset] = nx;
      normals[offset + 1] = ny;
      normals[offset + 2] = 0;
      offset += 3;
    }
  }

  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position', new THREE.BufferAttribute(positions, 3));
  geometry.setAttribute('normal', new THREE.BufferAttribute(normals, 3));
  return geometry;
}

function pointInPolygon(px: number, py: number, poly: THREE.Vector2[]): boolean {
  let inside = false;
  for (let i = 0, j = poly.length - 1; i < poly.length; j = i++) {
    const xi = poly[i].x;
    const yi = poly[i].y;
    const xj = poly[j].x;
    const yj = poly[j].y;
    if ((yi > py) !== (yj > py) && px < ((xj - xi) * (py - yi)) / (yj - yi) + xi) {
      inside = !inside;
    }
  }
  return inside;
}

function pointToSegmentDist(px: number, py: number, ax: number, ay: number, bx: number, by: number): number {
  const dx = bx - ax;
  const dy = by - ay;
  const lenSq = dx * dx + dy * dy;
  if (lenSq <= 1e-12) return Math.hypot(px - ax, py - ay);
  const t = Math.max(0, Math.min(1, ((px - ax) * dx + (py - ay) * dy) / lenSq));
  return Math.hypot(px - (ax + t * dx), py - (ay + t * dy));
}

function orient(ax: number, ay: number, bx: number, by: number, cx: number, cy: number): number {
  return (bx - ax) * (cy - ay) - (by - ay) * (cx - ax);
}

function segmentsIntersect(a0: THREE.Vector2, a1: THREE.Vector2, b0: THREE.Vector2, b1: THREE.Vector2): boolean {
  const d1 = orient(b0.x, b0.y, b1.x, b1.y, a0.x, a0.y);
  const d2 = orient(b0.x, b0.y, b1.x, b1.y, a1.x, a1.y);
  const d3 = orient(a0.x, a0.y, a1.x, a1.y, b0.x, b0.y);
  const d4 = orient(a0.x, a0.y, a1.x, a1.y, b1.x, b1.y);
  if (((d1 > 0 && d2 < 0) || (d1 < 0 && d2 > 0)) && ((d3 > 0 && d4 < 0) || (d3 < 0 && d4 > 0))) {
    return true;
  }
  const eps = 1e-9;
  if (Math.abs(d1) <= eps && pointToSegmentDist(a0.x, a0.y, b0.x, b0.y, b1.x, b1.y) <= eps) return true;
  if (Math.abs(d2) <= eps && pointToSegmentDist(a1.x, a1.y, b0.x, b0.y, b1.x, b1.y) <= eps) return true;
  if (Math.abs(d3) <= eps && pointToSegmentDist(b0.x, b0.y, a0.x, a0.y, a1.x, a1.y) <= eps) return true;
  if (Math.abs(d4) <= eps && pointToSegmentDist(b1.x, b1.y, a0.x, a0.y, a1.x, a1.y) <= eps) return true;
  return false;
}

function polygonsTooCloseOrOverlap(a: THREE.Vector2[], b: THREE.Vector2[], minMargin: number): boolean {
  let aMinX = Infinity, aMinY = Infinity, aMaxX = -Infinity, aMaxY = -Infinity;
  for (const p of a) {
    if (p.x < aMinX) aMinX = p.x;
    if (p.y < aMinY) aMinY = p.y;
    if (p.x > aMaxX) aMaxX = p.x;
    if (p.y > aMaxY) aMaxY = p.y;
  }
  let bMinX = Infinity, bMinY = Infinity, bMaxX = -Infinity, bMaxY = -Infinity;
  for (const p of b) {
    if (p.x < bMinX) bMinX = p.x;
    if (p.y < bMinY) bMinY = p.y;
    if (p.x > bMaxX) bMaxX = p.x;
    if (p.y > bMaxY) bMaxY = p.y;
  }
  if (aMaxX + minMargin <= bMinX || bMaxX + minMargin <= aMinX || aMaxY + minMargin <= bMinY || bMaxY + minMargin <= aMinY) {
    return false;
  }
  for (const p of a) {
    if (pointInPolygon(p.x, p.y, b)) return true;
  }
  for (const p of b) {
    if (pointInPolygon(p.x, p.y, a)) return true;
  }
  for (let i = 0; i < a.length; i++) {
    const a0 = a[i];
    const a1 = a[(i + 1) % a.length];
    for (let j = 0; j < b.length; j++) {
      const b0 = b[j];
      const b1 = b[(j + 1) % b.length];
      if (segmentsIntersect(a0, a1, b0, b1)) return true;
      if (pointToSegmentDist(a0.x, a0.y, b0.x, b0.y, b1.x, b1.y) < minMargin) return true;
      if (pointToSegmentDist(b0.x, b0.y, a0.x, a0.y, a1.x, a1.y) < minMargin) return true;
    }
  }
  return false;
}

/**
 * Filter candidate hole polygons so every accepted hole sits strictly inside `outer`
 * and stays separated from `outer`, `existingHoles`, and earlier accepted candidates.
 */
export function selectSafePolygonHoles(
  outer: THREE.Vector2[],
  existingHoles: THREE.Vector2[][],
  candidates: THREE.Vector2[][],
  minMargin = 0.015,
): THREE.Vector2[][] {
  if (outer.length < 3) return [];
  const accepted: THREE.Vector2[][] = [];
  const existing = [...existingHoles.filter(h => h.length >= 3)];

  for (const candidate of candidates) {
    if (candidate.length < 3) continue;
    let insideOuter = true;
    for (const v of candidate) {
      if (!pointInPolygon(v.x, v.y, outer)) {
        insideOuter = false;
        break;
      }
      for (let i = 0; i < outer.length; i++) {
        const o0 = outer[i];
        const o1 = outer[(i + 1) % outer.length];
        if (pointToSegmentDist(v.x, v.y, o0.x, o0.y, o1.x, o1.y) < minMargin) {
          insideOuter = false;
          break;
        }
      }
      if (!insideOuter) break;
    }
    if (!insideOuter) continue;

    let crossesOuter = false;
    for (let i = 0; i < outer.length && !crossesOuter; i++) {
      const o0 = outer[i];
      const o1 = outer[(i + 1) % outer.length];
      for (let j = 0; j < candidate.length; j++) {
        const c0 = candidate[j];
        const c1 = candidate[(j + 1) % candidate.length];
        if (segmentsIntersect(o0, o1, c0, c1) || pointToSegmentDist(o0.x, o0.y, c0.x, c0.y, c1.x, c1.y) < minMargin) {
          crossesOuter = true;
          break;
        }
      }
    }
    if (crossesOuter) continue;

    const overlapsOther = [...existing, ...accepted].some(other => polygonsTooCloseOrOverlap(candidate, other, minMargin));
    if (overlapsOther) continue;

    accepted.push(candidate);
  }
  return accepted;
}

export function isPointInsideHole(x: number, y: number, hole: BoardDrillHole): boolean {
  const rx = hole.width / 2;
  const ry = hole.height / 2;
  if (rx <= 0 || ry <= 0) return false;
  const dx = x - hole.cx;
  const dy = y - hole.cy;
  const cos = Math.cos(-hole.rotZ);
  const sin = Math.sin(-hole.rotZ);
  const lx = dx * cos - dy * sin;
  const ly = dx * sin + dy * cos;
  return (lx / rx) ** 2 + (ly / ry) ** 2 <= 1;
}

/** Clip a 2D copper segment outside all board drill holes so traces stop cleanly at hole edges. */
export function clipSegmentOutsideHoles(
  x1: number,
  y1: number,
  x2: number,
  y2: number,
  holes: BoardDrillHole[],
): ClippedSegment[] {
  const segLen = Math.hypot(x2 - x1, y2 - y1);
  if (segLen <= 1e-6) {
    const insideAny = holes.some(hole => isPointInsideHole(x1, y1, hole));
    return insideAny ? [] : [{ x1, y1, x2, y2, capStart: true, capEnd: true }];
  }

  const blocked: Array<[number, number]> = [];
  for (const hole of holes) {
    const rx = hole.width / 2;
    const ry = hole.height / 2;
    if (rx <= 0 || ry <= 0) continue;

    const cos = Math.cos(-hole.rotZ);
    const sin = Math.sin(-hole.rotZ);
    const dx1 = x1 - hole.cx;
    const dy1 = y1 - hole.cy;
    const dx2 = x2 - hole.cx;
    const dy2 = y2 - hole.cy;

    const lx1 = dx1 * cos - dy1 * sin;
    const ly1 = dx1 * sin + dy1 * cos;
    const lx2 = dx2 * cos - dy2 * sin;
    const ly2 = dx2 * sin + dy2 * cos;

    const ux = lx1 / rx;
    const uy = ly1 / ry;
    const vx = (lx2 - lx1) / rx;
    const vy = (ly2 - ly1) / ry;

    const a = vx * vx + vy * vy;
    const b = 2 * (ux * vx + uy * vy);
    const c = ux * ux + uy * uy - 1;

    if (a < 1e-12) {
      if (c <= 0) blocked.push([0, 1]);
      continue;
    }

    const disc = b * b - 4 * a * c;
    if (disc <= 0) continue;

    const sqrtDisc = Math.sqrt(disc);
    const t0 = Math.max(0, (-b - sqrtDisc) / (2 * a));
    const t1 = Math.min(1, (-b + sqrtDisc) / (2 * a));
    if (t1 > t0) blocked.push([t0, t1]);
  }

  if (blocked.length === 0) {
    return [{ x1, y1, x2, y2, capStart: true, capEnd: true }];
  }

  blocked.sort((a, b) => a[0] - b[0]);
  const merged: Array<[number, number]> = [];
  for (const interval of blocked) {
    if (merged.length === 0 || interval[0] > merged[merged.length - 1][1]) {
      merged.push([interval[0], interval[1]]);
    } else {
      merged[merged.length - 1][1] = Math.max(merged[merged.length - 1][1], interval[1]);
    }
  }

  const out: ClippedSegment[] = [];
  let cursor = 0;
  for (const [bStart, bEnd] of merged) {
    if (bStart > cursor && (bStart - cursor) * segLen > 1e-5) {
      out.push({
        x1: x1 + (x2 - x1) * cursor,
        y1: y1 + (y2 - y1) * cursor,
        x2: x1 + (x2 - x1) * bStart,
        y2: y1 + (y2 - y1) * bStart,
        capStart: cursor === 0,
        capEnd: bStart === 1,
      });
    }
    cursor = Math.max(cursor, bEnd);
  }
  if (cursor < 1 && (1 - cursor) * segLen > 1e-5) {
    out.push({
      x1: x1 + (x2 - x1) * cursor,
      y1: y1 + (y2 - y1) * cursor,
      x2,
      y2,
      capStart: cursor === 0,
      capEnd: true,
    });
  }
  return out;
}

type Poly2D = Array<[number, number]>;

type ConvexHoleCollider = {
  minX: number;
  maxX: number;
  minY: number;
  maxY: number;
  edges: Array<{ ax: number; ay: number; dx: number; dy: number; len: number }>;
};

function polySignedArea(poly: Poly2D): number {
  let sum = 0;
  for (let i = 0; i < poly.length; i++) {
    const [ax, ay] = poly[i];
    const [bx, by] = poly[(i + 1) % poly.length];
    sum += ax * by - bx * ay;
  }
  return sum * 0.5;
}

function cleanPolygon2D(poly: Poly2D): Poly2D {
  if (poly.length < 3) return [];
  const out: Poly2D = [];
  for (const pt of poly) {
    const prev = out[out.length - 1];
    if (!prev || Math.hypot(pt[0] - prev[0], pt[1] - prev[1]) > 1e-9) {
      out.push(pt);
    }
  }
  if (out.length >= 2 && Math.hypot(out[0][0] - out[out.length - 1][0], out[0][1] - out[out.length - 1][1]) <= 1e-9) {
    out.pop();
  }
  if (out.length < 3 || Math.abs(polySignedArea(out)) <= 1e-10) return [];
  return out;
}

function splitConvexByHalfPlane(
  poly: Poly2D,
  ax: number,
  ay: number,
  dx: number,
  dy: number,
  len: number,
): [Poly2D, Poly2D] {
  const outside: Poly2D = [];
  const inside: Poly2D = [];
  const eps = 1e-9;

  for (let i = 0; i < poly.length; i++) {
    const p = poly[i];
    const q = poly[(i + 1) % poly.length];
    const dP = (dx * (p[1] - ay) - dy * (p[0] - ax)) / len;
    const dQ = (dx * (q[1] - ay) - dy * (q[0] - ax)) / len;

    if (dP <= eps) outside.push(p);
    if (dP >= -eps) inside.push(p);

    if ((dP > eps && dQ < -eps) || (dP < -eps && dQ > eps)) {
      const t = dP / (dP - dQ);
      const ix = p[0] + t * (q[0] - p[0]);
      const iy = p[1] + t * (q[1] - p[1]);
      const inter: [number, number] = [ix, iy];
      outside.push(inter);
      inside.push(inter);
    }
  }

  return [cleanPolygon2D(outside), cleanPolygon2D(inside)];
}

function subtractConvexHoleFromPolygon(poly: Poly2D, collider: ConvexHoleCollider): Poly2D[] {
  let remaining: Poly2D = poly;
  const outsidePieces: Poly2D[] = [];
  for (const edge of collider.edges) {
    const [outPoly, inPoly] = splitConvexByHalfPlane(
      remaining,
      edge.ax,
      edge.ay,
      edge.dx,
      edge.dy,
      edge.len,
    );
    if (outPoly.length >= 3) {
      outsidePieces.push(outPoly);
    }
    remaining = inPoly;
    if (remaining.length < 3) break;
  }
  return outsidePieces;
}

function polyAabb(poly: Poly2D): { minX: number; maxX: number; minY: number; maxY: number } {
  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  for (const [x, y] of poly) {
    if (x < minX) minX = x;
    if (x > maxX) maxX = x;
    if (y < minY) minY = y;
    if (y > maxY) maxY = y;
  }
  return { minX, maxX, minY, maxY };
}

function buildConvexHoleCollider(poly: THREE.Vector2[]): ConvexHoleCollider | null {
  if (poly.length < 3) return null;
  let pts: Poly2D = poly.map((p) => [p.x, p.y]);
  if (polySignedArea(pts) < 0) {
    pts = pts.slice().reverse();
  }
  const edges: ConvexHoleCollider['edges'] = [];
  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  for (let i = 0; i < pts.length; i++) {
    const [ax, ay] = pts[i];
    const [bx, by] = pts[(i + 1) % pts.length];
    if (ax < minX) minX = ax;
    if (ax > maxX) maxX = ax;
    if (ay < minY) minY = ay;
    if (ay > maxY) maxY = ay;
    const dx = bx - ax;
    const dy = by - ay;
    const len = Math.hypot(dx, dy);
    if (len > 1e-9) {
      edges.push({ ax, ay, dx, dy, len });
    }
  }
  if (edges.length < 3) return null;
  return { minX, maxX, minY, maxY, edges };
}

/**
 * Subtract convex 2D hole polygons from a flat XY geometry by splitting any overlapping triangles
 * cleanly along hole edges. Returns the input geometry unchanged if no triangles overlap any hole,
 * or `null` if the entire geometry falls inside the holes.
 */
export function subtractConvexHolesFromFlatGeometry(
  geometry: THREE.BufferGeometry,
  holePolys: THREE.Vector2[][],
): THREE.BufferGeometry | null {
  if (holePolys.length === 0) return geometry;
  const colliders: ConvexHoleCollider[] = [];
  for (const poly of holePolys) {
    const collider = buildConvexHoleCollider(poly);
    if (collider) colliders.push(collider);
  }
  if (colliders.length === 0) return geometry;

  const pos = geometry.getAttribute('position');
  if (!pos || pos.count === 0) return geometry;
  const zConst = pos.getZ(0);

  const index = geometry.getIndex();
  const triCount = index ? Math.floor(index.count / 3) : Math.floor(pos.count / 3);
  if (triCount === 0) return geometry;

  const outTris: number[] = [];
  let anyModified = false;

  const pushTri = (ax: number, ay: number, bx: number, by: number, cx: number, cy: number) => {
    const cross = (bx - ax) * (cy - ay) - (by - ay) * (cx - ax);
    if (Math.abs(cross) <= 1e-10) return;
    if (cross < 0) {
      outTris.push(ax, ay, zConst, cx, cy, zConst, bx, by, zConst);
    } else {
      outTris.push(ax, ay, zConst, bx, by, zConst, cx, cy, zConst);
    }
  };

  for (let ti = 0; ti < triCount; ti++) {
    const i0 = index ? index.getX(ti * 3) : ti * 3;
    const i1 = index ? index.getX(ti * 3 + 1) : ti * 3 + 1;
    const i2 = index ? index.getX(ti * 3 + 2) : ti * 3 + 2;

    const ax = pos.getX(i0);
    const ay = pos.getY(i0);
    const bx = pos.getX(i1);
    const by = pos.getY(i1);
    const cx = pos.getX(i2);
    const cy = pos.getY(i2);

    const tMinX = Math.min(ax, bx, cx);
    const tMaxX = Math.max(ax, bx, cx);
    const tMinY = Math.min(ay, by, cy);
    const tMaxY = Math.max(ay, by, cy);

    const overlapping: ConvexHoleCollider[] = [];
    for (const col of colliders) {
      if (tMaxX >= col.minX && col.maxX >= tMinX && tMaxY >= col.minY && col.maxY >= tMinY) {
        overlapping.push(col);
      }
    }

    if (overlapping.length === 0) {
      pushTri(ax, ay, bx, by, cx, cy);
      continue;
    }

    anyModified = true;
    let pieces: Poly2D[] = [[[ax, ay], [bx, by], [cx, cy]]];
    for (const col of overlapping) {
      const nextPieces: Poly2D[] = [];
      for (const piece of pieces) {
        const box = polyAabb(piece);
        if (box.maxX < col.minX || col.maxX < box.minX || box.maxY < col.minY || col.maxY < box.minY) {
          nextPieces.push(piece);
          continue;
        }
        nextPieces.push(...subtractConvexHoleFromPolygon(piece, col));
      }
      pieces = nextPieces;
      if (pieces.length === 0) break;
    }

    for (const piece of pieces) {
      if (piece.length < 3) continue;
      const p0 = piece[0];
      for (let k = 1; k + 1 < piece.length; k++) {
        const p1 = piece[k];
        const p2 = piece[k + 1];
        pushTri(p0[0], p0[1], p1[0], p1[1], p2[0], p2[1]);
      }
    }
  }

  if (!anyModified) return geometry;
  if (outTris.length === 0) return null;

  const vertCount = outTris.length / 3;
  const positions = new Float32Array(outTris);
  const normals = new Float32Array(outTris.length);
  for (let i = 0; i < vertCount; i++) {
    normals[i * 3 + 2] = 1;
  }

  const outGeom = new THREE.BufferGeometry();
  outGeom.setAttribute('position', new THREE.BufferAttribute(positions, 3));
  outGeom.setAttribute('normal', new THREE.BufferAttribute(normals, 3));
  return outGeom;
}

/** Whether a footprint represents a non-populated PCB feature (mounting hole, solder wire pad, test point, etc.) that has no 3D component body by default. */
export function isNonPopulatedFootprint(footprintRef: string): boolean {
  const trimmed = footprintRef.trim();
  const colon = trimmed.indexOf(':');
  const lib = (colon >= 0 ? trimmed.slice(0, colon) : '').toLowerCase();
  const name = (colon >= 0 ? trimmed.slice(colon + 1) : trimmed).toLowerCase();
  return (
    lib.includes('mountinghole')
    || lib.includes('fiducial')
    || lib.includes('testpoint')
    || lib === 'symbol'
    || lib === 'connector_wire'
    || lib.includes('nettie')
    || lib.includes('solderjumper')
    || name.startsWith('mountinghole')
    || name.startsWith('fiducial')
    || name.startsWith('testpoint')
    || name.startsWith('solderjumper')
    || name.startsWith('nettie')
    || name.startsWith('solderwire')
  );
}
