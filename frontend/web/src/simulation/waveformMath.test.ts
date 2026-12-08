import { describe, expect, it } from 'vitest';
import { decadeTicks, decimate, nearestIndex, niceTicks, paddedRange } from './waveformMath';

describe('waveform math', () => {
  it('produces 1-2-5 ticks and decades', () => {
    expect(niceTicks(0, 5)).toEqual([0, 1, 2, 3, 4, 5]);
    expect(niceTicks(0, 2e-5, 4)).toEqual([0, 5e-6, 1e-5, 1.5e-5, 2e-5]);
    expect(niceTicks(-0.3, 0.3, 3)).toEqual([-0.2, 0, 0.2]);
    expect(decadeTicks(10, 1e5)).toEqual([10, 100, 1000, 10000, 100000]);
  });

  it('pads ranges and survives flat or empty traces', () => {
    expect(paddedRange([[5, 5]])).toEqual([4.5, 5.5]);
    expect(paddedRange([[]])).toEqual([0, 1]);
    const [lo, hi] = paddedRange([[0, 10]]);
    expect(lo).toBeLessThan(0);
    expect(hi).toBeGreaterThan(10);
  });

  it('keeps every spike when decimating', () => {
    const xs = Array.from({ length: 10_000 }, (_, i) => i);
    const ys = xs.map(() => 0);
    ys[4321] = 7;
    ys[8765] = -3;
    const kept = decimate(xs, ys, 100);
    expect(kept.length).toBeLessThanOrEqual(201);
    expect(kept).toContain(4321);
    expect(kept).toContain(8765);
    expect(kept.at(-1)).toBe(9999);
    expect(decimate([0, 1, 2], [0, 1, 2], 100)).toEqual([0, 1, 2]);
  });

  it('finds the nearest sample', () => {
    expect(nearestIndex([0, 1, 2, 4], 2.9)).toBe(2);
    expect(nearestIndex([0, 1, 2, 4], 3.1)).toBe(3);
    expect(nearestIndex([], 1)).toBe(-1);
  });
});
