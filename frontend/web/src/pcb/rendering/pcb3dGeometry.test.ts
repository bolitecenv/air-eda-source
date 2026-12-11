import * as THREE from 'three';
import { describe, expect, it } from 'vitest';
import {
  clipSegmentOutsideHoles,
  createFallbackBody,
  createHoleBarrelGeometry,
  createPadShape,
  fallbackInstanceMatrix,
  isNonPopulatedFootprint,
  padHoleDimensionsMm,
  sampleHolePolygon,
  selectSafePolygonHoles,
  subtractConvexHolesFromFlatGeometry,
  type BoardDrillHole,
} from './pcb3dGeometry';
import { transformFootprintPoint, type FootprintGeometry, type FootprintPad } from '../footprints';

// Deliberately asymmetric body and model origin: a centred square hides both
// cancelled rotations and applying a transformed offset a second time.
const geometry: FootprintGeometry = {
  width: 100, height: 60, originX: 10, originY: 50,
  bodyX: 20, bodyY: 5, bodyW: 60, bodyH: 20, bodyRound: 0, pads: [],
};

describe('3D fallback body alignment', () => {
  for (const flipped of [false, true]) {
    for (const rotation of [0, 45, 90, 180, 270]) {
      it(`matches the 2D body corners at ${rotation} degrees, flipped=${flipped}`, () => {
        const part = { x: 200, y: 300, rotation, flipped };
        const origin = transformFootprintPoint(geometry, part, geometry.originX!, geometry.originY!);
        const holder = new THREE.Group();
        holder.position.set((part.x + origin.x) * 0.1, -(part.y + origin.y) * 0.1, flipped ? -1.6 : 0);
        holder.rotation.z = -rotation * Math.PI / 180;
        if (flipped) holder.scale.set(-1, 1, -1);
        const material = new THREE.MeshBasicMaterial();
        const box = createFallbackBody(geometry, material, 0.1);
        holder.add(box);
        holder.updateMatrixWorld(true);

        const unit = new THREE.BoxGeometry(1, 1, 1);
        const matrix = fallbackInstanceMatrix(geometry, holder.matrixWorld, 0.1);
        const instances = Array.from({ length: unit.getAttribute('position').count }, (_, i) => new THREE.Vector3().fromBufferAttribute(unit.getAttribute('position'), i).applyMatrix4(matrix));
        const vertices = box.geometry.getAttribute('position');
        const actual = Array.from({ length: vertices.count }, (_, i) =>
          new THREE.Vector3().fromBufferAttribute(vertices, i).applyMatrix4(box.matrixWorld));
        for (const x of [20, 80]) {
          for (const y of [5, 25]) {
            const corner = transformFootprintPoint(geometry, part, x, y);
            for (const z of flipped ? [-1.6, -2.6] : [0, 1]) {
              const expected = new THREE.Vector3((part.x + corner.x) * 0.1, -(part.y + corner.y) * 0.1, z);
              expect(actual.some(v => v.distanceTo(expected) < 1e-6)).toBe(true);
              expect(instances.some(v => v.distanceTo(expected) < 1e-6)).toBe(true);
            }
          }
        }
        unit.dispose();
        box.geometry.dispose();
        material.dispose();
      });
    }
  }

  it('uses the same footprint-centre origin as the holder for older library geometry', () => {
    const material = new THREE.MeshBasicMaterial();
    const box = createFallbackBody({ ...geometry, originX: undefined, originY: undefined }, material, 0.1);
    expect(box.position.toArray()).toEqual([0, 1.5, 0.5]);
    box.geometry.dispose();
    material.dispose();
  });
});

describe('3D drill hole and pad geometry', () => {
  const smdPad: FootprintPad = { pin: '1', x: 0, y: 0, w: 12, h: 8, round: false, shape: 'rect' };
  const roundPthPad: FootprintPad = {
    pin: '2', x: 0, y: 0, w: 18, h: 18, round: true, shape: 'circle',
    platedThrough: true, holeDiameter: 9,
  };
  const slottedPthPad: FootprintPad = {
    pin: '3', x: 0, y: 0, w: 28, h: 16, round: true, shape: 'oval',
    platedThrough: true, holeShape: 'oval', holeWidth: 18, holeHeight: 8,
  };
  const slottedNpthPad: FootprintPad = {
    pin: '4', x: 0, y: 0, w: 20, h: 10, round: true,
    platedThrough: false, holeShape: 'oval', holeWidth: 20, holeHeight: 10,
  };

  it('computes drill dimensions for PTH/NPTH pads and returns null for SMD pads', () => {
    expect(padHoleDimensionsMm(smdPad, 0.1)).toBeNull();
    expect(padHoleDimensionsMm(roundPthPad, 0.1)).toEqual({ width: 0.9, height: 0.9, isOval: false });
    expect(padHoleDimensionsMm(slottedPthPad, 0.1)).toEqual({ width: 1.8, height: 0.8, isOval: true });
    expect(padHoleDimensionsMm(slottedNpthPad, 0.1)).toEqual({ width: 2.0, height: 1.0, isOval: true });
  });

  it('punches drill holes in PTH pad shapes and skips copper when hole >= pad size', () => {
    const smdShape = createPadShape(smdPad, 0.1, null);
    expect(smdShape).not.toBeNull();
    expect(smdShape!.holes).toHaveLength(0);

    for (const pad of [roundPthPad, slottedPthPad]) {
      const hole = padHoleDimensionsMm(pad, 0.1)!;
      const shape = createPadShape(pad, 0.1, hole);
      expect(shape).not.toBeNull();
      expect(shape!.holes).toHaveLength(1);
      const geom = new THREE.ShapeGeometry(shape!);
      const pos = geom.getAttribute('position');
      expect(pos.count).toBeGreaterThan(0);
      // Every triangulated vertex must sit outside the interior of the drill hole.
      for (let i = 0; i < pos.count; i++) {
        const vx = pos.getX(i);
        const vy = pos.getY(i);
        expect(Math.hypot(vx / (hole.width / 2), vy / (hole.height / 2))).toBeGreaterThanOrEqual(0.99);
      }
      geom.dispose();
    }

    const oversizedHole = { width: 1.8, height: 1.8 };
    expect(createPadShape(roundPthPad, 0.1, oversizedHole)).toBeNull();
  });

  it('builds open-ended barrel wall geometry spanning zBottom..zTop for round and oval holes', () => {
    for (const ring of [
      sampleHolePolygon(1, -2, 0.9, 0.9, 0, 16),
      sampleHolePolygon(3, -4, 1.8, 0.8, Math.PI / 4, 20),
    ]) {
      const barrel = createHoleBarrelGeometry(ring, -1.65, 0.05);
      const pos = barrel.getAttribute('position');
      const norm = barrel.getAttribute('normal');
      expect(pos.count).toBe(ring.length * 6);
      expect(norm.count).toBe(pos.count);
      let minZ = Infinity;
      let maxZ = -Infinity;
      for (let i = 0; i < pos.count; i++) {
        minZ = Math.min(minZ, pos.getZ(i));
        maxZ = Math.max(maxZ, pos.getZ(i));
      }
      expect(minZ).toBeCloseTo(-1.65, 5);
      expect(maxZ).toBeCloseTo(0.05, 5);
      barrel.dispose();
    }
  });

  it('filters out-of-bounds, edge-crossing, and overlapping polygon holes safely', () => {
    const outer = [
      new THREE.Vector2(0, 0),
      new THREE.Vector2(10, 0),
      new THREE.Vector2(10, 10),
      new THREE.Vector2(0, 10),
    ];
    const existing = [sampleHolePolygon(3, 3, 1.0, 1.0, 0, 12)];
    const safe = sampleHolePolygon(7, 7, 1.0, 1.0, 0, 12);
    const overlappingExisting = sampleHolePolygon(3.3, 3, 1.0, 1.0, 0, 12);
    const crossingEdge = sampleHolePolygon(9.8, 5, 1.0, 1.0, 0, 12);
    const outside = sampleHolePolygon(20, 20, 1.0, 1.0, 0, 12);

    const accepted = selectSafePolygonHoles(outer, existing, [safe, overlappingExisting, crossingEdge, outside]);
    expect(accepted).toHaveLength(1);
    expect(accepted[0]).toEqual(safe);
  });

  it('clips copper trace segments outside drill holes', () => {
    const holes: BoardDrillHole[] = [
      { cx: 5, cy: 0, width: 1.0, height: 1.0, rotZ: 0, plated: true, kind: 'pth' },
    ];
    const endingAtHole = clipSegmentOutsideHoles(0, 0, 5, 0, holes);
    expect(endingAtHole).toHaveLength(1);
    expect(endingAtHole[0].x1).toBeCloseTo(0, 5);
    expect(endingAtHole[0].x2).toBeCloseTo(4.5, 5);
    expect(endingAtHole[0].capStart).toBe(true);
    expect(endingAtHole[0].capEnd).toBe(false);

    const passingThrough = clipSegmentOutsideHoles(0, 0, 10, 0, holes);
    expect(passingThrough).toHaveLength(2);
    expect(passingThrough[0].x2).toBeCloseTo(4.5, 5);
    expect(passingThrough[0].capStart).toBe(true);
    expect(passingThrough[0].capEnd).toBe(false);
    expect(passingThrough[1].x1).toBeCloseTo(5.5, 5);
    expect(passingThrough[1].x2).toBeCloseTo(10, 5);
    expect(passingThrough[1].capStart).toBe(false);
    expect(passingThrough[1].capEnd).toBe(true);
  });

  function geometryTriangles2D(geom: THREE.BufferGeometry): Array<[[number, number], [number, number], [number, number]]> {
    const pos = geom.getAttribute('position');
    const idx = geom.getIndex();
    const count = idx ? Math.floor(idx.count / 3) : Math.floor(pos.count / 3);
    const tris: Array<[[number, number], [number, number], [number, number]]> = [];
    for (let i = 0; i < count; i++) {
      const a = idx ? idx.getX(i * 3) : i * 3;
      const b = idx ? idx.getX(i * 3 + 1) : i * 3 + 1;
      const c = idx ? idx.getX(i * 3 + 2) : i * 3 + 2;
      tris.push([
        [pos.getX(a), pos.getY(a)],
        [pos.getX(b), pos.getY(b)],
        [pos.getX(c), pos.getY(c)],
      ]);
    }
    return tris;
  }

  function triangleAreaSum(geom: THREE.BufferGeometry): number {
    let area = 0;
    for (const [a, b, c] of geometryTriangles2D(geom)) {
      area += Math.abs((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])) * 0.5;
    }
    return area;
  }

  function polyArea2D(pts: THREE.Vector2[]): number {
    let sum = 0;
    for (let i = 0; i < pts.length; i++) {
      const a = pts[i];
      const b = pts[(i + 1) % pts.length];
      sum += a.x * b.y - b.x * a.y;
    }
    return Math.abs(sum) * 0.5;
  }

  it('clips pour copper around edge-crossing drill holes like J2 when selectSafePolygonHoles skips them', () => {
    // Pour strip x=[0.5, 4.0], y=[-27.0, -11.25] overlapping top of J2 hole at (1.6, -12.0), d=1.75mm.
    const pourOutline = [
      new THREE.Vector2(0.5, -27.0),
      new THREE.Vector2(4.0, -27.0),
      new THREE.Vector2(4.0, -11.25),
      new THREE.Vector2(0.5, -11.25),
    ];
    const j2Hole = sampleHolePolygon(1.6, -12.0, 1.75, 1.75, 0, 20);
    expect(selectSafePolygonHoles(pourOutline, [], [j2Hole])).toHaveLength(0);

    const raw = new THREE.ShapeGeometry(new THREE.Shape(pourOutline));
    const clipped = subtractConvexHolesFromFlatGeometry(raw, [j2Hole]);
    expect(clipped).not.toBeNull();
    expect(clipped).not.toBe(raw);

    const rectArea = (4.0 - 0.5) * (27.0 - 11.25);
    const area = triangleAreaSum(clipped!);
    const innerInscribedRadius = (1.75 / 2) * Math.cos(Math.PI / 20);
    expect(area).toBeLessThan(rectArea - 2.0);
    expect(area).toBeGreaterThan(rectArea - Math.PI * (1.75 / 2) ** 2);

    for (const [a, b, c] of geometryTriangles2D(clipped!)) {
      const mx = (a[0] + b[0] + c[0]) / 3;
      const my = (a[1] + b[1] + c[1]) / 3;
      expect(Math.hypot(mx - 1.6, my - (-12.0))).toBeGreaterThanOrEqual(innerInscribedRadius - 1e-4);
    }

    raw.dispose();
    clipped!.dispose();
  });

  it('subtracts an interior hole with exact remaining area', () => {
    const hole = sampleHolePolygon(0, 0, 2.0, 2.0, 0, 20);
    const raw = new THREE.PlaneGeometry(10, 8);
    const clipped = subtractConvexHolesFromFlatGeometry(raw, [hole]);
    expect(clipped).not.toBeNull();
    expect(clipped).not.toBe(raw);

    const expectedArea = 10 * 8 - polyArea2D(hole);
    expect(triangleAreaSum(clipped!)).toBeCloseTo(expectedArea, 4);
    for (const [a, b, c] of geometryTriangles2D(clipped!)) {
      const mx = (a[0] + b[0] + c[0]) / 3;
      const my = (a[1] + b[1] + c[1]) / 3;
      expect(Math.hypot(mx, my)).toBeGreaterThanOrEqual(1.0 * Math.cos(Math.PI / 20) - 1e-4);
    }

    raw.dispose();
    clipped!.dispose();
  });

  it('subtracts overlapping circular and rotated oval holes cleanly', () => {
    const holeA = sampleHolePolygon(-0.4, 0, 1.4, 1.4, 0, 16);
    const holeB = sampleHolePolygon(0.4, 0.1, 2.2, 1.0, Math.PI / 6, 16);
    const raw = new THREE.PlaneGeometry(8, 8);
    const clipped = subtractConvexHolesFromFlatGeometry(raw, [holeA, holeB]);
    expect(clipped).not.toBeNull();

    const holeAInner = 0.7 * Math.cos(Math.PI / 16);
    for (const [a, b, c] of geometryTriangles2D(clipped!)) {
      const mx = (a[0] + b[0] + c[0]) / 3;
      const my = (a[1] + b[1] + c[1]) / 3;
      expect(Math.hypot(mx - (-0.4), my)).toBeGreaterThanOrEqual(holeAInner - 1e-4);
      // Transform centroid into holeB local frame to verify it lies outside holeB too.
      const dx = mx - 0.4;
      const dy = my - 0.1;
      const cos = Math.cos(-Math.PI / 6);
      const sin = Math.sin(-Math.PI / 6);
      const lx = dx * cos - dy * sin;
      const ly = dx * sin + dy * cos;
      const rB = 0.5 * Math.cos(Math.PI / 16);
      const straightHalf = (2.2 - 1.0) / 2;
      const distToSegment = Math.hypot(lx - Math.max(-straightHalf, Math.min(straightHalf, lx)), ly);
      expect(distToSegment).toBeGreaterThanOrEqual(rB - 1e-4);
    }

    raw.dispose();
    clipped!.dispose();
  });

  it('returns null when flat geometry is completely enclosed by a hole and returns original when disjoint', () => {
    const bigHole = sampleHolePolygon(0, 0, 10, 10, 0, 16);
    const smallPlane = new THREE.PlaneGeometry(2, 2);
    expect(subtractConvexHolesFromFlatGeometry(smallPlane, [bigHole])).toBeNull();
    smallPlane.dispose();

    const farHole = sampleHolePolygon(50, 50, 2, 2, 0, 12);
    const raw = new THREE.PlaneGeometry(4, 4);
    expect(subtractConvexHolesFromFlatGeometry(raw, [farHole])).toBe(raw);
    raw.dispose();
  });

  it('treats solder wire pads and mechanical features as non-populated footprints', () => {
    expect(isNonPopulatedFootprint('Connector_Wire:SolderWire-1sqmm_1x01_D1.4mm_OD2.7mm')).toBe(true);
    expect(isNonPopulatedFootprint('MountingHole:MountingHole_2.2mm_M2')).toBe(true);
    expect(isNonPopulatedFootprint('TestPoint:TestPoint_Pad_D1.0mm')).toBe(true);
    expect(isNonPopulatedFootprint('SolderJumper:SolderJumper-2_P1.3mm_Open')).toBe(true);
    expect(isNonPopulatedFootprint('Connector_PinHeader_2.54mm:PinHeader_1x04_P2.54mm_Vertical')).toBe(false);
    expect(isNonPopulatedFootprint('Resistor_SMD:R_0603_1608Metric')).toBe(false);
  });
});
