import { describe, expect, it } from 'vitest';
import { clipKnockout, edgeStripKnockouts } from './pourClip';

const square = (x0: number, x1: number): Array<[number, number]> => [[x0, 0], [x1, 0], [x1, 100], [x0, 100]];

describe('clipKnockout', () => {
  it('keeps a knock-out inside its pour exact and drops one wholly outside', () => {
    const disc = { kind: 'disc', x: 50, y: 50, r: 8 } as const;
    expect(clipKnockout(square(0, 100), disc).kind).toBe('whole');
    expect(clipKnockout(square(102, 200), disc).kind).toBe('outside');
  });

  it('confines a knock-out that reaches past the outline to the pour', () => {
    // A neighbour's via at x = 95 cleared by the pour starting at x = 102.
    const clipped = clipKnockout(square(102, 200), { kind: 'disc', x: 95, y: 50, r: 8 });
    expect(clipped.kind).toBe('region');
    if (clipped.kind !== 'region') return;
    for (const [x] of clipped.points) expect(x).toBeGreaterThanOrEqual(102 - 1e-9);
  });

  it('keeps only the inner half of the board-edge strip', () => {
    const outline = square(0, 100);
    for (const strip of edgeStripKnockouts(outline, 5)) {
      const clipped = clipKnockout(outline, strip);
      expect(clipped.kind).toBe('region');
      if (clipped.kind !== 'region') continue;
      for (const [x, y] of clipped.points) {
        expect(x).toBeGreaterThanOrEqual(-1e-9);
        expect(y).toBeGreaterThanOrEqual(-1e-9);
      }
    }
  });
});
