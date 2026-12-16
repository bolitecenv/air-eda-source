import { describe, it, expect } from 'vitest';
import { standardInk, ink, constraints, lowContrast } from './colorSilk';
import { diagnosticMessage } from '../common/diagnostics';

describe('color silk proof', () => {
  const settings = {
    ...standardInk,
    mask: 'white',
    finish: 'enig',
    outer_oz: 1,
    overrides: { U1: '#cc3344' },
    back: { base: '#000000', ink: '#ffffff' },
  } as const;
  it('keeps the default ink side-specific and uses only explicit overrides', () => {
    expect(ink(settings, 'front', 'U1')).toBe('#cc3344');
    expect(ink(settings, 'back', 'constructor')).toBe('#ffffff');
    expect(ink(settings, 'front', 'R2')).toBe(standardInk.front.ink);
    expect(lowContrast('#ffffff', '#fefefe')).toBe(true);
    expect(lowContrast('#ffffff', '#000000')).toBe(false);
  });
  it('does not assume unknown process selections are qualified', () => {
    expect(constraints(standardInk, 2)).toEqual(['silk.mask', 'silk.finish', 'silk.copper']);
    expect(constraints(settings, 4)).toEqual([]);
    expect(constraints(settings, 8)).toEqual(['silk.layers']);
  });
  it('shows a localized layer rule in every language', () => {
    for (const lang of ['ja', 'en', 'zh-CN', 'zh-TW'] as const)
      expect(
        diagnosticMessage(
          { code: 'BOARD_COLOR_SILK', message: 'Color silkscreen: layers' },
          lang,
        ),
      ).toMatch(/[2两兩].*[4四]/);
  });
});
