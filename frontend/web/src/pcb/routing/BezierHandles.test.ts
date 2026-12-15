import { describe, expect, it } from 'vitest';
import { handleAt, moveHandle, sBend } from './BezierHandles';

describe('Bézier control handles', () => {
  const a = { x: 113, y: 47 };
  it('round trips a drag in the frame of a snapped diagonal or reversed chord', () => {
    for (const b of [{ x: 36, y: 90 }, { x: 113, y: 12 }, { x: 220, y: 47 }]) {
      const point = handleAt(a, b, [0.4, -0.7]);
      const next = moveHandle(a, b, sBend, 0, point);
      expect(next[0][0]).toBeCloseTo(0.4);
      expect(next[0][1]).toBeCloseTo(-0.7);
      expect(next[1]).toEqual(sBend[1]);
    }
  });
  it('prevents crossed controls and handles zero-length starts', () => {
    const b = { x: 153, y: 47 };
    expect(moveHandle(a, b, sBend, 0, { x: 234, y: 240 })[0]).toEqual([sBend[1][0], 1.5]);
    expect(moveHandle(a, a, sBend, 0, b)).toEqual(sBend);
  });
});
