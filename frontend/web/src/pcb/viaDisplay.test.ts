import { describe, expect, it } from 'vitest';
import {
  VIA_DISPLAY_DEFAULTS,
  isViaShown,
  loadViaDisplay,
  viaDisplayKind,
  viaHalfPaths,
  viaLayerSpan,
  viaReachesLayer,
} from './viaDisplay';
import type { PcbVia } from './types';

const through: Pick<PcbVia, 'stack'> = {};
const micro = (start: string, end: string, kind: 'micro' | 'blind' | 'buried' = 'micro'): Pick<PcbVia, 'stack'> => ({
  stack: { kind, start_layer: start, end_layer: end },
});

describe('via display', () => {
  it('classifies vias by construction', () => {
    expect(viaDisplayKind(through)).toBe('through');
    expect(viaDisplayKind({ stack: { kind: 'through', start_layer: 'front_copper', end_layer: 'back_copper' } })).toBe('through');
    expect(viaDisplayKind(micro('front_copper', 'in1_copper'))).toBe('micro');
    expect(viaDisplayKind(micro('in3_copper', 'in6_copper', 'buried'))).toBe('blind_buried');
    expect(viaDisplayKind(micro('front_copper', 'in3_copper', 'blind'))).toBe('blind_buried');
  });

  it('orders the span from the front and treats back as last', () => {
    expect(viaLayerSpan(through)).toEqual(['front_copper', 'back_copper']);
    expect(viaLayerSpan(micro('back_copper', 'in8_copper'))).toEqual(['in8_copper', 'back_copper']);
    expect(viaLayerSpan(micro('in2_copper', 'in1_copper'))).toEqual(['in1_copper', 'in2_copper']);
  });

  it('reaches only the copper layers inside its span', () => {
    const buried = micro('in3_copper', 'in6_copper', 'buried');
    expect(viaReachesLayer(buried, 'in3_copper')).toBe(true);
    expect(viaReachesLayer(buried, 'in5_copper')).toBe(true);
    expect(viaReachesLayer(buried, 'in6_copper')).toBe(true);
    expect(viaReachesLayer(buried, 'in2_copper')).toBe(false);
    expect(viaReachesLayer(buried, 'front_copper')).toBe(false);
    expect(viaReachesLayer(buried, 'back_copper')).toBe(false);
    expect(viaReachesLayer(through, 'in12_copper')).toBe(true);
    expect(viaReachesLayer(through, 'silkscreen')).toBe(false);
  });

  it('is shown only when its kind is on and it reaches a visible layer', () => {
    const fMicro = micro('front_copper', 'in1_copper');
    expect(isViaShown(fMicro, new Set(['front_copper']), VIA_DISPLAY_DEFAULTS)).toBe(true);
    expect(isViaShown(fMicro, new Set(['in2_copper', 'back_copper', 'silkscreen']), VIA_DISPLAY_DEFAULTS)).toBe(false);
    expect(isViaShown(fMicro, new Set(['front_copper']), { ...VIA_DISPLAY_DEFAULTS, micro: false })).toBe(false);
    expect(isViaShown(through, new Set(['in4_copper']), VIA_DISPLAY_DEFAULTS)).toBe(true);
    expect(isViaShown(through, new Set(['silkscreen']), VIA_DISPLAY_DEFAULTS)).toBe(false);
    expect(isViaShown(through, new Set(['front_copper']), { ...VIA_DISPLAY_DEFAULTS, through: false })).toBe(false);
  });

  it('loads stored settings, defaulting everything on', () => {
    expect(loadViaDisplay(null)).toEqual(VIA_DISPLAY_DEFAULTS);
    expect(loadViaDisplay('broken')).toEqual(VIA_DISPLAY_DEFAULTS);
    expect(loadViaDisplay(JSON.stringify({ micro: false, dimOffLayer: false }))).toEqual({
      ...VIA_DISPLAY_DEFAULTS, micro: false, dimOffLayer: false,
    });
  });

  it('splits the land into a left and a right half', () => {
    const { left, right } = viaHalfPaths(10, 20, 2);
    expect(left).toBe('M10,18A2,2 0 0 0 10,22Z');
    expect(right).toBe('M10,18A2,2 0 0 1 10,22Z');
  });
});
