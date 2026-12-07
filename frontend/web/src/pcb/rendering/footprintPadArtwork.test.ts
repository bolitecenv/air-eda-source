import { describe, expect, it } from 'vitest';
import type { FootprintPad } from '../footprints';
import { footprintPadArtwork } from './footprintPadArtwork';

const land = (pin: string, x: number, y: number, w: number, h: number, extra: Partial<FootprintPad> = {}): FootprintPad =>
  ({ pin, x, y, w, h, round: false, shape: 'rect', ...extra });

describe('compound footprint pads', () => {
  it('keeps the copper and drills, labels the exposed pad away from its centre drill, and preserves separate lands', () => {
    const front = land('9', -8.25, -12, 16.5, 24);
    const back = { ...front, oppositeSide: true };
    const via = land('9', -3, -3, 6, 6, { platedThrough: true, shape: 'circle', holeDiameter: 2.5 });
    const detached = land('9', 30, 20, 3, 4);
    const rect = land('1', -19, -11.75, 3, 4);
    const oval = land('1', -18.75, -11.75, 6.5, 4, { shape: 'oval' });
    const art = footprintPadArtwork([rect, oval, via, front, back, detached], false, true, true, false);
    expect(art.copper).toHaveLength(6);
    expect(art.copper.indexOf(back)).toBeLessThan(art.copper.indexOf(front));
    expect(new Set(art.labels)).toEqual(new Set([oval, front, detached]));
    expect(art.compound.has(detached)).toBe(false);
    const spot = art.thermalLabels.get(front)!;
    expect(Math.hypot(spot.x, spot.y) - 1.25).toBeGreaterThanOrEqual(spot.size);
    expect(spot.size).toBeGreaterThan(0);
  });

  it('uses the opposite copper layer for back lands and swaps the sides when the part is flipped', () => {
    const front = land('9', 0, 0, 8, 12);
    const back = { ...front, oppositeSide: true };
    const via = { ...front, platedThrough: true };
    for (const flipped of [false, true]) {
      const pads = [front, back, via];
      const art = footprintPadArtwork(pads, flipped, false, true, true);
      expect(art.copper).toEqual([flipped ? front : back, via]);
      expect(art.labels).toHaveLength(1);
      expect(footprintPadArtwork(pads, flipped, false, false, false).copper).toEqual([]);
    }
  });
});
