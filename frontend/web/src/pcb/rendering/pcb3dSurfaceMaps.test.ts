import * as THREE from 'three';
import { describe, expect, it } from 'vitest';
import {
  applySurfaceFaceUvs,
  computeNormalFromHeight,
  computeSurfaceBounds,
  createBoardBevelGeometry,
} from './pcb3dSurfaceMaps';

describe('pcb3dSurfaceMaps', () => {
  it('computes padded surface bounds and bounded texture dimensions', () => {
    const outline = [
      new THREE.Vector2(0, 0),
      new THREE.Vector2(50, 0),
      new THREE.Vector2(50, 30),
      new THREE.Vector2(0, 30),
    ];
    const bounds = computeSurfaceBounds(outline, 2048);
    expect(bounds.minX).toBeCloseTo(-0.2, 4);
    expect(bounds.maxX).toBeCloseTo(50.2, 4);
    expect(bounds.minY).toBeCloseTo(-0.2, 4);
    expect(bounds.maxY).toBeCloseTo(30.2, 4);
    expect(bounds.texW % 4).toBe(0);
    expect(bounds.texH % 4).toBe(0);
    expect(bounds.texW).toBeGreaterThanOrEqual(512);
    expect(bounds.texW).toBeLessThanOrEqual(2048);
    expect(bounds.texH).toBeLessThanOrEqual(2048);
  });

  it('orients Sobel normal gradients outward on horizontal and vertical copper ridges', () => {
    const w = 16;
    const h = 16;
    const height = new Float32Array(w * h);
    // Horizontal ridge across rows 6..9 (canvas y increases downward, UV v increases upward)
    for (let y = 6; y <= 9; y++) {
      for (let x = 0; x < w; x++) height[y * w + x] = 1;
    }
    const normalBytes = computeNormalFromHeight(height, w, h, 1.0);
    const readNormal = (x: number, y: number) => {
      const o = (y * w + x) * 4;
      return [
        (normalBytes[o] / 255) * 2 - 1,
        (normalBytes[o + 1] / 255) * 2 - 1,
        (normalBytes[o + 2] / 255) * 2 - 1,
      ];
    };

    // Upper edge (row 5, toward +v / +Y): normal Y should be positive.
    expect(readNormal(8, 5)[1]).toBeGreaterThan(0.5);
    // Lower edge (row 10, toward -v / -Y): normal Y should be negative.
    expect(readNormal(8, 10)[1]).toBeLessThan(-0.5);
    // Flat interior (row 7): normal points straight up (+Z).
    expect(readNormal(8, 7)[2]).toBeGreaterThan(0.98);

    // Vertical ridge across columns 6..9
    const vHeight = new Float32Array(w * h);
    for (let y = 0; y < h; y++) {
      for (let x = 6; x <= 9; x++) vHeight[y * w + x] = 1;
    }
    const vBytes = computeNormalFromHeight(vHeight, w, h, 1.0);
    const readV = (x: number, y: number) => (vBytes[(y * w + x) * 4] / 255) * 2 - 1;
    expect(readV(5, 8)).toBeLessThan(-0.5);
    expect(readV(10, 8)).toBeGreaterThan(0.5);
  });

  it('maps back-face UVs consistently with mirrored geometry rotated around Y', () => {
    const outline = [
      new THREE.Vector2(0, 0),
      new THREE.Vector2(40, 0),
      new THREE.Vector2(40, 20),
      new THREE.Vector2(0, 20),
    ];
    const bounds = computeSurfaceBounds(outline, 2048);
    const backOutline = [...outline].reverse().map((p) => new THREE.Vector2(-p.x, p.y));
    const geo = new THREE.ShapeGeometry(new THREE.Shape(backOutline));
    applySurfaceFaceUvs(geo, bounds, 'back');
    const pos = geo.getAttribute('position');
    const uv = geo.getAttribute('uv');
    for (let i = 0; i < pos.count; i++) {
      const worldX = -pos.getX(i); // after rotation.y = Math.PI
      const worldY = pos.getY(i);
      const expectedU = (bounds.maxX - worldX) / bounds.width;
      const expectedV = (worldY - bounds.minY) / bounds.height;
      expect(uv.getX(i)).toBeCloseTo(expectedU, 5);
      expect(uv.getY(i)).toBeCloseTo(expectedV, 5);
    }
    geo.dispose();
  });

  it('creates valid non-NaN chamfered perimeter bevel geometry', () => {
    const outline = [
      new THREE.Vector2(0, 0),
      new THREE.Vector2(50, 0),
      new THREE.Vector2(50, 35),
      new THREE.Vector2(0, 35),
    ];
    const geo = createBoardBevelGeometry(outline, 1.6, 0.09, 0.09);
    expect(geo).not.toBeNull();
    const pos = geo!.getAttribute('position');
    const norm = geo!.getAttribute('normal');
    expect(pos.count).toBe(4 * 2 * 6);
    for (let i = 0; i < pos.array.length; i++) {
      expect(Number.isFinite(pos.array[i])).toBe(true);
      expect(Number.isFinite(norm.array[i])).toBe(true);
    }
    geo!.dispose();
  });
});
