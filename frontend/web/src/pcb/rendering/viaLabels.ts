import type { PcbVia } from '../types';
import { viaReachesLayer } from '../viaDisplay';

// Keep text out of adjacent lands and previously placed labels. Each grid
// bucket spans roughly two rows of fine-pitch pads.
export function readableViaLabels(vias: readonly PcbVia[], layer: string) {
  const labels = new Set<string>();
  const occupied = new Set<string>();
  const cell = 4;
  function reserve(left: number, top: number, right: number, bottom: number, check: boolean) {
    if (![left, top, right, bottom].every(v => Number.isFinite(v) && Math.abs(v) < 1e10)) return false;
    const keys = [];
    for (let x = Math.floor(left / cell); x <= Math.floor(right / cell); x++) {
      for (let y = Math.floor(top / cell); y <= Math.floor(bottom / cell); y++) {
        const key = x + ':' + y;
        if (check && occupied.has(key)) return false;
        keys.push(key);
      }
    }
    for (const key of keys) occupied.add(key);
    return true;
  }
  for (const via of vias) reserve(via.x, via.y, via.x, via.y, false);
  for (const via of vias) {
    const r = Math.max(1.5, (via.diameter ?? 12) / 2);
    const x = via.x + r + 0.8;
    const y = via.y - r - 0.8;
    if (!via.netName || !viaReachesLayer(via, layer)) continue;
    if (reserve(x, y - 3.5, x + 2.6 * via.netName.length, y, true)) labels.add(via.id);
  }
  return labels;
}

// In GPU mode transparent circles exist only for native SVG tooltips.
// A concentric target covered by a later, larger circle cannot be hit.
// Net labels and the editor's model-based picking remain independent.
export function topViaTargets(ordered: readonly { via: Pick<PcbVia, 'id' | 'x' | 'y' | 'diameter'> }[]) {
  const covered = new Map<string, number>();
  const targets = new Set<string>();
  for (let i = ordered.length - 1; i >= 0; i--) {
    const { via } = ordered[i];
    const key = via.x + ',' + via.y;
    const radius = Math.max(1.5, (via.diameter ?? 12) / 2);
    if ((covered.get(key) ?? 0) >= radius) continue;
    targets.add(via.id);
    covered.set(key, radius);
  }
  return targets;
}
