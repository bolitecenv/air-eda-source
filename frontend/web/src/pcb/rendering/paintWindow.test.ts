import { describe, expect, it } from 'vitest';
import { intersectsCutout, intersectsTrace, paintWindow, pourCoverage } from './paintWindow';

describe('dense board paint window', () => {
  it('overscans the viewport and reuses tiles on small pans across negative coordinates', () => {
    const v = { x: -50, y: -42, width: 120, height: 96 };
    const box = paintWindow(v);
    // The right edge is exactly on a tile boundary. A step to the right
    // must extend it, while a step to the left can reuse the same tiles.
    expect(box).toEqual(paintWindow({ ...v, x: -51 }));
    expect(paintWindow({ ...v, x: -49 }).right).toBeGreaterThan(box.right);
    expect(box.left).toBeLessThan(v.x);
    expect(box.top).toBeLessThan(v.y);
    expect(box.right).toBeGreaterThan(v.x + v.width);
    expect(box.bottom).toBeGreaterThan(v.y + v.height);
  });

  it('keeps space for a long drag at reading scale and caps overscan as the view widens', () => {
    for (const [width, height] of [[140, 90], [90, 140], [54, 54]]) {
      const box = paintWindow({ x: 0, y: 0, width, height });
      expect(box.left).toBeLessThanOrEqual(-0.75 * width);
      expect(box.right).toBeGreaterThanOrEqual(1.75 * width);
      expect(box.top).toBeLessThanOrEqual(-0.75 * height);
      expect(box.bottom).toBeGreaterThanOrEqual(1.75 * height);
    }
    const wider = paintWindow({ x: 0, y: 0, width: 400, height: 260 });
    expect(wider.right - wider.left).toBeLessThan(600);
  });

  it('includes crossing strokes and arcs even when both endpoints are outside', () => {
    const box = { left: 0, top: 0, right: 10, bottom: 10 };
    const t = { x1: -5, y1: -8, x2: 15, y2: -8, width: 1 };
    expect(intersectsTrace(box, t)).toBe(false);
    expect(intersectsTrace(box, { ...t, y2: 18 })).toBe(true);
    expect(intersectsTrace(box, { ...t, width: 16 })).toBe(true);
    for (const bulge of [-2, -1, 1, 2]) {
      expect(intersectsTrace(box, { ...t, bulge })).toBe(true);
    }
  });
});

describe('copper pour overscan', () => {
  const box = { left: 0, top: 0, right: 10, bottom: 10 };
  it('keeps every cut touching the window, including strokes crossing both edges', () => {
    expect(intersectsCutout(box, { kind: 'disc', x: -2, y: 5, r: 2 })).toBe(true);
    expect(intersectsCutout(box, { kind: 'rect', x: 10, y: -1, w: 4, h: 1 })).toBe(true);
    expect(intersectsCutout(box, { kind: 'track', x1: -10, y1: 11, x2: 20, y2: 11, width: 2 })).toBe(true);
    expect(intersectsCutout(box, { kind: 'disc', x: 13, y: 5, r: 2 })).toBe(false);
    expect(intersectsCutout(box, { kind: 'rect', x: 5, y: -3, w: 2, h: 1 })).toBe(false);
  });

  it('only drops clipping when the entire window is inside or outside the outline', () => {
    const outline: [number, number][] = [[-5,-5],[20,-5],[20,20],[-5,20]];
    expect(pourCoverage(box, outline)).toBe('inside');
    expect(pourCoverage(box, [...outline].reverse())).toBe('inside');
    expect(pourCoverage(box, [[-4,-4],[-3,14],[-2,-4]])).toBe('outside');
    expect(pourCoverage(box, [[-5,-5],[20,-5],[20,20],[5,5],[-5,20]])).toBe('edge');
    expect(pourCoverage(box, [[2,2],[7,3],[2,8]])).toBe('edge');
  });
});

it('keeps click candidates at curved midpoints and within stroke plus pointer slack', () => {
  const segment = { x1: -10, y1: 0, x2: 10, y2: 0, width: 2 };
  for (const bulge of [-2, -1, -0.1, 0, 0.1, 1, 2]) {
    const y = -10 * bulge;
    const trace = { ...segment, bulge };
    expect(intersectsTrace({ left:-1, right:1, top:y-1, bottom:y+1 }, trace)).toBe(true);
    expect(intersectsTrace({ left:11, right:13, top:-1, bottom:1 }, trace)).toBe(true);
    expect(intersectsTrace({ left:40, right:42, top:0, bottom:2 }, trace)).toBe(false);
  }
});
