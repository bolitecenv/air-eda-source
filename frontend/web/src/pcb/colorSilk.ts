import type { ViaInPadPlan } from './usePcbDesignRules';
export type Face = 'front' | 'back';
type Palette = { base: string; ink: string };
export type ColorSilk = Record<Face, Palette> & {
  overrides: Record<string, string>;
  mask: 'unknown' | 'white' | 'other';
  finish: 'unknown' | 'enig' | 'other';
  outer_oz: number;
};
export const standardInk: ColorSilk = {
  front: { base: '#ffffff', ink: '#132c27' },
  back: { base: '#ffffff', ink: '#132c27' },
  overrides: {},
  mask: 'unknown',
  finish: 'unknown',
  outer_oz: 0,
};
export function ink(c: ColorSilk, side: Face, id: string) {
  return Object.prototype.hasOwnProperty.call(c.overrides, id) ? c.overrides[id] : c[side].ink;
}
function luminance(hex: string) {
  return [1, 3, 5].reduce((sum, i, j) => {
    const v = parseInt(hex.slice(i, i + 2), 16) / 255;
    return sum + [0.2126, 0.7152, 0.0722][j] * (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
  }, 0.05);
}
export function lowContrast(a: string, b: string) {
  const ratio = luminance(a) / luminance(b);
  return ratio < 3 && ratio > 1 / 3;
}
export function constraints(c: ColorSilk, layers: number) {
  return [
    ![2, 4].includes(layers) && 'silk.layers',
    c.mask !== 'white' && 'silk.mask',
    c.finish !== 'enig' && 'silk.finish',
    c.outer_oz !== 1 && 'silk.copper',
    [c.front, c.back].some((p) => lowContrast(p.ink, p.base)) && 'silk.contrast',
  ].filter((k): k is string => !!k);
}

// Keep vendor ordering constraints separate from the geometry transfer.
export function colorTransferLimits(
  layers: number,
  vias: ReadonlyArray<{ stack?: { filling?: boolean | null; capping?: boolean | null } | null }>,
  plan?: ViaInPadPlan,
) {
  const limits: string[] = [];
  if (layers > 4) limits.push('silk.layers');
  if ((plan && plan !== 'unspecified') || vias.some((v) => v.stack?.filling || v.stack?.capping))
    limits.push('bridge.filled');
  return limits;
}
export function isColorLayerIssue(issue: unknown) {
  if (!issue || typeof issue !== 'object') return false;
  return (
    'code' in issue &&
    issue.code === 'BOARD_COLOR_SILK' &&
    'message' in issue &&
    issue.message === 'Color silkscreen: layers'
  );
}
