import { describe, expect, it } from 'vitest';
import { SEE_THROUGH_DEFAULTS, loadSeeThrough, seeThroughStyle } from './usePcbSeeThrough';

describe('see-through view preference', () => {
  it('falls back to the defaults for missing or broken storage', () => {
    expect(loadSeeThrough(null)).toEqual(SEE_THROUGH_DEFAULTS);
    expect(loadSeeThrough('not json')).toEqual(SEE_THROUGH_DEFAULTS);
  });

  it('keeps stored opacities, clamped to 0..1', () => {
    const loaded = loadSeeThrough(JSON.stringify({ enabled: true, tracks: 0.2, pads: 4, zones: -1, vias: 'x' }));
    expect(loaded).toMatchObject({ enabled: true, tracks: 0.2, pads: 1, zones: 0, vias: SEE_THROUGH_DEFAULTS.vias });
  });

  it('styles the canvas only while enabled', () => {
    expect(seeThroughStyle(SEE_THROUGH_DEFAULTS)).toBeUndefined();
    expect(seeThroughStyle({ ...SEE_THROUGH_DEFAULTS, enabled: true })).toMatchObject({ '--pcb-see-tracks': 0.6 });
  });
});
