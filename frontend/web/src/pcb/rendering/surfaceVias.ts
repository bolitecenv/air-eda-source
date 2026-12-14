import type { PcbVia } from '../types';
import { viaLayerSpan } from '../viaDisplay';

// The exterior view must not drill the substrate through for every HDI step.
export function surfaceVias(vias: PcbVia[]) {
  const holes: PcbVia[] = [];
  const lands = [];
  for (const via of vias) {
    const [start, end] = viaLayerSpan(via);
    const capped = via.stack?.capping || via.stack?.filling;
    if (!capped && start === 'front_copper' && end === 'back_copper') holes.push(via);
    for (const face of ['front_copper', 'back_copper'] as const) {
      if (face !== start && face !== end) continue;
      const diameter = via.stack?.layer_diameters?.[face] ?? via.diameter ?? 6;
      lands.push({ via, face, diameter, drill: capped ? 0 : via.drill ?? 3 });
    }
  }
  return { holes, lands };
}
