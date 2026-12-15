import type { PcbSegment, PcbVia } from '../types';
import { layerColor } from '../pcbHelpers';
import { viaDisplayKind, viaKindColor, viaLayerSpan } from '../viaDisplay';

// Endpoints, radius/bulge, hole/outline, three packed RGB colors and opacity.
// RGB24 integers are exactly representable by a float32 attribute.
export const STRIDE = 12;
const rgb = (color: string) => parseInt(color.slice(1), 16);

export const LAYER_DIM = 0.16;
export function layerOpacity(focus: string | null, layer: string) {
  return focus && focus !== layer ? LAYER_DIM : 1;
}

export function traceInstances(traces: readonly PcbSegment[], focus: string | null = null) {
  const data = new Float32Array(traces.length * STRIDE);
  traces.forEach((t, i) => {
    data.set([t.x1, t.y1, t.x2, t.y2, t.width / 2, t.bulge ?? 0, 0, 0,
      rgb(layerColor(t.layer)), 0, 0, layerOpacity(focus, t.layer)], i * STRIDE);
  });
  return data;
}

export function viaInstances(vias: readonly { via: PcbVia; onLayer: boolean }[], offLayerOpacity: number) {
  const data = new Float32Array(vias.length * STRIDE);
  vias.forEach(({ via, onLayer }, i) => {
    const r = Math.max(1.5, (via.diameter ?? 12) / 2);
    const h = Math.max(0.6, Math.min(r - 0.8, (via.drill ?? 5) / 2));
    const kind = viaDisplayKind(via);
    const through = kind === 'through';
    const [start, end] = viaLayerSpan(via);
    // Negative outline means a one CSS pixel, non-scaling stroke.
    data.set([via.x, via.y, via.x, via.y, r, 0, h, through ? -1 : Math.max(0.25, r * 0.22),
      through ? 0x2dd4bf : rgb(layerColor(start)), through ? 0x2dd4bf : rgb(layerColor(end)),
      through ? 0x99f6e4 : rgb(viaKindColor(kind)), onLayer ? 1 : offLayerOpacity], i * STRIDE);
  });
  return data;
}
