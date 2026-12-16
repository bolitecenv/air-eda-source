import { describe, expect, it } from 'vitest';
import { textMillimeters, textMinimumWidth } from './pcbText';

describe('PCB text stroke width', () => {
  it.each(['silkscreen', 'silkscreen_back'] as const)('uses the board minimum on %s', layer => {
    expect(textMillimeters(textMinimumWidth(layer, 2.2))).toBe(0.22);
    expect(textMillimeters(textMinimumWidth(layer, 1.5))).toBe(0.15);
  });
  it('keeps documentation text independent of print policy', () => {
    expect(textMillimeters(textMinimumWidth('front_fab', 2.2))).toBe(0.05);
    expect(textMillimeters(textMinimumWidth('user_drawings', 2.2))).toBe(0.05);
  });
});
