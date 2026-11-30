import { useEffect, useState, type CSSProperties } from 'react';

/// KiCad's object opacity: each kind of copper and the part bodies drawn
/// translucent, so what lies underneath — the other side's tracks, a part on
/// the back under one on the top — still reads through. Layers and parts
/// off the active side fade further, like KiCad's dimmed inactive layers.
export type SeeThroughSettings = {
  enabled: boolean;
  tracks: number;
  vias: number;
  pads: number;
  zones: number;
  bodies: number;
  /// Extra factor for copper off the active layer and parts off the active side.
  inactive: number;
};

export type SeeThroughOpacity = Exclude<keyof SeeThroughSettings, 'enabled'>;

const STORAGE_KEY = 'air-eda:pcb:see-through';
export const SEE_THROUGH_DEFAULTS: SeeThroughSettings = {
  enabled: false,
  tracks: 0.6,
  vias: 0.7,
  pads: 0.6,
  zones: 0.3,
  bodies: 0.35,
  inactive: 0.45,
};

function clampOpacity(value: unknown, fallback: number): number {
  return typeof value === 'number' && Number.isFinite(value) ? Math.max(0, Math.min(1, value)) : fallback;
}

export function loadSeeThrough(raw: string | null): SeeThroughSettings {
  try {
    const stored = JSON.parse(raw ?? '{}') as Partial<SeeThroughSettings>;
    return {
      enabled: stored.enabled === true,
      tracks: clampOpacity(stored.tracks, SEE_THROUGH_DEFAULTS.tracks),
      vias: clampOpacity(stored.vias, SEE_THROUGH_DEFAULTS.vias),
      pads: clampOpacity(stored.pads, SEE_THROUGH_DEFAULTS.pads),
      zones: clampOpacity(stored.zones, SEE_THROUGH_DEFAULTS.zones),
      bodies: clampOpacity(stored.bodies, SEE_THROUGH_DEFAULTS.bodies),
      inactive: clampOpacity(stored.inactive, SEE_THROUGH_DEFAULTS.inactive),
    };
  } catch {
    return SEE_THROUGH_DEFAULTS;
  }
}

/// The canvas reads the opacities as custom properties, so moving a slider
/// restyles the board without rebuilding its thousands of SVG elements.
export function seeThroughStyle(settings: SeeThroughSettings): CSSProperties | undefined {
  if (!settings.enabled) return undefined;
  return {
    '--pcb-see-tracks': settings.tracks,
    '--pcb-see-vias': settings.vias,
    '--pcb-see-pads': settings.pads,
    '--pcb-see-zones': settings.zones,
    '--pcb-see-bodies': settings.bodies,
    '--pcb-see-inactive': settings.inactive,
  } as CSSProperties;
}

/// A viewer preference, the same on every board, so it is kept per browser.
export function usePcbSeeThrough() {
  const [seeThrough, setSeeThrough] = useState<SeeThroughSettings>(() => {
    try {
      return loadSeeThrough(localStorage.getItem(STORAGE_KEY));
    } catch {
      return SEE_THROUGH_DEFAULTS;
    }
  });
  useEffect(() => {
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(seeThrough));
    } catch {
      // Storage blocked: the choice simply lasts for this session.
    }
  }, [seeThrough]);
  const toggleSeeThrough = () => setSeeThrough((previous) => ({ ...previous, enabled: !previous.enabled }));
  const setSeeThroughOpacity = (key: SeeThroughOpacity, value: number) =>
    setSeeThrough((previous) => ({ ...previous, [key]: clampOpacity(value, previous[key]) }));
  const resetSeeThrough = () => setSeeThrough((previous) => ({ ...SEE_THROUGH_DEFAULTS, enabled: previous.enabled }));
  return { seeThrough, toggleSeeThrough, setSeeThroughOpacity, resetSeeThrough };
}
