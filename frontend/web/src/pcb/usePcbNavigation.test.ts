import { describe, expect, it } from 'vitest';
import { paintAnchor, previewTransform, zoomAt } from './usePcbNavigation';

describe('dense PCB navigation', () => {
  const base = { x: -51, y: 34, width: 1000, height: 800 };
  it('keeps the point under the pointer fixed at both zoom limits', () => {
    for (const factor of [0.001, 0.9, 1.1, 100]) {
      const next = zoomAt(base, 0.3, 0.7, factor, 25, 5000);
      expect(next.width).toBe(Math.min(5000, Math.max(25, factor * 1000)));
      expect(next.height).toBeCloseTo(next.width * 0.8);
      expect(next.x + 0.3 * next.width).toBeCloseTo(249);
      expect(next.y + 0.7 * next.height).toBeCloseTo(594);
    }
  });

  it('retains artwork for short pans without letting successive moves drift outside it', () => {
    const view = { x: 340, y: 184, width: 140, height: 94 };
    const small = { ...view, x: view.x + 12, y: view.y - 8 };
    const retained = paintAnchor(view, small);
    expect(retained).toBe(view);
    // A long drag can now settle without rebuilding the SVG. Further
    // movement in the same direction must eventually refill the window.
    for (const sign of [-1, 1]) {
      expect(paintAnchor(retained, { ...view, x: view.x + sign * 80 })).toBe(view);
      expect(paintAnchor(retained, { ...view, y: view.y + sign * 54 })).toBe(view);
    }
    const far = { ...small, x: view.x + 140 };
    expect(paintAnchor(retained, far)).toBe(far);
    const zoomed = zoomAt(view, 0.5, 0.5, 0.8, 25, 5000);
    expect(paintAnchor(view, zoomed)).toBe(zoomed);
    const resized = { ...view, height: 95 };
    expect(paintAnchor(view, resized)).toBe(resized);
  });

  it('matches SVG projection after a pan and zoom at different origins', () => {
    const panned = { ...base, x: base.x + 100, y: base.y - 80 };
    const next = zoomAt(panned, 0.25, 0.5, 0.5, 25, 5000);
    expect(previewTransform(base, next, 500, 400)).toBe('matrix(2,0,0,2,-225,-120)');
  });
});
