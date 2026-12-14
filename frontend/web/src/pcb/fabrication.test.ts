import { describe, expect, it } from 'vitest';
import { buildUp, orders, template, initialProfile } from './fabrication';

describe('fabrication profiles', () => {
  it('offers only build-ups with at least two core layers', () => {
    expect(orders(2)).toEqual([0]);
    expect(orders(6)).toEqual([0, 1, 2]);
    expect(orders(20)).toEqual([0, 1, 2, 3]);
    expect(buildUp(12, 2)).toEqual('2+8+2');
  });
  it('maps copper names without synthesizing physical data', () => {
    for (let n = 2; n <= 20; n += 2)
      for (const k of orders(n)) {
        const s = template({ ...initialProfile, layer_count: n, hdi_steps: k });
        expect(s.layers).toHaveLength(n * 2 - 1);
        expect(s.layers[0].copper_layer).toBe('front_copper');
        expect(s.layers.at(-1)?.copper_layer).toBe('back_copper');
        expect(s.layers.some((l) => l.thickness_mm != null || l.epsilon_r != null)).toBe(false);
        for (let i = 1; i < n - 1; i++) expect(s.layers[i * 2].copper_layer).toBe('in' + i + '_copper');
      }
  });
});
